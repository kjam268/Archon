use crate::dashboard::{
    build_analysis, build_dashboard, build_portfolio_curve, build_worksheet_response,
    build_worksheets_overview, enrich_dashboard_stock_with_market, is_worksheet_editable,
    resolve_worksheet,
};
use crate::error::AppError;
use crate::google_auth::GoogleAuthService;
use crate::market_prices::{
    MarketPriceService, MarketProduct, MarketStatusResponse, MarketSyncRequest, PriceLinksBundle,
    RendementMarketResponse, SavePriceLinkRequest, StockValuationResponse,
};
use crate::models::{
    AnalysisResponse, AppendRowRequest, ConnectionStatus, DashboardResponse, NextTarget,
    RecordVersementRequest, SaveMappingRequest, SaveMarketOverrideRequest, SaveSpreadsheetRequest,
    SpreadsheetConfig, SyncStatus, TestConnectionResponse, UpdateRowRequest, UpsertTargetRequest,
    WorksheetDataResponse, WorksheetsOverviewResponse,
};
use crate::spreadsheet_config::{clamp_refresh_interval, extract_spreadsheet_id};
use crate::sync_service::SyncService;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

const EMBEDDED_INDEX_HTML: &[u8] = include_bytes!("../static/index.html");
const EMBEDDED_STYLES_CSS: &[u8] = include_bytes!("../static/styles.css");
const EMBEDDED_I18N_JS: &[u8] = include_bytes!("../static/i18n.js");
const EMBEDDED_APP_JS: &[u8] = include_bytes!("../static/app.js");
const EMBEDDED_LOGO_PNG: &[u8] = include_bytes!("../static/logo.png");

#[derive(Clone)]
pub struct AppState {
    pub auth: Arc<GoogleAuthService>,
    pub sync: Arc<SyncService>,
    pub market: Arc<MarketPriceService>,
}

#[derive(Debug, Deserialize)]
pub struct MarketSearchQuery {
    pub q: String,
    pub category_id: Option<i64>,
    pub limit: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct MarketSyncStartResponse {
    pub started: bool,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct ImportLinksResponse {
    pub ok: bool,
    pub imported: usize,
}

#[derive(Debug, Deserialize)]
pub struct SaveOAuthClientRequest {
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Debug, Serialize)]
pub struct OkResponse {
    pub ok: bool,
}

#[derive(Debug, Deserialize)]
pub struct OAuthCallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TestConnectionRequest {
    pub spreadsheet_input: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DisconnectResponse {
    pub disconnected: bool,
}

#[derive(Debug, Serialize)]
pub struct RefreshResponse {
    pub ok: bool,
    pub synced_at: chrono::DateTime<chrono::Utc>,
    pub spreadsheet_title: String,
    pub worksheet_count: usize,
}

pub fn build_router(state: AppState) -> Router {
    let api_routes = Router::new()
        // Connection & Sync status
        .route("/status", get(get_status))
        .route("/sync/status", get(get_sync_status))
        .route("/sync/refresh", post(trigger_refresh))
        // Google OAuth 2.0 (Safe Write Mode)
        .route("/auth/google/start", get(start_google_auth))
        .route(
            "/auth/google/open-browser",
            post(open_google_auth_in_browser),
        )
        .route("/auth/google/callback", get(google_auth_callback))
        .route("/auth/google/disconnect", post(disconnect_google))
        // Spreadsheet & OAuth configuration
        .route("/config/oauth", post(save_oauth_client_config))
        .route(
            "/config/spreadsheet",
            get(get_spreadsheet_config).post(save_spreadsheet_config),
        )
        .route("/config/mapping", post(save_worksheet_mapping))
        .route("/config/test", post(test_spreadsheet_connection))
        // Worksheet data & Safe Write Mode endpoints (Achats, Ventes, Frais, Historique 2026 only)
        .route("/worksheets", get(list_worksheets))
        .route("/worksheets/{name}", get(get_worksheet_data))
        .route("/worksheets/{name}/rows", post(append_worksheet_row))
        .route("/worksheets/{name}/rows/{row}", put(update_worksheet_row))
        .route("/dashboard", get(get_dashboard))
        .route("/analyse", get(get_analysis))
        .route("/mensuel/versement", post(record_versement))
        .route("/targets", get(list_targets).post(create_target))
        .route("/targets/{id}", put(update_target).delete(delete_target))
        // Online TCG market prices & Historique 2026 valuation (local cache only; never writes to Sheets)
        .route("/market/status", get(get_market_status))
        .route("/market/sync", post(start_market_sync))
        .route("/market/search", get(search_market_catalog))
        .route("/market/valuation", get(get_market_valuation))
        .route("/market/rendement", get(get_rendement_market))
        .route("/market/link", post(save_market_link))
        .route("/market/override", post(save_market_override))
        .route("/market/links/export", get(export_market_links))
        .route("/market/links/import", post(import_market_links));

    Router::new()
        .nest("/api", api_routes)
        .route("/", get(serve_index))
        .route("/index.html", get(serve_index))
        .route("/styles.css", get(serve_styles))
        .route("/i18n.js", get(serve_i18n_js))
        .route("/app.js", get(serve_app_js))
        .route("/logo.png", get(serve_logo))
        .fallback(get(serve_index))
        .with_state(state)
        .layer(middleware::from_fn(require_same_origin_on_mutations))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https://tcgplayer-cdn.tcgplayer.com; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'",
            ),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::REFERRER_POLICY,
            HeaderValue::from_static("strict-origin-when-cross-origin"),
        ))
        .layer(TraceLayer::new_for_http())
}

/// Blocks cross-site browser POST/PUT/PATCH/DELETE requests to the local server (CSRF protection).
async fn require_same_origin_on_mutations(req: Request, next: Next) -> Response {
    let is_safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if !is_safe {
        if let Some(fetch_site) = req
            .headers()
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
        {
            if fetch_site.eq_ignore_ascii_case("cross-site") {
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({
                        "error": "Cross-site request blocked.",
                        "code": "CSRF_BLOCKED"
                    })),
                )
                    .into_response();
            }
        }

        if let Some(origin) = req
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
        {
            let allowed = url::Url::parse(origin)
                .ok()
                .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
                .is_some_and(|host| host == "127.0.0.1" || host == "localhost" || host == "::1");
            if !allowed {
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({
                        "error": "Cross-origin request blocked.",
                        "code": "CSRF_BLOCKED"
                    })),
                )
                    .into_response();
            }
        }
    }

    next.run(req).await
}

async fn get_status(State(state): State<AppState>) -> Result<Json<ConnectionStatus>, AppError> {
    let (authenticated, account_email) = state.auth.auth_summary();
    let write_enabled = authenticated && state.auth.has_write_scope();
    let cfg = state.sync.get_config().await?;
    let sync = state.sync.sync_status().await;

    Ok(Json(ConnectionStatus {
        authenticated,
        oauth_configured: state.auth.is_oauth_configured(),
        account_email,
        spreadsheet_configured: cfg.spreadsheet_id.is_some(),
        spreadsheet_id: cfg.spreadsheet_id,
        spreadsheet_url: cfg.spreadsheet_url,
        spreadsheet_title: cfg.spreadsheet_title,
        refresh_interval_secs: cfg.refresh_interval_secs,
        read_only_enforced: !write_enabled,
        write_enabled,
        sync,
    }))
}

async fn get_sync_status(State(state): State<AppState>) -> Json<SyncStatus> {
    Json(state.sync.sync_status().await)
}

async fn start_google_auth(State(state): State<AppState>) -> Result<impl IntoResponse, AppError> {
    let (auth_url, _state) = state.auth.create_authorization_url()?;
    Ok(Redirect::temporary(&auth_url))
}

async fn open_google_auth_in_browser(
    State(state): State<AppState>,
) -> Result<Json<OkResponse>, AppError> {
    let (auth_url, _state) = state.auth.create_authorization_url()?;
    open::that(&auth_url)
        .map_err(|e| AppError::NetworkError(format!("Could not open system browser: {e}")))?;
    Ok(Json(OkResponse { ok: true }))
}

async fn save_oauth_client_config(
    State(state): State<AppState>,
    Json(payload): Json<SaveOAuthClientRequest>,
) -> Result<Json<OkResponse>, AppError> {
    state
        .auth
        .save_oauth_client_credentials(&payload.client_id, &payload.client_secret)?;
    Ok(Json(OkResponse { ok: true }))
}

fn serve_asset(disk_path: &str, embedded: &'static [u8], content_type: &'static str) -> Response {
    // In local dev mode, prefer disk file if present so UI tweaks appear on refresh;
    // in bundled desktop apps, seamlessly serve the embedded bytes compiled into the binary.
    let bytes = std::fs::read(disk_path).unwrap_or_else(|_| embedded.to_vec());
    (
        [(header::CONTENT_TYPE, HeaderValue::from_static(content_type))],
        bytes,
    )
        .into_response()
}

async fn serve_index() -> Response {
    serve_asset(
        "static/index.html",
        EMBEDDED_INDEX_HTML,
        "text/html; charset=utf-8",
    )
}

async fn serve_styles() -> Response {
    serve_asset(
        "static/styles.css",
        EMBEDDED_STYLES_CSS,
        "text/css; charset=utf-8",
    )
}

async fn serve_i18n_js() -> Response {
    serve_asset(
        "static/i18n.js",
        EMBEDDED_I18N_JS,
        "application/javascript; charset=utf-8",
    )
}

async fn serve_app_js() -> Response {
    serve_asset(
        "static/app.js",
        EMBEDDED_APP_JS,
        "application/javascript; charset=utf-8",
    )
}

async fn serve_logo() -> Response {
    serve_asset("static/logo.png", EMBEDDED_LOGO_PNG, "image/png")
}

async fn google_auth_callback(
    State(state): State<AppState>,
    Query(params): Query<OAuthCallbackQuery>,
) -> impl IntoResponse {
    if let Some(err) = params.error {
        let encoded = url::form_urlencoded::byte_serialize(err.as_bytes()).collect::<String>();
        return Redirect::temporary(&format!("/#settings?auth_error={encoded}"));
    }

    let (Some(code), Some(oauth_state)) = (params.code, params.state) else {
        return Redirect::temporary("/#settings?auth_error=missing_code_or_state");
    };

    match state.auth.exchange_code(&code, &oauth_state).await {
        Ok(_) => {
            // If a spreadsheet is already configured, kick off a background sync immediately.
            let sync = Arc::clone(&state.sync);
            tokio::spawn(async move {
                let _ = sync.sync_now().await;
            });
            Redirect::temporary("/#settings?connected=1")
        }
        Err(err) => {
            let msg = err.to_string();
            let encoded = url::form_urlencoded::byte_serialize(msg.as_bytes()).collect::<String>();
            Redirect::temporary(&format!("/#settings?auth_error={encoded}"))
        }
    }
}

async fn disconnect_google(
    State(state): State<AppState>,
) -> Result<Json<DisconnectResponse>, AppError> {
    state.auth.disconnect().await?;
    state.sync.clear_cache().await?;
    Ok(Json(DisconnectResponse { disconnected: true }))
}

async fn get_spreadsheet_config(
    State(state): State<AppState>,
) -> Result<Json<SpreadsheetConfig>, AppError> {
    let cfg = state.sync.get_config().await?;
    Ok(Json(cfg))
}

async fn save_spreadsheet_config(
    State(state): State<AppState>,
    Json(payload): Json<SaveSpreadsheetRequest>,
) -> Result<Json<SpreadsheetConfig>, AppError> {
    let spreadsheet_id = extract_spreadsheet_id(&payload.spreadsheet_input)?;
    let mut cfg = state.sync.get_config().await?;

    let changed_sheet = cfg.spreadsheet_id.as_deref() != Some(spreadsheet_id.as_str());
    let canonical_url = if payload.spreadsheet_input.trim().contains("://") {
        payload.spreadsheet_input.trim().to_string()
    } else {
        format!("https://docs.google.com/spreadsheets/d/{spreadsheet_id}/edit")
    };

    cfg.spreadsheet_url = Some(canonical_url);
    cfg.spreadsheet_id = Some(spreadsheet_id);
    if changed_sheet {
        cfg.spreadsheet_title = None;
        cfg.worksheet_mapping.clear();
    }
    if let Some(interval) = payload.refresh_interval_secs {
        cfg.refresh_interval_secs = clamp_refresh_interval(interval);
    }

    state.sync.save_config(&cfg).await?;

    if changed_sheet {
        let _ = state.sync.clear_cache().await;
    }

    // Attempt an immediate sync if authenticated; do not fail saving config if offline
    let (authenticated, _) = state.auth.auth_summary();
    if authenticated {
        let _ = state.sync.sync_now().await;
        if let Ok(refreshed_cfg) = state.sync.get_config().await {
            return Ok(Json(refreshed_cfg));
        }
    }

    Ok(Json(cfg))
}

async fn save_worksheet_mapping(
    State(state): State<AppState>,
    Json(payload): Json<SaveMappingRequest>,
) -> Result<Json<SpreadsheetConfig>, AppError> {
    let mut cfg = state.sync.get_config().await?;
    cfg.worksheet_mapping = payload
        .worksheet_mapping
        .into_iter()
        .filter(|(_, v)| !v.trim().is_empty())
        .collect();
    state.sync.save_config(&cfg).await?;
    Ok(Json(cfg))
}

async fn test_spreadsheet_connection(
    State(state): State<AppState>,
    payload: Option<Json<TestConnectionRequest>>,
) -> Result<Json<TestConnectionResponse>, AppError> {
    let override_id = match payload.and_then(|Json(p)| p.spreadsheet_input) {
        Some(raw) if !raw.trim().is_empty() => Some(extract_spreadsheet_id(&raw)?),
        _ => None,
    };

    let result = state.sync.test_connection(override_id.as_deref()).await?;
    Ok(Json(result))
}

async fn trigger_refresh(State(state): State<AppState>) -> Result<Json<RefreshResponse>, AppError> {
    let snapshot = state.sync.sync_now().await?;
    Ok(Json(RefreshResponse {
        ok: true,
        synced_at: snapshot.synced_at,
        spreadsheet_title: snapshot.spreadsheet_title,
        worksheet_count: snapshot.worksheets.len(),
    }))
}

async fn list_worksheets(
    State(state): State<AppState>,
) -> Result<Json<WorksheetsOverviewResponse>, AppError> {
    let snapshot = ensure_snapshot(&state).await?;
    let cfg = state.sync.get_config().await?;
    Ok(Json(build_worksheets_overview(
        &snapshot,
        &cfg.worksheet_mapping,
    )))
}

async fn get_dashboard(State(state): State<AppState>) -> Result<Json<DashboardResponse>, AppError> {
    let snapshot = ensure_snapshot(&state).await?;
    let cfg = state.sync.get_config().await?;
    let status = state.sync.sync_status().await;

    let mut dash = build_dashboard(&snapshot, &cfg.worksheet_mapping, status.is_stale);
    let valuation = state
        .market
        .evaluate_historique_stock(&snapshot, &cfg.worksheet_mapping)
        .await
        .ok();
    let manual_overrides = state
        .market
        .load_manual_price_overrides()
        .await
        .unwrap_or_default();
    enrich_dashboard_stock_with_market(&mut dash, valuation.as_ref(), &manual_overrides);

    // Record today's daily snapshot & build chronological stock evolution curve
    let current_cost_eur: f64 = dash.portfolio_by_game.iter().map(|s| s.value_eur).sum();
    let current_market_sum: f64 = dash
        .stock_items
        .iter()
        .filter_map(|i| i.total_market_eur)
        .sum();
    let current_market_opt = (current_market_sum > 0.01).then_some(current_market_sum);
    let _ = state
        .sync
        .record_daily_portfolio_snapshot(current_cost_eur, current_market_opt)
        .await;
    let db_history = state
        .sync
        .load_portfolio_history()
        .await
        .unwrap_or_default();
    dash.portfolio_curve = build_portfolio_curve(
        &snapshot,
        &cfg.worksheet_mapping,
        &db_history,
        current_cost_eur,
        current_market_opt,
    );

    Ok(Json(dash))
}

async fn get_analysis(State(state): State<AppState>) -> Result<Json<AnalysisResponse>, AppError> {
    let snapshot = ensure_snapshot(&state).await?;
    let cfg = state.sync.get_config().await?;
    let status = state.sync.sync_status().await;
    let valuation = state
        .market
        .evaluate_historique_stock(&snapshot, &cfg.worksheet_mapping)
        .await
        .ok();

    Ok(Json(build_analysis(
        &snapshot,
        &cfg.worksheet_mapping,
        valuation.as_ref(),
        status.is_stale,
    )))
}

async fn record_versement(
    State(state): State<AppState>,
    Json(payload): Json<RecordVersementRequest>,
) -> Result<Json<DashboardResponse>, AppError> {
    let snapshot = state
        .sync
        .record_mensuel_versement(
            &payload.participant,
            payload.amount_eur,
            payload.month.as_deref(),
        )
        .await?;
    let cfg = state.sync.get_config().await?;
    let status = state.sync.sync_status().await;
    Ok(Json(build_dashboard(
        &snapshot,
        &cfg.worksheet_mapping,
        status.is_stale,
    )))
}

async fn list_targets(State(state): State<AppState>) -> Result<Json<Vec<NextTarget>>, AppError> {
    Ok(Json(state.sync.list_targets().await?))
}

async fn create_target(
    State(state): State<AppState>,
    Json(payload): Json<UpsertTargetRequest>,
) -> Result<Json<NextTarget>, AppError> {
    Ok(Json(state.sync.create_target(&payload).await?))
}

async fn update_target(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(payload): Json<UpsertTargetRequest>,
) -> Result<Json<NextTarget>, AppError> {
    Ok(Json(state.sync.update_target(id, &payload).await?))
}

async fn delete_target(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<OkResponse>, AppError> {
    state.sync.delete_target(id).await?;
    Ok(Json(OkResponse { ok: true }))
}

async fn get_worksheet_data(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<WorksheetDataResponse>, AppError> {
    let snapshot = ensure_snapshot(&state).await?;
    let cfg = state.sync.get_config().await?;
    let status = state.sync.sync_status().await;

    let ws = resolve_worksheet(&snapshot, &cfg.worksheet_mapping, &name)
        .ok_or_else(|| AppError::WorksheetNotFound(name.clone()))?;

    Ok(Json(build_worksheet_response(
        &name,
        ws,
        &snapshot,
        &cfg.worksheet_mapping,
        status.is_stale,
    )))
}

async fn append_worksheet_row(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(payload): Json<AppendRowRequest>,
) -> Result<Json<WorksheetDataResponse>, AppError> {
    let snapshot = ensure_snapshot(&state).await?;
    let cfg = state.sync.get_config().await?;
    let ws = resolve_worksheet(&snapshot, &cfg.worksheet_mapping, &name)
        .ok_or_else(|| AppError::WorksheetNotFound(name.clone()))?;

    if !is_worksheet_editable(&name, &ws.meta.title, &cfg.worksheet_mapping) {
        return Err(AppError::WorksheetReadOnly(ws.meta.title.clone()));
    }

    for v in &payload.values {
        if v.trim_start().starts_with('=') {
            return Err(AppError::InvalidInput(
                "Writing formulas ('=...') from Archon is disabled for safety.".to_string(),
            ));
        }
    }

    let updated_snapshot = state
        .sync
        .append_worksheet_row(&ws.meta.title, &payload.values)
        .await?;
    let updated_ws = resolve_worksheet(&updated_snapshot, &cfg.worksheet_mapping, &name)
        .ok_or_else(|| AppError::WorksheetNotFound(name.clone()))?;
    let status = state.sync.sync_status().await;

    Ok(Json(build_worksheet_response(
        &name,
        updated_ws,
        &updated_snapshot,
        &cfg.worksheet_mapping,
        status.is_stale,
    )))
}

async fn update_worksheet_row(
    State(state): State<AppState>,
    Path((name, sheet_row)): Path<(String, usize)>,
    Json(payload): Json<UpdateRowRequest>,
) -> Result<Json<WorksheetDataResponse>, AppError> {
    let snapshot = ensure_snapshot(&state).await?;
    let cfg = state.sync.get_config().await?;
    let ws = resolve_worksheet(&snapshot, &cfg.worksheet_mapping, &name)
        .ok_or_else(|| AppError::WorksheetNotFound(name.clone()))?;

    if !is_worksheet_editable(&name, &ws.meta.title, &cfg.worksheet_mapping) {
        return Err(AppError::WorksheetReadOnly(ws.meta.title.clone()));
    }

    let updated_snapshot = state
        .sync
        .update_worksheet_row(
            &ws.meta.title,
            sheet_row,
            &payload.updates,
            payload.expected_values.as_deref(),
        )
        .await?;
    let updated_ws = resolve_worksheet(&updated_snapshot, &cfg.worksheet_mapping, &name)
        .ok_or_else(|| AppError::WorksheetNotFound(name.clone()))?;
    let status = state.sync.sync_status().await;

    Ok(Json(build_worksheet_response(
        &name,
        updated_ws,
        &updated_snapshot,
        &cfg.worksheet_mapping,
        status.is_stale,
    )))
}

/// Returns the cached snapshot if available, or triggers an initial sync if none is cached yet.
async fn ensure_snapshot(state: &AppState) -> Result<crate::models::WorkbookSnapshot, AppError> {
    if let Some(cached) = state.sync.get_cached_snapshot().await {
        return Ok(cached);
    }
    state.sync.sync_now().await
}

async fn get_market_status(
    State(state): State<AppState>,
) -> Result<Json<MarketStatusResponse>, AppError> {
    Ok(Json(state.market.status().await?))
}

async fn start_market_sync(
    State(state): State<AppState>,
    payload: Option<Json<MarketSyncRequest>>,
) -> Json<MarketSyncStartResponse> {
    let category_ids = payload.and_then(|Json(p)| p.category_ids);
    let started = state.market.start_background_sync(category_ids);
    let message = if started {
        "Started syncing One Piece, Lorcana, DBZ Fusion World & Riftbound prices.".to_string()
    } else {
        "A market price sync is already running.".to_string()
    };
    Json(MarketSyncStartResponse { started, message })
}

async fn search_market_catalog(
    State(state): State<AppState>,
    Query(params): Query<MarketSearchQuery>,
) -> Result<Json<Vec<MarketProduct>>, AppError> {
    let items = state
        .market
        .search_catalog(&params.q, params.category_id, params.limit.unwrap_or(20))
        .await?;
    Ok(Json(items))
}

async fn get_market_valuation(
    State(state): State<AppState>,
) -> Result<Json<StockValuationResponse>, AppError> {
    let snapshot = ensure_snapshot(&state).await?;
    let cfg = state.sync.get_config().await?;
    let valuation = state
        .market
        .evaluate_historique_stock(&snapshot, &cfg.worksheet_mapping)
        .await?;
    Ok(Json(valuation))
}

async fn get_rendement_market(
    State(state): State<AppState>,
) -> Result<Json<RendementMarketResponse>, AppError> {
    let snapshot = ensure_snapshot(&state).await?;
    let cfg = state.sync.get_config().await?;
    let valuation = state
        .market
        .evaluate_rendement_links(&snapshot, &cfg.worksheet_mapping)
        .await?;
    Ok(Json(valuation))
}

async fn save_market_link(
    State(state): State<AppState>,
    Json(payload): Json<SavePriceLinkRequest>,
) -> Result<Json<OkResponse>, AppError> {
    state.market.save_price_link(&payload).await?;
    Ok(Json(OkResponse { ok: true }))
}

async fn save_market_override(
    State(state): State<AppState>,
    Json(payload): Json<SaveMarketOverrideRequest>,
) -> Result<Json<OkResponse>, AppError> {
    state
        .market
        .save_manual_price_override(&payload.item_key, payload.unit_price_eur)
        .await?;
    Ok(Json(OkResponse { ok: true }))
}

async fn export_market_links(
    State(state): State<AppState>,
) -> Result<Json<PriceLinksBundle>, AppError> {
    Ok(Json(state.market.export_price_links().await?))
}

async fn import_market_links(
    State(state): State<AppState>,
    Json(payload): Json<PriceLinksBundle>,
) -> Result<Json<ImportLinksResponse>, AppError> {
    let imported = state.market.import_price_links(&payload).await?;
    Ok(Json(ImportLinksResponse { ok: true, imported }))
}
