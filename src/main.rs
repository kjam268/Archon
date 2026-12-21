use kk_tcg_dashboard::google_auth::{GoogleAuthService, GoogleOAuthConfig, KeychainTokenStore};
use kk_tcg_dashboard::google_sheets::GoogleSheetsClient;
use kk_tcg_dashboard::init_db_pool;
use kk_tcg_dashboard::market_prices::MarketPriceService;
use kk_tcg_dashboard::routes::{build_router, AppState};
use kk_tcg_dashboard::spreadsheet_config::{clamp_refresh_interval, DEFAULT_REFRESH_INTERVAL_SECS};
use kk_tcg_dashboard::sync_service::SyncService;
use std::net::SocketAddr;
use std::sync::Arc;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Load local .env if present (never required in CI or when env vars are set directly)
    let _ = dotenvy::dotenv();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,kk_tcg_dashboard=debug")),
        )
        .init();

    let host = std::env::var("APP_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("APP_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3000);
    let database_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "sqlite://data/kk_tcg.db?mode=rwc".to_string());
    let default_refresh_secs = std::env::var("DEFAULT_REFRESH_INTERVAL_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(clamp_refresh_interval)
        .unwrap_or(DEFAULT_REFRESH_INTERVAL_SECS);

    let pool = init_db_pool(&database_url).await?;

    let oauth_config = GoogleOAuthConfig::from_env();
    let token_store = Arc::new(KeychainTokenStore::new());
    let auth_service = Arc::new(GoogleAuthService::new(oauth_config, token_store));
    let sheets_client = GoogleSheetsClient::new();

    let market_service = Arc::new(MarketPriceService::new(pool.clone()));

    let sync_service = Arc::new(
        SyncService::new(
            pool,
            Arc::clone(&auth_service),
            sheets_client,
            default_refresh_secs,
        )
        .await?,
    );

    // Start background read-only auto-sync loop
    let _auto_sync_handle = sync_service.spawn_auto_sync();

    let state = AppState {
        auth: auth_service,
        sync: sync_service,
        market: market_service,
    };

    let app = build_router(state);
    let addr: SocketAddr = format!("{host}:{port}").parse()?;

    info!("Archon Read-Only Google Sheets Dashboard listening on http://{addr}");
    info!("Read-only mode enforced: Google Sheets write operations are disabled.");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            info!("Shutdown signal received; stopping Archon dashboard cleanly...");
        })
        .await?;

    Ok(())
}
