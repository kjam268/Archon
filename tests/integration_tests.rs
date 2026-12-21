use axum::body::Body;
use axum::extract::Query;
use axum::http::{Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Duration, Utc};
use kk_tcg_dashboard::dashboard::{
    build_dashboard, build_worksheets_overview, detect_header_row, format_currency_eur,
    format_date_display, parse_worksheet, resolve_worksheet,
};
use kk_tcg_dashboard::google_auth::{
    compute_pkce_s256_challenge, GoogleAuthService, GoogleOAuthConfig, InMemoryTokenStore,
    StoredTokens, GOOGLE_OAUTH_SCOPES,
};
use kk_tcg_dashboard::google_sheets::{
    merge_formatted_and_raw_rows, GoogleSheetsClient, RawWorksheetGrid,
};
use kk_tcg_dashboard::init_db_pool;
use kk_tcg_dashboard::market_prices::{MarketPriceService, SavePriceLinkRequest};
use kk_tcg_dashboard::models::{CellData, CellValue, ColumnType, SpreadsheetConfig, WorksheetMeta};
use kk_tcg_dashboard::routes::{build_router, AppState};
use kk_tcg_dashboard::spreadsheet_config::{extract_spreadsheet_id, validate_spreadsheet_id};
use kk_tcg_dashboard::sync_service::SyncService;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::net::TcpListener;
use tower::ServiceExt;

#[test]
fn test_spreadsheet_url_parsing_and_id_extraction() {
    let id = "1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms";

    // Standard edit URL
    assert_eq!(
        extract_spreadsheet_id(&format!(
            "https://docs.google.com/spreadsheets/d/{id}/edit#gid=0"
        ))
        .unwrap(),
        id
    );

    // Multi-account URL (/u/0/d/...)
    assert_eq!(
        extract_spreadsheet_id(&format!(
            "https://docs.google.com/spreadsheets/u/1/d/{id}/view?usp=sharing"
        ))
        .unwrap(),
        id
    );

    // Direct spreadsheet ID
    assert_eq!(extract_spreadsheet_id(id).unwrap(), id);
    assert_eq!(validate_spreadsheet_id(id).unwrap(), id);

    // Invalid inputs
    assert!(extract_spreadsheet_id("").is_err());
    assert!(
        extract_spreadsheet_id("https://example.com/spreadsheets/d/12345678901234567890").is_err()
    );
    assert!(
        extract_spreadsheet_id("https://docs.google.com/document/d/12345678901234567890/edit")
            .is_err()
    );
    assert!(extract_spreadsheet_id("short").is_err());
    assert!(extract_spreadsheet_id("invalid id with spaces 1234567890").is_err());
}

#[test]
fn test_header_detection_and_spreadsheet_response_parsing() {
    let formatted_rows = vec![
        vec![json!("K&K TCG - Suivi des Achats")],
        vec![],
        vec![
            json!("Date"),
            json!("Produit"),
            json!("Catégorie"),
            json!("Prix"),
            json!("Quantité"),
        ],
        vec![
            json!("15/01/2026"),
            json!("Booster Box EV08"),
            json!("Pokémon"),
            json!("145,50 €"),
            json!("2"),
        ],
        vec![
            json!("22/01/2026"),
            json!("Display OP-09"),
            json!("One Piece"),
            json!("110,00 €"),
            json!("1"),
        ],
    ];
    let raw_rows = vec![
        vec![json!("K&K TCG - Suivi des Achats")],
        vec![],
        vec![
            json!("Date"),
            json!("Produit"),
            json!("Catégorie"),
            json!("Prix"),
            json!("Quantité"),
        ],
        vec![
            json!("15/01/2026"),
            json!("Booster Box EV08"),
            json!("Pokémon"),
            json!(145.5),
            json!(2),
        ],
        vec![
            json!("22/01/2026"),
            json!("Display OP-09"),
            json!("One Piece"),
            json!(110.0),
            json!(1),
        ],
    ];

    let merged = merge_formatted_and_raw_rows(&formatted_rows, &raw_rows);
    assert_eq!(detect_header_row(&merged), Some(2));

    let parsed = parse_worksheet(RawWorksheetGrid {
        meta: WorksheetMeta {
            sheet_id: 1,
            title: "Achats".to_string(),
            index: 0,
            row_count: 100,
            column_count: 10,
        },
        rows: merged,
    });

    assert_eq!(parsed.header_row_index, Some(2));
    assert_eq!(parsed.columns.len(), 5);
    assert_eq!(parsed.columns[0].name, "Date");
    assert_eq!(parsed.columns[0].col_type, ColumnType::Date);
    assert_eq!(parsed.columns[3].name, "Prix");
    assert_eq!(parsed.columns[3].col_type, ColumnType::Currency);
    assert_eq!(parsed.columns[4].col_type, ColumnType::Number);
    assert_eq!(parsed.rows.len(), 2);
    assert_eq!(parsed.rows[0][3].raw, CellValue::Number(145.5));
    assert_eq!(parsed.rows[0][3].formatted, "145,50 €");
}

#[test]
fn test_date_and_currency_formatting() {
    assert_eq!(format_currency_eur(1250.5), "1\u{00A0}250,50\u{00A0}€");
    assert_eq!(format_currency_eur(-42.1), "-42,10\u{00A0}€");
    assert_eq!(format_currency_eur(0.0), "0,00\u{00A0}€");

    assert_eq!(format_date_display("2026-03-14"), "14/03/2026");
    assert_eq!(format_date_display("14/03/2026"), "14/03/2026");
}

#[test]
fn test_oauth_state_validation_and_pkce_and_safe_write_scope() {
    assert!(GOOGLE_OAUTH_SCOPES.contains("https://www.googleapis.com/auth/spreadsheets"));
    assert!(GOOGLE_OAUTH_SCOPES.contains("openid"));
    assert!(GOOGLE_OAUTH_SCOPES.contains("email"));

    let cfg = GoogleOAuthConfig {
        client_id: "test-client-id.apps.googleusercontent.com".to_string(),
        client_secret: "test-client-secret".to_string(),
        redirect_uri: "http://127.0.0.1:3000/api/auth/google/callback".to_string(),
        auth_endpoint: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
        token_endpoint: "https://oauth2.googleapis.com/token".to_string(),
        userinfo_endpoint: "https://openidconnect.googleapis.com/v1/userinfo".to_string(),
        revoke_endpoint: "https://oauth2.googleapis.com/revoke".to_string(),
    };

    let auth = GoogleAuthService::new(cfg, Arc::new(InMemoryTokenStore::default()));
    let (auth_url, state) = auth.create_authorization_url().unwrap();

    assert!(auth_url.contains("code_challenge_method=S256"));
    assert!(auth_url.contains("spreadsheets"));
    assert!(auth_url.contains(&format!("state={state}")));

    // Reject unknown state
    assert!(auth.consume_state("wrong-state").is_err());

    // Valid state succeeds once and returns a verifier matching the PKCE challenge
    let verifier = auth.consume_state(&state).unwrap();
    let expected_challenge = compute_pkce_s256_challenge(&verifier);
    assert!(auth_url.contains(&format!("code_challenge={expected_challenge}")));

    // Replaying the same state must fail (single-use)
    assert!(auth.consume_state(&state).is_err());
}

#[test]
fn test_a1_column_letter_conversion() {
    use kk_tcg_dashboard::google_sheets::column_index_to_a1;
    assert_eq!(column_index_to_a1(0), "A");
    assert_eq!(column_index_to_a1(25), "Z");
    assert_eq!(column_index_to_a1(26), "AA");
    assert_eq!(column_index_to_a1(27), "AB");
}

/// Spawns a local mock Google Sheets & OAuth server for end-to-end tests without a live Google account.
async fn spawn_mock_google_server(fail_mode: Arc<AtomicBool>) -> String {
    let fail_meta = Arc::clone(&fail_mode);
    let fail_values = Arc::clone(&fail_mode);

    let app = Router::new()
        .route(
            "/v4/spreadsheets/{id}",
            get(move || {
                let fail = Arc::clone(&fail_meta);
                async move {
                    if fail.load(Ordering::SeqCst) {
                        return (
                            StatusCode::SERVICE_UNAVAILABLE,
                            Json(json!({ "error": "temporary outage" })),
                        );
                    }
                    (
                        StatusCode::OK,
                        Json(json!({
                            "spreadsheetId": "1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms",
                            "properties": { "title": "K&K TCG Master Workbook" },
                            "sheets": [
                                { "properties": { "sheetId": 1, "title": "Bilan", "index": 0, "gridProperties": { "rowCount": 30, "columnCount": 5 } } },
                                { "properties": { "sheetId": 2, "title": "Mensuel", "index": 1, "gridProperties": { "rowCount": 20, "columnCount": 6 } } },
                                { "properties": { "sheetId": 3, "title": "Achats", "index": 2, "gridProperties": { "rowCount": 100, "columnCount": 6 } } },
                                { "properties": { "sheetId": 4, "title": "Ventes 2026", "index": 3, "gridProperties": { "rowCount": 100, "columnCount": 6 } } },
                                { "properties": { "sheetId": 5, "title": "Notes Extra", "index": 4, "gridProperties": { "rowCount": 10, "columnCount": 3 } } }
                            ]
                        })),
                    )
                }
            }),
        )
        .route(
            "/v4/spreadsheets/{id}/values:batchGet",
            get(move |Query(params): Query<HashMap<String, String>>| {
                let fail = Arc::clone(&fail_values);
                async move {
                    if fail.load(Ordering::SeqCst) {
                        return (
                            StatusCode::SERVICE_UNAVAILABLE,
                            Json(json!({ "error": "temporary outage" })),
                        );
                    }
                    let formatted = params
                        .get("valueRenderOption")
                        .is_some_and(|v| v == "FORMATTED_VALUE");

                    let bilan_vals = if formatted {
                        json!([
                            ["Synthèse Financière"],
                            ["Trésorerie actuelle", "3 450,00 €"],
                            ["Total achats", "5 200,00 €"],
                            ["Total ventes", "6 800,00 €"],
                            ["Résultat net", "1 600,00 €"],
                            ["Rendement (ROI)", "30,77 %"]
                        ])
                    } else {
                        json!([
                            ["Synthèse Financière"],
                            ["Trésorerie actuelle", 3450.0],
                            ["Total achats", 5200.0],
                            ["Total ventes", 6800.0],
                            ["Résultat net", 1600.0],
                            ["Rendement (ROI)", 0.3077]
                        ])
                    };

                    let mensuel_vals = if formatted {
                        json!([
                            ["Mois", "Achats", "Ventes", "Solde"],
                            ["Janvier 2026", "1 200,00 €", "1 650,00 €", "450,00 €"],
                            ["Février 2026", "950,00 €", "1 400,00 €", "450,00 €"]
                        ])
                    } else {
                        json!([
                            ["Mois", "Achats", "Ventes", "Solde"],
                            ["Janvier 2026", 1200.0, 1650.0, 450.0],
                            ["Février 2026", 950.0, 1400.0, 450.0]
                        ])
                    };

                    let achats_vals = if formatted {
                        json!([
                            ["Date", "Article", "Montant"],
                            ["10/01/2026", "Coffret ETB", "55,00 €"]
                        ])
                    } else {
                        json!([
                            ["Date", "Article", "Montant"],
                            ["10/01/2026", "Coffret ETB", 55.0]
                        ])
                    };

                    let ventes_vals = if formatted {
                        json!([
                            ["Date", "Article", "Montant"],
                            ["18/01/2026", "Coffret ETB", "75,00 €"]
                        ])
                    } else {
                        json!([
                            ["Date", "Article", "Montant"],
                            ["18/01/2026", "Coffret ETB", 75.0]
                        ])
                    };

                    let extra_vals = json!([["Note", "Valeur"], ["Devise", "EUR"]]);

                    (
                        StatusCode::OK,
                        Json(json!({
                            "valueRanges": [
                                { "range": "'Bilan'!A1:E30", "values": bilan_vals },
                                { "range": "'Mensuel'!A1:F20", "values": mensuel_vals },
                                { "range": "'Achats'!A1:F100", "values": achats_vals },
                                { "range": "'Ventes 2026'!A1:F100", "values": ventes_vals },
                                { "range": "'Notes Extra'!A1:C10", "values": extra_vals }
                            ]
                        })),
                    )
                }
            }),
        )
        .route(
            "/token",
            post(|| async {
                Json(json!({
                    "access_token": "refreshed-secret-token-xyz",
                    "expires_in": 3600,
                    "scope": GOOGLE_OAUTH_SCOPES
                }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    format!("http://{addr}")
}

async fn build_test_app(base_url: &str) -> (Router, AppState) {
    let pool = init_db_pool("sqlite::memory:").await.unwrap();
    let oauth_cfg = GoogleOAuthConfig {
        client_id: "test-client-id".to_string(),
        client_secret: "super-secret-client-secret".to_string(),
        redirect_uri: "http://127.0.0.1:3000/api/auth/google/callback".to_string(),
        auth_endpoint: format!("{base_url}/auth"),
        token_endpoint: format!("{base_url}/token"),
        userinfo_endpoint: format!("{base_url}/userinfo"),
        revoke_endpoint: format!("{base_url}/revoke"),
    };

    let token_store = Arc::new(InMemoryTokenStore::with_tokens(StoredTokens {
        access_token: "secret-access-token-123".to_string(),
        refresh_token: Some("secret-refresh-token-456".to_string()),
        expires_at: Utc::now() + Duration::hours(1),
        account_email: Some("owner@kktcg.example".to_string()),
        scope: Some(GOOGLE_OAUTH_SCOPES.to_string()),
    }));

    let auth = Arc::new(GoogleAuthService::new(oauth_cfg, token_store));
    let sheets = GoogleSheetsClient::with_base_url(format!("{base_url}/v4/spreadsheets"));
    let market = Arc::new(MarketPriceService::with_endpoints(
        pool.clone(),
        format!("{base_url}/tcgplayer"),
        format!("{base_url}/fx"),
    ));
    let sync = Arc::new(
        SyncService::new(pool, Arc::clone(&auth), sheets, 60)
            .await
            .unwrap(),
    );

    // Pre-configure spreadsheet
    sync.save_config(&SpreadsheetConfig {
        spreadsheet_url: Some(
            "https://docs.google.com/spreadsheets/d/1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms/edit"
                .to_string(),
        ),
        spreadsheet_id: Some("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms".to_string()),
        spreadsheet_title: None,
        refresh_interval_secs: 60,
        worksheet_mapping: HashMap::from([("ventes".to_string(), "Ventes 2026".to_string())]),
        updated_at: Utc::now(),
    })
    .await
    .unwrap();

    let state = AppState { auth, sync, market };
    let router = build_router(state.clone());
    (router, state)
}

#[tokio::test]
async fn test_end_to_end_sync_discovery_cache_resilience_and_readonly_api() {
    let fail_mode = Arc::new(AtomicBool::new(false));
    let base_url = spawn_mock_google_server(Arc::clone(&fail_mode)).await;
    let (app, state) = build_test_app(&base_url).await;

    // 1. Trigger manual sync
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/refresh")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // 2. Verify /api/status never leaks secrets or tokens
    let status_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_resp.status(), StatusCode::OK);
    let status_bytes = axum::body::to_bytes(status_resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let status_text = String::from_utf8(status_bytes.to_vec()).unwrap();
    assert!(!status_text.contains("secret-access-token"));
    assert!(!status_text.contains("secret-refresh-token"));
    assert!(!status_text.contains("super-secret-client-secret"));
    assert!(status_text.contains("owner@kktcg.example"));
    assert!(status_text.contains("K&K TCG Master Workbook"));

    // 3. Verify worksheet discovery: found, mapped ("Ventes 2026"), missing ("Frais", "Réglages", etc.), extra ("Notes Extra")
    let snapshot = state.sync.get_cached_snapshot().await.unwrap();
    let cfg = state.sync.get_config().await.unwrap();
    let overview = build_worksheets_overview(&snapshot, &cfg.worksheet_mapping);

    let ventes_state = overview
        .expected
        .iter()
        .find(|e| e.key == "ventes")
        .unwrap();
    assert_eq!(ventes_state.status, "mapped");
    assert_eq!(ventes_state.resolved_name.as_deref(), Some("Ventes 2026"));

    let frais_state = overview.expected.iter().find(|e| e.key == "frais").unwrap();
    assert_eq!(frais_state.status, "missing");
    assert!(overview
        .extra_worksheets
        .contains(&"Notes Extra".to_string()));

    // 4. Verify Dashboard KPIs and charts come from real workbook data
    let dashboard = build_dashboard(&snapshot, &cfg.worksheet_mapping, false);
    assert_eq!(dashboard.kpis.len(), 5);
    assert_eq!(dashboard.kpis[0].label, "Trésorerie actuelle");
    assert_eq!(dashboard.kpis[0].formatted_value, "3 450,00 €");
    assert!(!dashboard.charts.is_empty());

    // 5. Missing worksheet returns 404 gracefully
    let missing_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/worksheets/frais")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

    // 6. Mapped worksheet resolves cleanly
    assert!(resolve_worksheet(&snapshot, &cfg.worksheet_mapping, "ventes").is_some());
    let ventes_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/worksheets/ventes")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ventes_resp.status(), StatusCode::OK);

    // 7. Read-only API enforcement: write HTTP methods on business endpoints are rejected
    for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri("/api/worksheets/achats")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);
    }

    // 8. Cache resilience on sync failure: Google outage must NOT wipe valid cached data
    fail_mode.store(true, Ordering::SeqCst);
    let failed_sync = state.sync.sync_now().await;
    assert!(failed_sync.is_err());

    let sync_status = state.sync.sync_status().await;
    assert!(sync_status.has_cached_data);
    assert!(sync_status.is_stale);
    assert!(sync_status.last_error.is_some());

    // Dashboard still serves cached data during Google outage
    let dash_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/dashboard")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dash_resp.status(), StatusCode::OK);
    let dash_body: Value = serde_json::from_slice(
        &axum::body::to_bytes(dash_resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(dash_body["is_stale"], json!(true));
    assert_eq!(dash_body["kpis"][0]["formatted_value"], json!("3 450,00 €"));
}

#[test]
fn test_empty_cell_handling() {
    let empty = CellData::empty();
    assert!(empty.is_empty());
    assert_eq!(empty.as_f64(), None);
}

#[tokio::test]
async fn test_automatic_token_refresh_when_expired() {
    let fail_mode = Arc::new(AtomicBool::new(false));
    let base_url = spawn_mock_google_server(fail_mode).await;

    let oauth_cfg = GoogleOAuthConfig {
        client_id: "test-client-id".to_string(),
        client_secret: "test-client-secret".to_string(),
        redirect_uri: "http://127.0.0.1:3000/api/auth/google/callback".to_string(),
        auth_endpoint: format!("{base_url}/auth"),
        token_endpoint: format!("{base_url}/token"),
        userinfo_endpoint: format!("{base_url}/userinfo"),
        revoke_endpoint: format!("{base_url}/revoke"),
    };

    // Seed an already-expired access token with a valid refresh token
    let store = Arc::new(InMemoryTokenStore::with_tokens(StoredTokens {
        access_token: "expired-token".to_string(),
        refresh_token: Some("valid-refresh-token".to_string()),
        expires_at: Utc::now() - Duration::minutes(5),
        account_email: Some("owner@kktcg.example".to_string()),
        scope: Some(GOOGLE_OAUTH_SCOPES.to_string()),
    }));

    let auth = GoogleAuthService::new(oauth_cfg, store);
    let fresh_token = auth.get_valid_access_token().await.unwrap();
    assert_eq!(fresh_token, "refreshed-secret-token-xyz");
}

#[tokio::test]
async fn test_security_headers_and_csrf_protection() {
    let fail_mode = Arc::new(AtomicBool::new(false));
    let base_url = spawn_mock_google_server(fail_mode).await;
    let (app, _state) = build_test_app(&base_url).await;

    // 1. Verify strict CSP and security headers on GET /api/status
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let csp = resp
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(csp.contains("script-src 'self'"));
    assert!(csp.contains("frame-ancestors 'none'"));

    // 2. Cross-origin POST must be blocked with 403
    let cross_origin_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/refresh")
                .header("origin", "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_origin_resp.status(), StatusCode::FORBIDDEN);

    // 3. Same-origin localhost POST is allowed
    let local_origin_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/refresh")
                .header("origin", "http://127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(local_origin_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_market_price_sync_search_eur_conversion_and_historique_valuation() {
    // Local mock TCGCSV + ECB FX server
    let mock = Router::new()
        .route("/fx", get(|| async { Json(json!({ "rates": { "EUR": 0.90 } })) }))
        .route(
            "/tcgplayer/68/groups",
            get(|| async {
                Json(json!({
                    "success": true,
                    "results": [{ "groupId": 23456, "name": "Emperors in the New World" }]
                }))
            }),
        )
        .route(
            "/tcgplayer/68/23456/products",
            get(|| async {
                Json(json!({
                    "success": true,
                    "results": [
                        {
                            "productId": 500001,
                            "name": "Emperors in the New World Booster Box",
                            "cleanName": "Emperors in the New World Booster Box",
                            "imageUrl": "https://tcgplayer-cdn.tcgplayer.com/product/500001_200w.jpg",
                            "url": "https://www.tcgplayer.com/product/500001"
                        },
                        {
                            "productId": 500002,
                            "name": "Nami (Parallel) OP09-001",
                            "cleanName": "Nami Parallel OP09 001",
                            "imageUrl": "https://tcgplayer-cdn.tcgplayer.com/product/500002_200w.jpg",
                            "url": "https://www.tcgplayer.com/product/500002"
                        }
                    ]
                }))
            }),
        )
        .route(
            "/tcgplayer/68/23456/prices",
            get(|| async {
                Json(json!({
                    "success": true,
                    "results": [
                        { "productId": 500001, "marketPrice": 150.0, "subTypeName": "Normal" },
                        { "productId": 500002, "marketPrice": 100.0, "subTypeName": "Foil" }
                    ]
                }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    let base = format!("http://{addr}");

    let pool = init_db_pool("sqlite::memory:").await.unwrap();
    let market =
        MarketPriceService::with_endpoints(pool, format!("{base}/tcgplayer"), format!("{base}/fx"));

    // Sync One Piece (category 68)
    let saved = market.sync_catalog_now(Some(vec![68])).await.unwrap();
    assert_eq!(saved, 2);

    // Verify USD -> EUR conversion (150 USD * 0.90 = 135.00 EUR TCGCSV; -20% Cardmarket adj = 108.00 EUR)
    let hits = market
        .search_catalog("Booster Box", Some(68), 10)
        .await
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].tcgcsv_price_eur, Some(135.0));
    assert_eq!(hits[0].market_price_eur, Some(108.0));

    // Link a Historique 2026 item locally and evaluate stock
    market
        .save_price_link(&SavePriceLinkRequest {
            item_key: "Display OP09".to_string(),
            item_label: "Display OP09".to_string(),
            product_id: Some(500001),
        })
        .await
        .unwrap();

    let raw_hist = merge_formatted_and_raw_rows(
        &[
            vec![
                json!("Inventaire"),
                json!("Prix Réel"),
                json!("Quantité"),
                json!("Revente"),
            ],
            vec![
                json!("Display OP09"),
                json!("200,00 €"),
                json!("2"),
                json!(""),
            ],
            vec![
                json!("Sold Box"),
                json!("100,00 €"),
                json!("1"),
                json!("130,00 €"),
            ],
        ],
        &[
            vec![
                json!("Inventaire"),
                json!("Prix Réel"),
                json!("Quantité"),
                json!("Revente"),
            ],
            vec![json!("Display OP09"), json!(200.0), json!(2.0), json!("")],
            vec![json!("Sold Box"), json!(100.0), json!(1.0), json!(130.0)],
        ],
    );
    let parsed_hist = parse_worksheet(RawWorksheetGrid {
        meta: WorksheetMeta {
            sheet_id: 7,
            title: "Historique 2026".to_string(),
            index: 0,
            row_count: 10,
            column_count: 4,
        },
        rows: raw_hist,
    });
    let snap = kk_tcg_dashboard::models::WorkbookSnapshot {
        spreadsheet_id: "test".to_string(),
        spreadsheet_title: "Archon Test".to_string(),
        synced_at: Utc::now(),
        worksheets: vec![parsed_hist],
    };

    let val = market
        .evaluate_historique_stock(&snap, &HashMap::new())
        .await
        .unwrap();
    assert_eq!(val.in_stock_rows, 1);
    assert_eq!(val.matched_in_stock_rows, 1);
    // 2 boxes * 108 EUR (-20% adjusted) = 216 EUR; raw TCGCSV total = 270 EUR; cost = 200 EUR -> P&L = +16 EUR ("higher")
    assert!((val.total_market_value_eur - 216.0).abs() < 0.01);
    assert!((val.unrealized_pnl_eur - 16.0).abs() < 0.01);
    assert_eq!(val.rows[0].unit_tcgcsv_eur, Some(135.0));
    assert_eq!(val.rows[0].total_tcgcsv_eur, Some(270.0));
    assert_eq!(val.rows[0].price_trend, "higher");
}

#[tokio::test]
async fn test_safe_write_mode_formula_protection_and_conflict_detection() {
    let written_ranges = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let written_clone = Arc::clone(&written_ranges);
    let appended = Arc::new(AtomicBool::new(false));
    let appended_clone = Arc::clone(&appended);

    let mock = Router::new()
        .route(
            "/v4/spreadsheets/{id}",
            get(|| async {
                Json(json!({
                    "spreadsheetId": "1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms",
                    "properties": { "title": "Archon Safe Write Test" },
                    "sheets": [
                        { "properties": { "sheetId": 1, "title": "Bilan", "index": 0, "gridProperties": { "rowCount": 10, "columnCount": 3 } } },
                        { "properties": { "sheetId": 2, "title": "Achats", "index": 1, "gridProperties": { "rowCount": 10, "columnCount": 4 } } }
                    ]
                }))
            }),
        )
        .route(
            "/v4/spreadsheets/{id}/values:batchGet",
            get(|Query(params): Query<HashMap<String, String>>| async move {
                let render = params
                    .get("valueRenderOption")
                    .map(String::as_str)
                    .unwrap_or("FORMATTED_VALUE");

                // Single-row fetch for conflict & formula check
                if params
                    .get("ranges")
                    .is_some_and(|r| r.contains("!2:2"))
                {
                    let vals = if render == "FORMULA" {
                        json!([["10/01/2026", "Coffret ETB", 55, "=C2*2"]])
                    } else {
                        json!([["10/01/2026", "Coffret ETB", "55,00 €", "110,00 €"]])
                    };
                    return Json(json!({
                        "valueRanges": [{ "range": "'Achats'!2:2", "values": vals }]
                    }));
                }

                let achats = if render == "FORMULA" {
                    json!([
                        ["Date", "Article", "Prix", "Double"],
                        ["10/01/2026", "Coffret ETB", 55, "=C2*2"]
                    ])
                } else if render == "UNFORMATTED_VALUE" {
                    json!([
                        ["Date", "Article", "Prix", "Double"],
                        ["10/01/2026", "Coffret ETB", 55.0, 110.0]
                    ])
                } else {
                    json!([
                        ["Date", "Article", "Prix", "Double"],
                        ["10/01/2026", "Coffret ETB", "55,00 €", "110,00 €"]
                    ])
                };

                Json(json!({
                    "valueRanges": [
                        { "range": "'Bilan'!A1:C10", "values": [["Total", "100 €"]] },
                        { "range": "'Achats'!A1:D10", "values": achats }
                    ]
                }))
            }),
        )
        .route(
            "/v4/spreadsheets/{id}/values:batchUpdate",
            post(move |Json(body): Json<Value>| {
                let w = Arc::clone(&written_clone);
                async move {
                    if let Some(arr) = body["data"].as_array() {
                        let mut guard = w.lock().unwrap();
                        for item in arr {
                            if let Some(r) = item["range"].as_str() {
                                guard.push(r.to_string());
                            }
                        }
                    }
                    Json(json!({ "totalUpdatedCells": 1 }))
                }
            }),
        )
        .route(
            "/v4/spreadsheets/{id}/values/{range}",
            post(move || {
                let a = Arc::clone(&appended_clone);
                async move {
                    a.store(true, Ordering::SeqCst);
                    Json(json!({ "updates": { "updatedRows": 1 } }))
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    let base_url = format!("http://{addr}");
    let (app, _state) = build_test_app(&base_url).await;

    // 1. Read-only sheet ("Bilan") rejects POST append with 403 WORKSHEET_READ_ONLY
    let ro_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/worksheets/bilan/rows")
                .header("content-type", "application/json")
                .body(Body::from(json!({ "values": ["Test", "10"] }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ro_resp.status(), StatusCode::FORBIDDEN);

    // 2. Editable sheet ("Achats") accepts POST append
    let add_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/worksheets/achats/rows")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "values": ["12/01/2026", "Booster", "5", ""] }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(add_resp.status(), StatusCode::OK);
    assert!(appended.load(Ordering::SeqCst));

    // 3. Conflict check: stale expected_values returns 409 CONFLICT
    let conflict_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/worksheets/achats/rows/2")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "updates": { "1": "New Name" },
                        "expected_values": ["10/01/2026", "OLD STALE NAME", "55,00 €", "110,00 €"]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);

    // 4. Formula protection: trying to update col 1 (text) + col 3 (formula `=C2*2`) ONLY writes col 1 (`B2`) and skips col 3 (`D2`)!
    let edit_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/worksheets/achats/rows/2")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "updates": { "1": "Coffret ETB Updated", "3": "999" },
                        "expected_values": ["10/01/2026", "Coffret ETB", "55,00 €", "110,00 €"]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(edit_resp.status(), StatusCode::OK);
    let ranges = written_ranges.lock().unwrap().clone();
    assert!(ranges.iter().any(|r| r.ends_with("!B2")));
    assert!(!ranges.iter().any(|r| r.ends_with("!D2")));

    // 5. Rejects formula injection ('=...')
    let inject_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/worksheets/achats/rows")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "values": ["12/01/2026", "=SUM(A1:A5)"] }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(inject_resp.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn test_card_link_parsing_cardmarket_tcgplayer_and_others() {
    use kk_tcg_dashboard::market_prices::parse_card_link;

    let cm_lorcana = parse_card_link(
        "https://www.cardmarket.com/fr/Lorcana/Products/Booster-Boxes/The-First-Chapter-Booster-Box?language=2",
    )
    .unwrap();
    assert_eq!(cm_lorcana.platform_label, "Cardmarket");
    assert_eq!(cm_lorcana.category_id, Some(71));
    assert_eq!(cm_lorcana.product_query, "The First Chapter Booster Box");

    let cm_single = parse_card_link(
        "https://www.cardmarket.com/fr/DragonBallSuper/Products/Singles/Special-Tournament-Promos-Fusion-World/Vegeta-FP-007-Fusion-World?language=1",
    )
    .unwrap();
    assert_eq!(cm_single.platform_label, "Cardmarket");
    assert_eq!(cm_single.category_id, Some(80));
    assert!(cm_single.product_query.contains("Vegeta FP 007"));

    let tcg =
        parse_card_link("https://www.tcgplayer.com/product/500001/one-piece-op09-box").unwrap();
    assert_eq!(tcg.platform_label, "TCGplayer");
    assert_eq!(tcg.tcgplayer_product_id, Some(500001));

    let ebay = parse_card_link("https://www.ebay.fr/itm/123456789").unwrap();
    assert_eq!(ebay.platform_label, "eBay");

    assert!(parse_card_link("not a url").is_none());
}

#[tokio::test]
async fn test_export_and_import_price_links_for_partner_sharing() {
    let pool_a = init_db_pool("sqlite::memory:").await.unwrap();
    let market_a = MarketPriceService::new(pool_a);
    market_a
        .save_price_link(&SavePriceLinkRequest {
            item_key: "Display OP09".to_string(),
            item_label: "Display OP09".to_string(),
            product_id: Some(500001),
        })
        .await
        .unwrap();

    let bundle = market_a.export_price_links().await.unwrap();
    assert_eq!(bundle.links.len(), 1);
    assert_eq!(bundle.links[0].product_id, 500001);

    // Partner's fresh SQLite database imports the bundle
    let pool_b = init_db_pool("sqlite::memory:").await.unwrap();
    let market_b = MarketPriceService::new(pool_b);
    let count = market_b.import_price_links(&bundle).await.unwrap();
    assert_eq!(count, 1);

    let re_exported = market_b.export_price_links().await.unwrap();
    assert_eq!(re_exported.links.len(), 1);
    assert_eq!(re_exported.links[0].item_label, "Display OP09");
}
