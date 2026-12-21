use crate::error::AppError;
use crate::models::SpreadsheetConfig;
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;
use url::Url;

pub const MIN_REFRESH_INTERVAL_SECS: u64 = 15;
pub const MAX_REFRESH_INTERVAL_SECS: u64 = 3600;
pub const DEFAULT_REFRESH_INTERVAL_SECS: u64 = 60;

/// Extracts a Google Spreadsheet ID from either a full Google Sheets URL
/// or a direct spreadsheet ID string.
pub fn extract_spreadsheet_id(input: &str) -> Result<String, AppError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidSpreadsheetUrl(
            "Please enter a Google Sheets URL or spreadsheet ID.".to_string(),
        ));
    }

    // If it looks like a URL (starts with http:// or https:// or contains google.com)
    if trimmed.contains("://") || trimmed.contains("docs.google.com") {
        let normalized = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("https://{trimmed}")
        };

        let parsed = Url::parse(&normalized).map_err(|_| {
            AppError::InvalidSpreadsheetUrl(
                "Could not parse the provided URL. Paste the full Google Sheets link.".to_string(),
            )
        })?;

        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        if host != "docs.google.com" && host != "sheets.google.com" {
            return Err(AppError::InvalidSpreadsheetUrl(format!(
                "Expected a Google Sheets URL (docs.google.com), got host '{host}'."
            )));
        }

        let segments: Vec<&str> = parsed
            .path_segments()
            .map(|s| s.filter(|seg| !seg.is_empty()).collect())
            .unwrap_or_default();

        // Standard format: /spreadsheets/d/<ID>/...
        // Also supports /spreadsheets/u/0/d/<ID>/...
        let d_pos = segments.iter().position(|&s| s == "d");
        let has_spreadsheets = segments.iter().any(|&s| s == "spreadsheets");
        if !has_spreadsheets {
            return Err(AppError::InvalidSpreadsheetUrl(
                "URL does not point to a Google Sheets spreadsheet (/spreadsheets/d/...)."
                    .to_string(),
            ));
        }

        if let Some(pos) = d_pos {
            if let Some(id_candidate) = segments.get(pos + 1) {
                return validate_spreadsheet_id(id_candidate);
            }
        }

        return Err(AppError::InvalidSpreadsheetUrl(
            "Could not find the spreadsheet ID in the Google Sheets URL.".to_string(),
        ));
    }

    // Otherwise treat as a direct spreadsheet ID
    validate_spreadsheet_id(trimmed)
}

/// Validates a raw Google Spreadsheet ID.
pub fn validate_spreadsheet_id(id: &str) -> Result<String, AppError> {
    let trimmed = id.trim();
    if trimmed.len() < 15 || trimmed.len() > 128 {
        return Err(AppError::InvalidSpreadsheetId(
            "Spreadsheet ID length looks invalid (expected at least 15 characters).".to_string(),
        ));
    }

    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AppError::InvalidSpreadsheetId(
            "Spreadsheet ID may only contain letters, numbers, hyphens, and underscores."
                .to_string(),
        ));
    }

    Ok(trimmed.to_string())
}

pub fn clamp_refresh_interval(secs: u64) -> u64 {
    secs.clamp(MIN_REFRESH_INTERVAL_SECS, MAX_REFRESH_INTERVAL_SECS)
}

pub async fn load_config(
    pool: &SqlitePool,
    default_refresh_secs: u64,
) -> Result<SpreadsheetConfig, AppError> {
    let row = sqlx::query(
        "SELECT spreadsheet_url, spreadsheet_id, spreadsheet_title, refresh_interval_secs, worksheet_mapping_json, updated_at
         FROM app_config WHERE id = 1",
    )
    .fetch_optional(pool)
    .await?;

    if let Some(row) = row {
        let mapping_json: String = row.get("worksheet_mapping_json");
        let worksheet_mapping: HashMap<String, String> =
            serde_json::from_str(&mapping_json).unwrap_or_default();
        let updated_str: String = row.get("updated_at");
        let updated_at = DateTime::parse_from_rfc3339(&updated_str)
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        let refresh_i64: i64 = row.get("refresh_interval_secs");

        Ok(SpreadsheetConfig {
            spreadsheet_url: row.get("spreadsheet_url"),
            spreadsheet_id: row.get("spreadsheet_id"),
            spreadsheet_title: row.get("spreadsheet_title"),
            refresh_interval_secs: clamp_refresh_interval(refresh_i64.max(1) as u64),
            worksheet_mapping,
            updated_at,
        })
    } else {
        Ok(SpreadsheetConfig {
            refresh_interval_secs: clamp_refresh_interval(default_refresh_secs),
            ..SpreadsheetConfig::default()
        })
    }
}

pub async fn save_config(pool: &SqlitePool, cfg: &SpreadsheetConfig) -> Result<(), AppError> {
    let mapping_json = serde_json::to_string(&cfg.worksheet_mapping)
        .map_err(|e| AppError::StorageError(e.to_string()))?;
    let updated_at = Utc::now().to_rfc3339();
    let refresh_secs = clamp_refresh_interval(cfg.refresh_interval_secs) as i64;

    sqlx::query(
        "INSERT INTO app_config (id, spreadsheet_url, spreadsheet_id, spreadsheet_title, refresh_interval_secs, worksheet_mapping_json, updated_at)
         VALUES (1, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            spreadsheet_url = excluded.spreadsheet_url,
            spreadsheet_id = excluded.spreadsheet_id,
            spreadsheet_title = excluded.spreadsheet_title,
            refresh_interval_secs = excluded.refresh_interval_secs,
            worksheet_mapping_json = excluded.worksheet_mapping_json,
            updated_at = excluded.updated_at",
    )
    .bind(&cfg.spreadsheet_url)
    .bind(&cfg.spreadsheet_id)
    .bind(&cfg.spreadsheet_title)
    .bind(refresh_secs)
    .bind(mapping_json)
    .bind(updated_at)
    .execute(pool)
    .await?;

    Ok(())
}
