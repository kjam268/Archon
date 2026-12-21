use crate::dashboard::parse_worksheet;
use crate::error::AppError;
use crate::google_auth::GoogleAuthService;
use crate::google_sheets::GoogleSheetsClient;
use crate::models::{SpreadsheetConfig, SyncStatus, TestConnectionResponse, WorkbookSnapshot};
use crate::spreadsheet_config::{load_config, save_config};
use chrono::{DateTime, Duration, Utc};
use sqlx::{Row, SqlitePool};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};
use tracing::{info, warn};

struct CacheState {
    snapshot: Option<WorkbookSnapshot>,
    last_attempt_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
}

pub struct SyncService {
    pool: SqlitePool,
    auth: Arc<GoogleAuthService>,
    sheets: GoogleSheetsClient,
    default_refresh_secs: u64,
    cache: RwLock<CacheState>,
    is_syncing: AtomicBool,
    sync_mutex: Mutex<()>,
}

impl SyncService {
    pub async fn new(
        pool: SqlitePool,
        auth: Arc<GoogleAuthService>,
        sheets: GoogleSheetsClient,
        default_refresh_secs: u64,
    ) -> Result<Self, AppError> {
        let initial_snapshot = load_cached_snapshot(&pool).await.unwrap_or_else(|e| {
            warn!(error = %e, "Could not load cached snapshot from SQLite; starting empty");
            None
        });

        Ok(Self {
            pool,
            auth,
            sheets,
            default_refresh_secs,
            cache: RwLock::new(CacheState {
                snapshot: initial_snapshot,
                last_attempt_at: None,
                last_error: None,
            }),
            is_syncing: AtomicBool::new(false),
            sync_mutex: Mutex::new(()),
        })
    }

    pub async fn get_config(&self) -> Result<SpreadsheetConfig, AppError> {
        load_config(&self.pool, self.default_refresh_secs).await
    }

    pub async fn save_config(&self, cfg: &SpreadsheetConfig) -> Result<(), AppError> {
        save_config(&self.pool, cfg).await
    }

    pub async fn get_cached_snapshot(&self) -> Option<WorkbookSnapshot> {
        self.cache.read().await.snapshot.clone()
    }

    /// Computes whether the currently cached data is stale (either because the last sync failed
    /// or because the cache is older than 2x the configured refresh interval).
    pub async fn sync_status(&self) -> SyncStatus {
        let cfg = self.get_config().await.unwrap_or_default();
        let guard = self.cache.read().await;
        let last_synced_at = guard.snapshot.as_ref().map(|s| s.synced_at);
        let stale_threshold = Duration::seconds((cfg.refresh_interval_secs * 2).max(120) as i64);

        let is_stale = match last_synced_at {
            None => false,
            Some(ts) => guard.last_error.is_some() || (Utc::now() - ts) > stale_threshold,
        };

        SyncStatus {
            is_syncing: self.is_syncing.load(Ordering::SeqCst),
            has_cached_data: guard.snapshot.is_some(),
            last_synced_at,
            last_attempt_at: guard.last_attempt_at,
            last_error: guard.last_error.clone(),
            is_stale,
            refresh_interval_secs: cfg.refresh_interval_secs,
        }
    }

    /// Tests connectivity to the configured spreadsheet (or a supplied spreadsheet ID)
    /// by reading its metadata only.
    pub async fn test_connection(
        &self,
        override_spreadsheet_id: Option<&str>,
    ) -> Result<TestConnectionResponse, AppError> {
        let spreadsheet_id = if let Some(id) = override_spreadsheet_id {
            id.to_string()
        } else {
            let cfg = self.get_config().await?;
            cfg.spreadsheet_id
                .ok_or(AppError::SpreadsheetNotConfigured)?
        };

        let access_token = self.auth.get_valid_access_token().await?;
        let meta = self
            .sheets
            .fetch_metadata(&access_token, &spreadsheet_id)
            .await?;

        Ok(TestConnectionResponse {
            ok: true,
            spreadsheet_id: meta.spreadsheet_id,
            spreadsheet_title: meta.title,
            worksheet_count: meta.sheets.len(),
            worksheet_names: meta.sheets.into_iter().map(|s| s.title).collect(),
        })
    }

    /// Performs a read-only sync from Google Sheets into the in-memory and SQLite cache.
    ///
    /// - Single-flight protected: avoids duplicate simultaneous requests to Google APIs.
    /// - Never overwrites valid cached data when a sync fails.
    pub async fn sync_now(&self) -> Result<WorkbookSnapshot, AppError> {
        // Prevent simultaneous redundant Google API calls.
        let _lock = self.sync_mutex.lock().await;
        self.is_syncing.store(true, Ordering::SeqCst);

        let result = self.perform_sync_inner().await;

        self.is_syncing.store(false, Ordering::SeqCst);

        match result {
            Ok(snapshot) => {
                let mut guard = self.cache.write().await;
                guard.snapshot = Some(snapshot.clone());
                guard.last_attempt_at = Some(Utc::now());
                guard.last_error = None;
                Ok(snapshot)
            }
            Err(err) => {
                // Keep any previously valid cached snapshot intact!
                let mut guard = self.cache.write().await;
                guard.last_attempt_at = Some(Utc::now());
                guard.last_error = Some(err.to_string());
                warn!(error = %err, "Google Sheets sync failed; retaining previous cached snapshot");
                Err(err)
            }
        }
    }

    async fn perform_sync_inner(&self) -> Result<WorkbookSnapshot, AppError> {
        let mut cfg = self.get_config().await?;
        let spreadsheet_id = cfg
            .spreadsheet_id
            .clone()
            .ok_or(AppError::SpreadsheetNotConfigured)?;

        let access_token = self.auth.get_valid_access_token().await?;
        let metadata = self
            .sheets
            .fetch_metadata(&access_token, &spreadsheet_id)
            .await?;

        let raw_grids = self
            .sheets
            .fetch_all_worksheets(&access_token, &metadata)
            .await?;

        let worksheets = raw_grids.into_iter().map(parse_worksheet).collect();
        let synced_at = Utc::now();

        let snapshot = WorkbookSnapshot {
            spreadsheet_id: metadata.spreadsheet_id.clone(),
            spreadsheet_title: metadata.title.clone(),
            synced_at,
            worksheets,
        };

        // Persist title in config if changed
        if cfg.spreadsheet_title.as_deref() != Some(metadata.title.as_str()) {
            cfg.spreadsheet_title = Some(metadata.title.clone());
            let _ = save_config(&self.pool, &cfg).await;
        }

        // Persist snapshot in SQLite cache
        save_cached_snapshot(&self.pool, &snapshot).await?;

        info!(
            spreadsheet = %snapshot.spreadsheet_title,
            worksheets = snapshot.worksheets.len(),
            "Synchronized Google Sheets workbook (read-only)"
        );

        Ok(snapshot)
    }

    /// Clears the local cached snapshot (e.g. when switching spreadsheets or disconnecting).
    pub async fn clear_cache(&self) -> Result<(), AppError> {
        {
            let mut guard = self.cache.write().await;
            guard.snapshot = None;
            guard.last_error = None;
        }
        sqlx::query("DELETE FROM sync_cache")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Safely appends a new row to an editable worksheet, then immediately refreshes the cache.
    pub async fn append_worksheet_row(
        &self,
        sheet_title: &str,
        values: &[String],
    ) -> Result<WorkbookSnapshot, AppError> {
        if !self.auth.has_write_scope() {
            return Err(AppError::WriteScopeRequired);
        }
        let cfg = self.get_config().await?;
        let spreadsheet_id = cfg
            .spreadsheet_id
            .ok_or(AppError::SpreadsheetNotConfigured)?;

        let access_token = self.auth.get_valid_access_token().await?;
        self.sheets
            .append_row(&access_token, &spreadsheet_id, sheet_title, values)
            .await?;

        info!(sheet = %sheet_title, "Appended new row to Google Sheet");
        self.sync_now().await
    }

    /// Safely updates non-formula cells in a specific 1-based Google Sheets row:
    /// 1. Verifies write scope.
    /// 2. Fetches live row values and formula flags from Google Sheets.
    /// 3. Performs optimistic conflict detection against `expected_values`.
    /// 4. Skips any cell containing a formula (`=...`) so formulas are never overwritten.
    /// 5. Immediately refreshes the cache so recalculated values appear in Archon.
    pub async fn update_worksheet_row(
        &self,
        sheet_title: &str,
        sheet_row: usize,
        updates: &std::collections::HashMap<usize, String>,
        expected_values: Option<&[String]>,
    ) -> Result<WorkbookSnapshot, AppError> {
        if sheet_row < 2 {
            return Err(AppError::InvalidInput(
                "Header row cannot be edited.".to_string(),
            ));
        }
        if !self.auth.has_write_scope() {
            return Err(AppError::WriteScopeRequired);
        }

        let cfg = self.get_config().await?;
        let spreadsheet_id = cfg
            .spreadsheet_id
            .ok_or(AppError::SpreadsheetNotConfigured)?;

        let access_token = self.auth.get_valid_access_token().await?;
        let (live_values, live_formulas) = self
            .sheets
            .fetch_single_row_state(&access_token, &spreadsheet_id, sheet_title, sheet_row)
            .await?;

        // Optimistic conflict check: ensure non-formula cells still match what the user saw
        if let Some(expected) = expected_values {
            for (col_idx, exp_val) in expected.iter().enumerate() {
                let is_formula = live_formulas.get(col_idx).copied().unwrap_or(false);
                if is_formula {
                    continue;
                }
                let live_val = live_values.get(col_idx).map(String::as_str).unwrap_or("");
                if live_val.trim() != exp_val.trim() {
                    return Err(AppError::RowConflict(sheet_row));
                }
            }
        }

        // Build safe cell updates, strictly excluding any cell that contains a formula
        let mut safe_updates: Vec<(usize, String)> = Vec::new();
        for (&col_idx, new_val) in updates {
            let is_formula = live_formulas.get(col_idx).copied().unwrap_or(false);
            if is_formula {
                warn!(
                    sheet = %sheet_title,
                    row = sheet_row,
                    col = col_idx,
                    "Skipped updating formula cell to protect workbook calculations"
                );
                continue;
            }
            // Reject attempts to inject formulas starting with '=' through the UI
            if new_val.trim_start().starts_with('=') {
                return Err(AppError::InvalidInput(
                    "Writing formulas ('=...') from Archon is disabled for safety. Edit formulas directly in Google Sheets."
                        .to_string(),
                ));
            }
            safe_updates.push((col_idx, new_val.clone()));
        }

        if safe_updates.is_empty() {
            return self.sync_now().await;
        }

        self.sheets
            .update_cells_in_row(
                &access_token,
                &spreadsheet_id,
                sheet_title,
                sheet_row,
                &safe_updates,
            )
            .await?;

        info!(
            sheet = %sheet_title,
            row = sheet_row,
            cells = safe_updates.len(),
            "Updated non-formula cells in Google Sheet"
        );
        self.sync_now().await
    }

    /// Spawns the background auto-refresh task.
    /// Dynamically checks the configured refresh interval so changes take effect without restart.
    pub fn spawn_auto_sync(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(5));
            loop {
                ticker.tick().await;

                let (authenticated, _) = service.auth.auth_summary();
                if !authenticated {
                    continue;
                }

                let Ok(cfg) = service.get_config().await else {
                    continue;
                };
                if cfg.spreadsheet_id.is_none() {
                    continue;
                }

                let should_sync = {
                    let guard = service.cache.read().await;
                    let interval = Duration::seconds(cfg.refresh_interval_secs as i64);
                    match guard.last_attempt_at {
                        None => match &guard.snapshot {
                            None => true,
                            Some(snap) => (Utc::now() - snap.synced_at) >= interval,
                        },
                        Some(last_try) => (Utc::now() - last_try) >= interval,
                    }
                };

                if should_sync && !service.is_syncing.load(Ordering::SeqCst) {
                    let _ = service.sync_now().await;
                }
            }
        })
    }
}

async fn load_cached_snapshot(pool: &SqlitePool) -> Result<Option<WorkbookSnapshot>, AppError> {
    let row = sqlx::query("SELECT payload_json FROM sync_cache WHERE id = 1")
        .fetch_optional(pool)
        .await?;

    if let Some(row) = row {
        let json: String = row.get("payload_json");
        let snapshot: WorkbookSnapshot = serde_json::from_str(&json)
            .map_err(|e| AppError::StorageError(format!("Invalid cached snapshot JSON: {e}")))?;
        Ok(Some(snapshot))
    } else {
        Ok(None)
    }
}

async fn save_cached_snapshot(
    pool: &SqlitePool,
    snapshot: &WorkbookSnapshot,
) -> Result<(), AppError> {
    let payload_json =
        serde_json::to_string(snapshot).map_err(|e| AppError::StorageError(e.to_string()))?;

    sqlx::query(
        "INSERT INTO sync_cache (id, spreadsheet_id, spreadsheet_title, payload_json, synced_at)
         VALUES (1, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            spreadsheet_id = excluded.spreadsheet_id,
            spreadsheet_title = excluded.spreadsheet_title,
            payload_json = excluded.payload_json,
            synced_at = excluded.synced_at",
    )
    .bind(&snapshot.spreadsheet_id)
    .bind(&snapshot.spreadsheet_title)
    .bind(payload_json)
    .bind(snapshot.synced_at.to_rfc3339())
    .execute(pool)
    .await?;

    Ok(())
}
