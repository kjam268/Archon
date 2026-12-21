use crate::error::AppError;
use crate::models::{CellData, CellValue, WorksheetMeta};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;
use tracing::{debug, warn};
use url::Url;

const DEFAULT_SHEETS_API_BASE: &str = "https://sheets.googleapis.com/v4/spreadsheets";
const MAX_RETRY_ATTEMPTS: u32 = 3;

/// Strictly READ-ONLY Google Sheets API v4 client.
///
/// Only implements GET operations for reading spreadsheet metadata and cell values.
/// No write or mutation endpoints exist anywhere in this client.
#[derive(Clone)]
pub struct GoogleSheetsClient {
    http: Client,
    api_base: String,
}

#[derive(Debug, Clone)]
pub struct SpreadsheetMetadata {
    pub spreadsheet_id: String,
    pub title: String,
    pub sheets: Vec<WorksheetMeta>,
}

#[derive(Debug, Clone)]
pub struct RawWorksheetGrid {
    pub meta: WorksheetMeta,
    pub rows: Vec<Vec<CellData>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiSpreadsheetResponse {
    spreadsheet_id: Option<String>,
    properties: Option<ApiSpreadsheetProperties>,
    sheets: Option<Vec<ApiSheet>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiSpreadsheetProperties {
    title: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiSheet {
    properties: ApiSheetProperties,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiSheetProperties {
    sheet_id: i64,
    title: String,
    index: Option<usize>,
    grid_properties: Option<ApiGridProperties>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiGridProperties {
    row_count: Option<usize>,
    column_count: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiBatchGetResponse {
    value_ranges: Option<Vec<ApiValueRange>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiValueRange {
    #[allow(dead_code)]
    range: Option<String>,
    values: Option<Vec<Vec<Value>>>,
}

impl GoogleSheetsClient {
    pub fn new() -> Self {
        Self::with_base_url(DEFAULT_SHEETS_API_BASE)
    }

    pub fn with_base_url(api_base: impl Into<String>) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .expect("Failed to build Google Sheets HTTP client");

        Self {
            http,
            api_base: api_base.into().trim_end_matches('/').to_string(),
        }
    }

    /// Reads spreadsheet metadata (title + all worksheet names and grid dimensions).
    pub async fn fetch_metadata(
        &self,
        access_token: &str,
        spreadsheet_id: &str,
    ) -> Result<SpreadsheetMetadata, AppError> {
        let mut url = Url::parse(&format!("{}/{}", self.api_base, spreadsheet_id))
            .map_err(|e| AppError::InvalidSpreadsheetId(e.to_string()))?;

        url.query_pairs_mut().append_pair(
            "fields",
            "spreadsheetId,properties.title,sheets.properties(sheetId,title,index,gridProperties(rowCount,columnCount))",
        );

        let api_resp: ApiSpreadsheetResponse = self.get_json_with_retry(url, access_token).await?;

        let title = api_resp
            .properties
            .and_then(|p| p.title)
            .unwrap_or_else(|| "Untitled Spreadsheet".to_string());

        let sheets = api_resp
            .sheets
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(idx, s)| {
                let grid = s.properties.grid_properties;
                WorksheetMeta {
                    sheet_id: s.properties.sheet_id,
                    title: s.properties.title,
                    index: s.properties.index.unwrap_or(idx),
                    row_count: grid.as_ref().and_then(|g| g.row_count).unwrap_or(0),
                    column_count: grid.as_ref().and_then(|g| g.column_count).unwrap_or(0),
                }
            })
            .collect();

        Ok(SpreadsheetMetadata {
            spreadsheet_id: api_resp
                .spreadsheet_id
                .unwrap_or_else(|| spreadsheet_id.to_string()),
            title,
            sheets,
        })
    }

    /// Reads calculated cell values for all worksheets in a single pair of read-only `values:batchGet` calls:
    /// 1) `FORMATTED_VALUE` for Google Sheets' exact display strings (currency, dates, percentages)
    /// 2) `UNFORMATTED_VALUE` with `FORMATTED_STRING` dates for exact numeric sorting & charts.
    /// Never requests `FORMULA` text.
    pub async fn fetch_all_worksheets(
        &self,
        access_token: &str,
        metadata: &SpreadsheetMetadata,
    ) -> Result<Vec<RawWorksheetGrid>, AppError> {
        if metadata.sheets.is_empty() {
            return Ok(Vec::new());
        }

        let ranges: Vec<String> = metadata
            .sheets
            .iter()
            .map(|s| format_sheet_range(&s.title))
            .collect();

        let formatted_ranges = self
            .batch_get_values(
                access_token,
                &metadata.spreadsheet_id,
                &ranges,
                "FORMATTED_VALUE",
            )
            .await?;

        let unformatted_ranges = self
            .batch_get_values(
                access_token,
                &metadata.spreadsheet_id,
                &ranges,
                "UNFORMATTED_VALUE",
            )
            .await?;

        let mut grids = Vec::with_capacity(metadata.sheets.len());
        for (idx, meta) in metadata.sheets.iter().enumerate() {
            let fmt_rows = formatted_ranges
                .get(idx)
                .and_then(|vr| vr.values.as_ref())
                .cloned()
                .unwrap_or_default();
            let raw_rows = unformatted_ranges
                .get(idx)
                .and_then(|vr| vr.values.as_ref())
                .cloned()
                .unwrap_or_default();

            let rows = merge_formatted_and_raw_rows(&fmt_rows, &raw_rows);
            grids.push(RawWorksheetGrid {
                meta: meta.clone(),
                rows,
            });
        }

        Ok(grids)
    }

    async fn batch_get_values(
        &self,
        access_token: &str,
        spreadsheet_id: &str,
        ranges: &[String],
        value_render_option: &str,
    ) -> Result<Vec<ApiValueRange>, AppError> {
        let mut url = Url::parse(&format!(
            "{}/{}/values:batchGet",
            self.api_base, spreadsheet_id
        ))
        .map_err(|e| AppError::InvalidSpreadsheetId(e.to_string()))?;

        {
            let mut pairs = url.query_pairs_mut();
            for range in ranges {
                pairs.append_pair("ranges", range);
            }
            pairs.append_pair("valueRenderOption", value_render_option);
            pairs.append_pair("dateTimeRenderOption", "FORMATTED_STRING");
            pairs.append_pair("majorDimension", "ROWS");
        }

        let resp: ApiBatchGetResponse = self.get_json_with_retry(url, access_token).await?;
        Ok(resp.value_ranges.unwrap_or_default())
    }

    async fn get_json_with_retry<T: for<'de> Deserialize<'de>>(
        &self,
        url: Url,
        access_token: &str,
    ) -> Result<T, AppError> {
        let mut last_err: Option<AppError> = None;

        for attempt in 1..=MAX_RETRY_ATTEMPTS {
            debug!(
                attempt = attempt,
                path = url.path(),
                "GET Google Sheets API"
            );

            let result = self
                .http
                .get(url.clone())
                .bearer_auth(access_token)
                .send()
                .await;

            match result {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        return resp.json::<T>().await.map_err(|e| {
                            AppError::UnexpectedStructure(format!(
                                "Failed to decode Google Sheets API response: {e}"
                            ))
                        });
                    }

                    let body = resp.text().await.unwrap_or_default();
                    let err = map_google_http_error(status, &body);

                    let should_retry =
                        status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error();
                    if should_retry && attempt < MAX_RETRY_ATTEMPTS {
                        let backoff_ms = 400 * u64::from(attempt) * u64::from(attempt);
                        warn!(
                            attempt = attempt,
                            status = %status,
                            backoff_ms = backoff_ms,
                            "Transient Google Sheets API error; retrying"
                        );
                        tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                        last_err = Some(err);
                        continue;
                    }
                    return Err(err);
                }
                Err(e) => {
                    let err = AppError::NetworkError(e.to_string());
                    if attempt < MAX_RETRY_ATTEMPTS {
                        let backoff_ms = 400 * u64::from(attempt) * u64::from(attempt);
                        warn!(
                            attempt = attempt,
                            backoff_ms = backoff_ms,
                            error = %e,
                            "Network error contacting Google Sheets API; retrying"
                        );
                        tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                        last_err = Some(err);
                        continue;
                    }
                    return Err(err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| AppError::NetworkError("Request failed".to_string())))
    }
}

impl Default for GoogleSheetsClient {
    fn default() -> Self {
        Self::new()
    }
}

/// Safely quotes a worksheet title in A1 notation (single quotes escaped by doubling).
pub fn format_sheet_range(sheet_title: &str) -> String {
    let escaped = sheet_title.replace('\'', "''");
    format!("'{escaped}'")
}

fn map_google_http_error(status: StatusCode, body: &str) -> AppError {
    match status {
        StatusCode::UNAUTHORIZED => AppError::NotAuthenticated,
        StatusCode::FORBIDDEN => AppError::GooglePermissionDenied,
        StatusCode::NOT_FOUND => AppError::SpreadsheetNotFound,
        StatusCode::TOO_MANY_REQUESTS => AppError::GoogleRateLimited,
        _ => {
            let short = if body.len() > 240 {
                format!("{}...", &body[..240])
            } else {
                body.to_string()
            };
            AppError::GoogleApiError(format!("HTTP {status}: {short}"))
        }
    }
}

/// Merges Google Sheets `FORMATTED_VALUE` and `UNFORMATTED_VALUE` grids into typed `CellData`.
pub fn merge_formatted_and_raw_rows(
    formatted_rows: &[Vec<Value>],
    raw_rows: &[Vec<Value>],
) -> Vec<Vec<CellData>> {
    let total_rows = formatted_rows.len().max(raw_rows.len());
    let mut output = Vec::with_capacity(total_rows);

    for r in 0..total_rows {
        let fmt_row = formatted_rows.get(r);
        let raw_row = raw_rows.get(r);
        let col_count = fmt_row.map_or(0, Vec::len).max(raw_row.map_or(0, Vec::len));

        let mut row_cells = Vec::with_capacity(col_count);
        for c in 0..col_count {
            let fmt_val = fmt_row.and_then(|row| row.get(c));
            let raw_val = raw_row.and_then(|row| row.get(c));
            row_cells.push(parse_cell(fmt_val, raw_val));
        }
        output.push(row_cells);
    }

    output
}

fn parse_cell(fmt_val: Option<&Value>, raw_val: Option<&Value>) -> CellData {
    let formatted = match fmt_val {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    };

    let raw = match raw_val {
        None | Some(Value::Null) => {
            if formatted.trim().is_empty() {
                CellValue::Empty
            } else if looks_like_date(&formatted) {
                CellValue::Date(formatted.clone())
            } else {
                CellValue::Text(formatted.clone())
            }
        }
        Some(Value::Bool(b)) => CellValue::Bool(*b),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(f) => CellValue::Number(f),
            None => CellValue::Text(formatted.clone()),
        },
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                CellValue::Empty
            } else if looks_like_date(trimmed) {
                CellValue::Date(trimmed.to_string())
            } else {
                CellValue::Text(s.clone())
            }
        }
        Some(other) => CellValue::Text(other.to_string()),
    };

    let display = if !formatted.is_empty() {
        formatted
    } else {
        match &raw {
            CellValue::Empty => String::new(),
            CellValue::Number(n) => format_number_fallback(*n),
            CellValue::Bool(b) => b.to_string(),
            CellValue::Date(d) | CellValue::Text(d) => d.clone(),
        }
    };

    CellData {
        raw,
        formatted: display,
    }
}

/// Detects common ISO, French (DD/MM/YYYY), and slash/dash date strings.
pub fn looks_like_date(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 8 || t.len() > 25 {
        return false;
    }
    let bytes = t.as_bytes();
    // YYYY-MM-DD or YYYY/MM/DD
    if bytes.len() >= 10
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && (bytes[4] == b'-' || bytes[4] == b'/')
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && (bytes[7] == b'-' || bytes[7] == b'/')
        && bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return true;
    }
    // DD/MM/YYYY or DD-MM-YYYY (French & European Google Sheets default)
    if bytes.len() >= 10
        && bytes[0..2].iter().all(u8::is_ascii_digit)
        && (bytes[2] == b'/' || bytes[2] == b'-')
        && bytes[3..5].iter().all(u8::is_ascii_digit)
        && (bytes[5] == b'/' || bytes[5] == b'-')
        && bytes[6..10].iter().all(u8::is_ascii_digit)
    {
        return true;
    }
    false
}

fn format_number_fallback(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e12 {
        format!("{n:.0}")
    } else {
        format!("{n:.2}")
    }
}
