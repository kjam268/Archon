use crate::dashboard::{
    build_dashboard, build_worksheet_response, build_worksheets_overview, resolve_worksheet,
};
use crate::error::AppError;
use crate::google_auth::GoogleAuthService;
use crate::models::{
    ConnectionStatus, DashboardResponse, SaveMappingRequest, SaveSpreadsheetRequest,
    SpreadsheetConfig, SyncStatus, TestConnectionResponse, WorksheetDataResponse,
    WorksheetsOverviewResponse,
};
use crate::spreadsheet_config::{clamp_refresh_interval, extract_spreadsheet_id};
use crate::sync_service::SyncService;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

#[derive(Clone)]
pub struct AppState {
    pub auth: Arc<GoogleAuthService>,
    pub sync: Arc<SyncService>,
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
        // Google OAuth 2.0 (strictly read-only scope)
        .route("/auth/google/start", get(start_google_auth))
        .route("/auth/google/callback", get(google_auth_callback))
        .route("/auth/google/disconnect", post(disconnect_google))
        // Spreadsheet configuration & discovery
        .route(
            "/config/spreadsheet",
            get(get_spreadsheet_config).post(save_spreadsheet_config),
        )
        .route("/config/mapping", post(save_worksheet_mapping))
        .route("/config/test", post(test_spreadsheet_connection))
        // Strictly read-only business data endpoints
        .route("/worksheets", get(list_worksheets))
        .route("/worksheets/{name}", get(get_worksheet_data))
        .route("/dashboard", get(get_dashboard));

    let static_service = ServeDir::new("static").fallback(ServeFile::new("static/index.html"));

    Router::new()
        .nest("/api", api_routes)
        .fallback_service(static_service)
        .with_state(state)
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

async fn get_status(State(state): State<AppState>) -> Result<Json<ConnectionStatus>, AppError> {
    let (authenticated, account_email) = state.auth.auth_summary();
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
        read_only_enforced: true,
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

    Ok(Json(build_dashboard(
        &snapshot,
        &cfg.worksheet_mapping,
        status.is_stale,
    )))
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
