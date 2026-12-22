use crate::error::AppError;
use crate::models::{CellData, CellValue, WorksheetMeta};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tracing::{debug, warn};
use url::Url;

const DEFAULT_SHEETS_API_BASE: &str = "https://sheets.googleapis.com/v4/spreadsheets";
const MAX_RETRY_ATTEMPTS: u32 = 3;

/// Google Sheets API v4 client supporting read operations plus Safe Write Mode
/// (appending rows and updating non-formula cells on approved input sheets).
#[derive(Clone)]
pub struct GoogleSheetsClient {
    http: Client,
    api_base: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BatchUpdateValuesBody {
    value_input_option: &'static str,
    data: Vec<ValueRangeUpdate>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ValueRangeUpdate {
    range: String,
    values: Vec<Vec<String>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppendValuesBody {
    values: Vec<Vec<String>>,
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
struct ApiHyperlinksSpreadsheetResponse {
    sheets: Option<Vec<ApiHyperlinkSheet>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiHyperlinkSheet {
    properties: Option<ApiHyperlinkSheetProps>,
    data: Option<Vec<ApiHyperlinkGridData>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiHyperlinkSheetProps {
    title: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiHyperlinkGridData {
    row_data: Option<Vec<ApiHyperlinkRow>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiHyperlinkRow {
    values: Option<Vec<ApiHyperlinkCell>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiHyperlinkCell {
    hyperlink: Option<String>,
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

    /// Reads calculated cell values and formula flags for all worksheets:
    /// 1) `FORMATTED_VALUE` for Google Sheets' exact display strings (currency, dates, percentages)
    /// 2) `UNFORMATTED_VALUE` with `FORMATTED_STRING` dates for exact numeric sorting & charts
    /// 3) `FORMULA` solely to detect which cells contain formulas (`=...`) so Safe Write Mode locks them.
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

        let formula_ranges = self
            .batch_get_values(access_token, &metadata.spreadsheet_id, &ranges, "FORMULA")
            .await
            .unwrap_or_default();

        // Best-effort fetch of rich-text cell hyperlinks (e.g. Stock's "Cardmarket ↗" links)
        let hyperlinks_by_sheet = self
            .fetch_sheet_hyperlinks(access_token, &metadata.spreadsheet_id)
            .await
            .unwrap_or_default();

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
            let form_rows = formula_ranges
                .get(idx)
                .and_then(|vr| vr.values.as_ref())
                .cloned()
                .unwrap_or_default();
            let link_rows = hyperlinks_by_sheet
                .get(&meta.title)
                .cloned()
                .unwrap_or_default();

            let rows =
                merge_formatted_raw_formula_and_links(&fmt_rows, &raw_rows, &form_rows, &link_rows);
            grids.push(RawWorksheetGrid {
                meta: meta.clone(),
                rows,
            });
        }

        Ok(grids)
    }

    async fn fetch_sheet_hyperlinks(
        &self,
        access_token: &str,
        spreadsheet_id: &str,
    ) -> Result<std::collections::HashMap<String, Vec<Vec<Option<String>>>>, AppError> {
        let mut url = Url::parse(&format!("{}/{}", self.api_base, spreadsheet_id))
            .map_err(|e| AppError::InvalidSpreadsheetId(e.to_string()))?;

        url.query_pairs_mut().append_pair(
            "fields",
            "sheets(properties.title,data.rowData.values.hyperlink)",
        );

        let resp: ApiHyperlinksSpreadsheetResponse =
            self.get_json_with_retry(url, access_token).await?;

        let mut map = std::collections::HashMap::new();
        for sheet in resp.sheets.unwrap_or_default() {
            let Some(title) = sheet.properties.map(|p| p.title) else {
                continue;
            };
            let rows = sheet
                .data
                .unwrap_or_default()
                .into_iter()
                .next()
                .and_then(|d| d.row_data)
                .unwrap_or_default()
                .into_iter()
                .map(|r| {
                    r.values
                        .unwrap_or_default()
                        .into_iter()
                        .map(|c| c.hyperlink)
                        .collect()
                })
                .collect();
            map.insert(title, rows);
        }
        Ok(map)
    }

    /// Reads a single 1-based row's formatted values and formula flags directly from Google Sheets
    /// for optimistic conflict checking and formula protection before updating.
    pub async fn fetch_single_row_state(
        &self,
        access_token: &str,
        spreadsheet_id: &str,
        sheet_title: &str,
        sheet_row_number: usize,
    ) -> Result<(Vec<String>, Vec<bool>), AppError> {
        let row_range = format!(
            "{}!{sheet_row_number}:{sheet_row_number}",
            format_sheet_range(sheet_title)
        );
        let ranges = vec![row_range];

        let fmt = self
            .batch_get_values(access_token, spreadsheet_id, &ranges, "FORMATTED_VALUE")
            .await?;
        let formulas = self
            .batch_get_values(access_token, spreadsheet_id, &ranges, "FORMULA")
            .await
            .unwrap_or_default();

        let formatted_cells = fmt
            .first()
            .and_then(|vr| vr.values.as_ref())
            .and_then(|rows| rows.first())
            .map(|r| r.iter().map(value_to_string).collect())
            .unwrap_or_default();

        let formula_flags = formulas
            .first()
            .and_then(|vr| vr.values.as_ref())
            .and_then(|rows| rows.first())
            .map(|r| r.iter().map(is_formula_value).collect())
            .unwrap_or_default();

        Ok((formatted_cells, formula_flags))
    }

    /// Updates specific individual cells in a row (skipping any formula cells) via `values:batchUpdate`.
    pub async fn update_cells_in_row(
        &self,
        access_token: &str,
        spreadsheet_id: &str,
        sheet_title: &str,
        sheet_row_number: usize,
        cell_updates: &[(usize, String)],
    ) -> Result<(), AppError> {
        if cell_updates.is_empty() {
            return Ok(());
        }

        let quoted_sheet = format_sheet_range(sheet_title);
        let data: Vec<ValueRangeUpdate> = cell_updates
            .iter()
            .map(|(col_idx, value)| {
                let col_letter = column_index_to_a1(*col_idx);
                ValueRangeUpdate {
                    range: format!("{quoted_sheet}!{col_letter}{sheet_row_number}"),
                    values: vec![vec![value.clone()]],
                }
            })
            .collect();

        let url = format!("{}/{}/values:batchUpdate", self.api_base, spreadsheet_id);
        let body = BatchUpdateValuesBody {
            value_input_option: "USER_ENTERED",
            data,
        };

        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .json(&body)
            .send()
            .await
            .map_err(|e| AppError::NetworkError(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(map_google_http_error(status, &text));
        }

        Ok(())
    }

    /// Appends a new row to an editable worksheet via `values/{range}:append`.
    pub async fn append_row(
        &self,
        access_token: &str,
        spreadsheet_id: &str,
        sheet_title: &str,
        values: &[String],
    ) -> Result<(), AppError> {
        let range = format!("{}!A1", format_sheet_range(sheet_title));
        let encoded_range =
            url::form_urlencoded::byte_serialize(range.as_bytes()).collect::<String>();
        let mut url = Url::parse(&format!(
            "{}/{}/values/{}:append",
            self.api_base, spreadsheet_id, encoded_range
        ))
        .map_err(|e| AppError::InvalidSpreadsheetId(e.to_string()))?;

        url.query_pairs_mut()
            .append_pair("valueInputOption", "USER_ENTERED")
            .append_pair("insertDataOption", "INSERT_ROWS");

        let body = AppendValuesBody {
            values: vec![values.to_vec()],
        };

        let resp = self
            .http
            .post(url)
            .bearer_auth(access_token)
            .json(&body)
            .send()
            .await
            .map_err(|e| AppError::NetworkError(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(map_google_http_error(status, &text));
        }

        Ok(())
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
    let lower = body.to_ascii_lowercase();
    match status {
        StatusCode::BAD_REQUEST
            if lower.contains("must not be an office file")
                || lower.contains("not supported for this document") =>
        {
            AppError::GoogleApiError(
                "This file is still an Excel (.xlsx) Office document in Google Drive. Open it in Google Sheets, choose File → Save as Google Sheets, and paste the new Google Sheets URL in Settings."
                    .to_string(),
            )
        }
        StatusCode::UNAUTHORIZED => AppError::NotAuthenticated,
        StatusCode::FORBIDDEN => {
            if lower.contains("service_disabled")
                || lower.contains("has not been used in project")
                || lower.contains("is disabled")
            {
                AppError::GoogleApiError(
                    "Google Sheets API is not enabled in your Google Cloud project. Enable 'Google Sheets API' in Google Cloud Console and retry."
                        .to_string(),
                )
            } else if lower.contains("insufficient")
                || lower.contains("access_token_scope_insufficient")
            {
                AppError::GoogleApiError(
                    "Google Sheets read-only permission was not granted during sign-in. Disconnect and reconnect your Google account, making sure the Google Sheets checkbox is ticked."
                        .to_string(),
                )
            } else {
                AppError::GooglePermissionDenied
            }
        }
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

/// Converts a 0-based column index into A1 column letters (0 -> "A", 25 -> "Z", 26 -> "AA").
pub fn column_index_to_a1(mut index: usize) -> String {
    let mut letters = Vec::new();
    loop {
        let rem = index % 26;
        letters.push((b'A' + rem as u8) as char);
        if index < 26 {
            break;
        }
        index = (index / 26) - 1;
    }
    letters.into_iter().rev().collect()
}

fn value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn is_formula_value(v: &Value) -> bool {
    match v {
        Value::String(s) => s.trim_start().starts_with('='),
        _ => false,
    }
}

/// Extracts the URL from a Google Sheets `=HYPERLINK("https://...", "Label")` formula if present.
fn extract_hyperlink_formula_url(v: &Value) -> Option<String> {
    let Value::String(s) = v else {
        return None;
    };
    let trimmed = s.trim();
    let upper = trimmed.to_ascii_uppercase();
    if !upper.starts_with("=HYPERLINK(") {
        return None;
    }
    let start_quote = trimmed.find('"')?;
    let rest = &trimmed[start_quote + 1..];
    let end_quote = rest.find('"')?;
    let url = rest[..end_quote].trim();
    if url.starts_with("http://") || url.starts_with("https://") {
        Some(url.to_string())
    } else {
        None
    }
}

/// Merges Google Sheets `FORMATTED_VALUE` and `UNFORMATTED_VALUE` grids into typed `CellData`.
pub fn merge_formatted_and_raw_rows(
    formatted_rows: &[Vec<Value>],
    raw_rows: &[Vec<Value>],
) -> Vec<Vec<CellData>> {
    merge_formatted_raw_formula_and_links(formatted_rows, raw_rows, &[], &[])
}

/// Merges `FORMATTED_VALUE`, `UNFORMATTED_VALUE`, and `FORMULA` grids so formula cells are marked locked.
pub fn merge_formatted_raw_and_formula_rows(
    formatted_rows: &[Vec<Value>],
    raw_rows: &[Vec<Value>],
    formula_rows: &[Vec<Value>],
) -> Vec<Vec<CellData>> {
    merge_formatted_raw_formula_and_links(formatted_rows, raw_rows, formula_rows, &[])
}

pub fn merge_formatted_raw_formula_and_links(
    formatted_rows: &[Vec<Value>],
    raw_rows: &[Vec<Value>],
    formula_rows: &[Vec<Value>],
    hyperlink_rows: &[Vec<Option<String>>],
) -> Vec<Vec<CellData>> {
    let total_rows = formatted_rows
        .len()
        .max(raw_rows.len())
        .max(formula_rows.len());
    let mut output = Vec::with_capacity(total_rows);

    for r in 0..total_rows {
        let fmt_row = formatted_rows.get(r);
        let raw_row = raw_rows.get(r);
        let form_row = formula_rows.get(r);
        let link_row = hyperlink_rows.get(r);
        let col_count = fmt_row
            .map_or(0, Vec::len)
            .max(raw_row.map_or(0, Vec::len))
            .max(form_row.map_or(0, Vec::len));

        let mut row_cells = Vec::with_capacity(col_count);
        for c in 0..col_count {
            let fmt_val = fmt_row.and_then(|row| row.get(c));
            let raw_val = raw_row.and_then(|row| row.get(c));
            let form_val = form_row.and_then(|row| row.get(c));
            let is_formula = form_val.is_some_and(is_formula_value);
            let hyperlink = link_row
                .and_then(|row| row.get(c))
                .and_then(|opt| opt.clone())
                .or_else(|| form_val.and_then(extract_hyperlink_formula_url));
            row_cells.push(parse_cell(fmt_val, raw_val, is_formula, hyperlink));
        }
        output.push(row_cells);
    }

    output
}

fn parse_cell(
    fmt_val: Option<&Value>,
    raw_val: Option<&Value>,
    is_formula: bool,
    hyperlink: Option<String>,
) -> CellData {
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
        is_formula,
        hyperlink,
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
