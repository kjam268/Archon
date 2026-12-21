pub mod dashboard;
pub mod error;
pub mod google_auth;
pub mod google_sheets;
pub mod market_prices;
pub mod models;
pub mod routes;
pub mod spreadsheet_config;
pub mod sync_service;

use crate::google_auth::{GoogleAuthService, GoogleOAuthConfig, KeychainTokenStore};
use crate::google_sheets::GoogleSheetsClient;
use crate::market_prices::MarketPriceService;
use crate::routes::{build_router, AppState};
use crate::spreadsheet_config::{clamp_refresh_interval, DEFAULT_REFRESH_INTERVAL_SECS};
use crate::sync_service::SyncService;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::net::SocketAddr;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use tracing::info;

/// Resolves the SQLite database URL:
/// 1. Uses `DATABASE_URL` env var if explicitly provided.
/// 2. Uses `./data/kk_tcg.db` if running from a dev checkout with a local `data/` directory.
/// 3. Otherwise uses the OS standard Application Support / AppData directory (for bundled macOS & Windows apps).
pub fn default_database_url() -> String {
    if let Ok(url) = std::env::var("DATABASE_URL") {
        if !url.trim().is_empty() {
            return url;
        }
    }

    if Path::new("Cargo.toml").exists() || Path::new("data/kk_tcg.db").exists() {
        return "sqlite://data/kk_tcg.db?mode=rwc".to_string();
    }

    if let Some(proj_dirs) = directories::ProjectDirs::from("com", "kktcg", "Archon") {
        let data_dir = proj_dirs.data_local_dir();
        let _ = std::fs::create_dir_all(data_dir);
        let db_path = data_dir.join("archon.db");
        let path_str = db_path.to_string_lossy().replace('\\', "/");
        return format!("sqlite://{path_str}?mode=rwc");
    }

    "sqlite://data/kk_tcg.db?mode=rwc".to_string()
}

pub async fn init_db_pool(database_url: &str) -> Result<SqlitePool, sqlx::Error> {
    if let Some(path_part) = database_url.strip_prefix("sqlite://") {
        let file_path = path_part.split('?').next().unwrap_or(path_part);
        if !file_path.is_empty() && file_path != ":memory:" {
            if let Some(parent) = Path::new(file_path).parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = std::fs::create_dir_all(parent);
                }
            }
        }
    }

    let options = SqliteConnectOptions::from_str(database_url)?.create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

/// Starts the embedded Axum HTTP server on `host:port` (used by both the CLI binary and the Tauri desktop app).
pub async fn start_embedded_server(
    host: &str,
    port: u16,
    with_ctrl_c_shutdown: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let database_url = default_database_url();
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

    let _auto_sync_handle = sync_service.spawn_auto_sync();

    let state = AppState {
        auth: auth_service,
        sync: sync_service,
        market: market_service,
    };

    let app = build_router(state);
    let addr: SocketAddr = format!("{host}:{port}").parse()?;

    info!("Archon Dashboard listening on http://{addr} (db: {database_url})");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    if with_ctrl_c_shutdown {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
                info!("Shutdown signal received; stopping Archon dashboard cleanly...");
            })
            .await?;
    } else {
        axum::serve(listener, app).await?;
    }

    Ok(())
}
