use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Expected worksheets in the Archon Google Sheets workbook.
pub const EXPECTED_WORKSHEETS: &[(&str, &str)] = &[
    ("bilan", "Bilan"),
    ("stock", "Stock"),
    ("achats", "Achats"),
    ("ventes", "Ventes"),
    ("frais", "Frais"),
    ("reglages", "Réglages"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpreadsheetConfig {
    pub spreadsheet_url: Option<String>,
    pub spreadsheet_id: Option<String>,
    pub spreadsheet_title: Option<String>,
    pub refresh_interval_secs: u64,
    /// Optional override mapping from logical worksheet key (e.g. "achats")
    /// to the actual worksheet title in Google Sheets.
    pub worksheet_mapping: HashMap<String, String>,
    pub updated_at: DateTime<Utc>,
}

impl Default for SpreadsheetConfig {
    fn default() -> Self {
        Self {
            spreadsheet_url: None,
            spreadsheet_id: None,
            spreadsheet_title: None,
            refresh_interval_secs: 60,
            worksheet_mapping: HashMap::new(),
            updated_at: Utc::now(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct SaveSpreadsheetRequest {
    pub spreadsheet_input: String,
    pub refresh_interval_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct SaveMappingRequest {
    pub worksheet_mapping: HashMap<String, String>,
}

/// Worksheets allowed for Safe Write Mode (input sheets).
/// Calculated/summary sheets (Bilan, Mensuel, Rendement, Réglages) remain strictly read-only.
pub const EDITABLE_WORKSHEET_KEYS: &[&str] = &["stock", "achats", "ventes", "frais"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionStatus {
    pub authenticated: bool,
    pub oauth_configured: bool,
    pub account_email: Option<String>,
    pub spreadsheet_configured: bool,
    pub spreadsheet_id: Option<String>,
    pub spreadsheet_url: Option<String>,
    pub spreadsheet_title: Option<String>,
    pub refresh_interval_secs: u64,
    pub read_only_enforced: bool,
    #[serde(default)]
    pub write_enabled: bool,
    pub sync: SyncStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStatus {
    pub is_syncing: bool,
    pub has_cached_data: bool,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub last_attempt_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub is_stale: bool,
    pub refresh_interval_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum CellValue {
    Empty,
    Number(f64),
    Bool(bool),
    Date(String),
    Text(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellData {
    pub raw: CellValue,
    pub formatted: String,
    #[serde(default)]
    pub is_formula: bool,
    /// Optional hyperlink URL extracted from Google Sheets cell hyperlink or `=HYPERLINK(...)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hyperlink: Option<String>,
}

impl CellData {
    pub fn empty() -> Self {
        Self {
            raw: CellValue::Empty,
            formatted: String::new(),
            is_formula: false,
            hyperlink: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self.raw, CellValue::Empty) && self.formatted.trim().is_empty()
    }

    pub fn as_f64(&self) -> Option<f64> {
        match &self.raw {
            CellValue::Number(n) => Some(*n),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ColumnType {
    Text,
    Number,
    Currency,
    Percentage,
    Date,
    Boolean,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnMeta {
    pub index: usize,
    pub name: String,
    pub col_type: ColumnType,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorksheetMeta {
    pub sheet_id: i64,
    pub title: String,
    pub index: usize,
    pub row_count: usize,
    pub column_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedWorksheet {
    pub meta: WorksheetMeta,
    pub header_row_index: Option<usize>,
    pub columns: Vec<ColumnMeta>,
    pub rows: Vec<Vec<CellData>>,
    /// Exact 1-based Google Sheets row number for each row in `rows`.
    #[serde(default)]
    pub sheet_row_numbers: Vec<usize>,
    /// Key-value summary pairs extracted from sheets formatted as label/value tables (like Bilan or Réglages).
    pub key_values: Vec<KeyValueItem>,
    pub total_non_empty_rows: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyValueItem {
    pub label: String,
    pub value: CellData,
    pub section: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkbookSnapshot {
    pub spreadsheet_id: String,
    pub spreadsheet_title: String,
    pub synced_at: DateTime<Utc>,
    pub worksheets: Vec<ParsedWorksheet>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpectedWorksheetState {
    pub key: String,
    pub expected_name: String,
    pub resolved_name: Option<String>,
    pub status: String, // "found", "mapped", "missing"
    pub row_count: usize,
    pub column_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorksheetPreview {
    pub title: String,
    pub index: usize,
    pub row_count: usize,
    pub column_count: usize,
    pub non_empty_rows: usize,
    pub header_row_index: Option<usize>,
    pub headers: Vec<String>,
    pub sample_rows: Vec<Vec<String>>,
    pub matched_role: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorksheetsOverviewResponse {
    pub spreadsheet_id: String,
    pub spreadsheet_title: String,
    pub synced_at: DateTime<Utc>,
    pub expected: Vec<ExpectedWorksheetState>,
    pub discovered: Vec<WorksheetPreview>,
    pub extra_worksheets: Vec<String>,
    pub worksheet_mapping: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KpiCard {
    pub id: String,
    pub label: String,
    pub formatted_value: String,
    pub numeric_value: Option<f64>,
    pub source_sheet: String,
    pub tone: String, // "neutral", "positive", "negative", "accent"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartPoint {
    pub label: String,
    pub value: f64,
    pub formatted: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartSeries {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub source_sheet: String,
    pub chart_type: String, // "bar", "line"
    pub unit: Option<String>,
    pub points: Vec<ChartPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipantPaymentStatus {
    pub name: String,
    pub due_eur: f64,
    pub due_formatted: String,
    pub paid_eur: f64,
    pub paid_formatted: String,
    pub credit_eur: f64,
    pub credit_formatted: String,
    /// true when À verser <= 0 (green dot), false when still due (red dot).
    pub is_paid: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CashSummaryCard {
    pub label: String,
    pub formatted_value: String,
    pub numeric_value: Option<f64>,
    pub subtitle: String,
    pub tone: String, // "neutral", "positive", "negative", "accent", "warning"
    pub details: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortfolioSlice {
    pub label: String,
    pub value_eur: f64,
    pub formatted_value: String,
    pub share_pct: f64,
    pub item_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortfolioHistoryPoint {
    pub date: String,
    pub label: String,
    pub cost_eur: f64,
    pub cost_formatted: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_eur: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_formatted: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NextTarget {
    pub id: i64,
    pub title: String,
    pub game: String,
    pub target_type: String,
    pub target_price_eur: Option<f64>,
    pub target_price_formatted: String,
    pub priority: String,
    pub link_url: Option<String>,
    pub notes: String,
    pub status: String,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
pub struct UpsertTargetRequest {
    pub title: String,
    pub game: Option<String>,
    pub target_type: Option<String>,
    pub target_price_eur: Option<f64>,
    pub priority: Option<String>,
    pub link_url: Option<String>,
    pub notes: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RecordVersementRequest {
    pub participant: String,
    pub amount_eur: f64,
    pub month: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhatsNextItem {
    pub category: String, // "payment", "upcoming", "control"
    pub badge: String,
    pub title: String,
    pub detail: String,
    pub amount: Option<String>,
    pub route: String,
    pub tone: String, // "warning", "info", "positive", "negative"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DashboardStockItem {
    pub item_key: String,
    pub name: String,
    pub language: String,
    pub quantity: String,
    pub cardmarket_url: Option<String>,
    pub unit_price: String,
    pub edition: String,
    pub stock_type: String,
    pub game: String,
    pub lot: String,
    pub total_cost: String,
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
    #[serde(default)]
    pub unit_market_eur: Option<f64>,
    #[serde(default)]
    pub unit_market_formatted: String,
    #[serde(default)]
    pub total_market_eur: Option<f64>,
    #[serde(default)]
    pub total_market_formatted: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tcgcsv_unit_formatted: Option<String>,
    #[serde(default)]
    pub is_manual_price: bool,
    #[serde(default)]
    pub price_trend: String,
}

#[derive(Debug, Deserialize)]
pub struct SaveMarketOverrideRequest {
    pub item_key: String,
    /// Pass `null` to clear manual override and fall back to automatic TCGCSV (-20%) price.
    pub unit_price_eur: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DashboardResponse {
    pub spreadsheet_id: String,
    pub spreadsheet_title: String,
    pub synced_at: DateTime<Utc>,
    pub is_stale: bool,
    pub active_period: Option<String>,
    /// Section 1: Full-width Portfolio metrics, interactive composition slices & evolution curve.
    pub portfolio: Vec<KpiCard>,
    pub portfolio_by_game: Vec<PortfolioSlice>,
    pub portfolio_by_type: Vec<PortfolioSlice>,
    #[serde(default)]
    pub portfolio_curve: Vec<PortfolioHistoryPoint>,
    /// Section 2: Current Money in the bank, À verser (with per-participant red/green status), À venir.
    pub bank_balance: CashSummaryCard,
    pub a_verser: CashSummaryCard,
    pub participant_statuses: Vec<ParticipantPaymentStatus>,
    pub a_venir: CashSummaryCard,
    /// Section 3: What's Next actionable list (pending payments, upcoming month, workbook checks).
    pub whats_next: Vec<WhatsNextItem>,
    /// Section 4: Stock list directly from the Stock worksheet.
    pub stock_total_formatted: Option<String>,
    pub stock_items: Vec<DashboardStockItem>,
    pub kpis: Vec<KpiCard>,
    pub bilan_items: Vec<KeyValueItem>,
    pub charts: Vec<ChartSeries>,
    pub missing_worksheets: Vec<String>,
    pub available_worksheets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorksheetDataResponse {
    pub requested_key: String,
    pub resolved_title: String,
    pub synced_at: DateTime<Utc>,
    pub is_stale: bool,
    pub editable: bool,
    pub columns: Vec<ColumnMeta>,
    pub rows: Vec<Vec<CellData>>,
    pub sheet_row_numbers: Vec<usize>,
    pub formula_columns: Vec<usize>,
    pub key_values: Vec<KeyValueItem>,
    pub charts: Vec<ChartSeries>,
    pub total_rows: usize,
}

#[derive(Debug, Deserialize)]
pub struct AppendRowRequest {
    /// Values aligned with `columns` order (formula columns are left blank automatically).
    pub values: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateRowRequest {
    /// Map of 0-based column index -> new value string.
    pub updates: HashMap<usize, String>,
    /// Previous formatted values for optimistic conflict detection.
    pub expected_values: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BreakdownBucket {
    pub label: String,
    pub item_count: usize,
    pub total_quantity: f64,
    pub cost_eur: f64,
    pub cost_formatted: String,
    pub share_pct: f64,
    pub market_eur: Option<f64>,
    pub market_formatted: String,
    pub pnl_eur: Option<f64>,
    pub pnl_formatted: String,
    pub roi_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendAssetItem {
    pub name: String,
    pub game: String,
    pub stock_type: String,
    pub language: String,
    pub quantity: f64,
    pub cost_eur: f64,
    pub cost_formatted: String,
    pub share_pct: f64,
    pub market_eur: Option<f64>,
    pub market_formatted: String,
    pub tcgcsv_eur: Option<f64>,
    pub tcgcsv_formatted: String,
    pub pnl_eur: Option<f64>,
    pub pnl_formatted: String,
    pub roi_pct: Option<f64>,
    pub image_url: Option<String>,
    pub cardmarket_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisResponse {
    pub synced_at: DateTime<Utc>,
    pub is_stale: bool,
    pub total_stock_cost_eur: f64,
    pub total_stock_cost_formatted: String,
    pub total_market_eur: f64,
    pub total_market_formatted: String,
    pub matched_cost_eur: f64,
    pub matched_cost_formatted: String,
    pub unrealized_pnl_eur: f64,
    pub unrealized_pnl_formatted: String,
    pub unrealized_roi_pct: Option<f64>,
    pub matched_items: usize,
    pub total_items: usize,
    pub by_game: Vec<BreakdownBucket>,
    pub by_type: Vec<BreakdownBucket>,
    pub by_language: Vec<BreakdownBucket>,
    pub by_channel: Vec<BreakdownBucket>,
    pub charts: Vec<ChartSeries>,
    pub top_gainers: Vec<TrendAssetItem>,
    pub top_losers: Vec<TrendAssetItem>,
    pub top_concentrations: Vec<TrendAssetItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestConnectionResponse {
    pub ok: bool,
    pub spreadsheet_id: String,
    pub spreadsheet_title: String,
    pub worksheet_count: usize,
    pub worksheet_names: Vec<String>,
}
