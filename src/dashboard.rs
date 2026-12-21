use crate::google_sheets::RawWorksheetGrid;
use crate::models::{
    CellData, CellValue, ChartPoint, ChartSeries, ColumnMeta, ColumnType, DashboardResponse,
    ExpectedWorksheetState, KeyValueItem, KpiCard, ParsedWorksheet, WorkbookSnapshot,
    WorksheetDataResponse, WorksheetPreview, WorksheetsOverviewResponse, EDITABLE_WORKSHEET_KEYS,
    EXPECTED_WORKSHEETS,
};
use std::collections::{HashMap, HashSet};

/// Normalizes a worksheet or column name for accent- and case-insensitive matching.
pub fn normalize_name(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_was_space = true;
    for ch in input.trim().chars() {
        let mapped = match ch.to_lowercase().next().unwrap_or(ch) {
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'à' | 'â' | 'ä' => 'a',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            '_' | '-' => ' ',
            other => other,
        };
        if mapped.is_whitespace() {
            if !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
        } else {
            out.push(mapped);
            last_was_space = false;
        }
    }
    out.trim().to_string()
}

/// Parses a raw worksheet grid into structured columns, typed rows, and key-value pairs.
/// Identifies headers dynamically rather than assuming hard-coded column positions.
pub fn parse_worksheet(grid: RawWorksheetGrid) -> ParsedWorksheet {
    let non_empty_indices: Vec<usize> = grid
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.iter().any(|c| !c.is_empty()))
        .map(|(i, _)| i)
        .collect();

    let total_non_empty_rows = non_empty_indices.len();
    let key_values = extract_key_values(&grid.rows);
    let header_row_index = detect_header_row(&grid.rows);

    let (columns, rows, sheet_row_numbers) = if let Some(hdr_idx) = header_row_index {
        let header_row = &grid.rows[hdr_idx];
        let max_cols = grid
            .rows
            .iter()
            .skip(hdr_idx)
            .map(Vec::len)
            .max()
            .unwrap_or(header_row.len());

        let mut raw_data_rows: Vec<Vec<CellData>> = Vec::new();
        let mut row_numbers: Vec<usize> = Vec::new();
        for (offset, r) in grid.rows.iter().skip(hdr_idx + 1).enumerate() {
            if r.iter().any(|c| !c.is_empty()) {
                raw_data_rows.push(pad_row(r, max_cols));
                // 1-based Google Sheets row index
                row_numbers.push(hdr_idx + 1 + offset + 1);
            }
        }

        // Trim completely empty trailing columns
        let active_cols = compute_active_columns(header_row, &raw_data_rows, max_cols);
        for row in &mut raw_data_rows {
            row.truncate(active_cols);
        }

        let mut used_names: HashMap<String, usize> = HashMap::new();
        let columns: Vec<ColumnMeta> = (0..active_cols)
            .map(|col_idx| {
                let raw_name = header_row
                    .get(col_idx)
                    .map(|c| c.formatted.trim())
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Column {}", col_idx + 1));

                let count = used_names.entry(raw_name.clone()).or_insert(0);
                *count += 1;
                let name = if *count > 1 {
                    format!("{raw_name} ({count})")
                } else {
                    raw_name
                };

                let col_type = infer_column_type(&raw_data_rows, col_idx);
                ColumnMeta {
                    index: col_idx,
                    name,
                    col_type,
                }
            })
            .collect();

        (columns, raw_data_rows, row_numbers)
    } else {
        // Fallback: preserve all non-empty rows with generic column headers
        let max_cols = grid.rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut data_rows: Vec<Vec<CellData>> = Vec::new();
        let mut row_numbers: Vec<usize> = Vec::new();
        for (idx, r) in grid.rows.iter().enumerate() {
            if r.iter().any(|c| !c.is_empty()) {
                data_rows.push(pad_row(r, max_cols));
                row_numbers.push(idx + 1);
            }
        }

        let columns: Vec<ColumnMeta> = (0..max_cols)
            .map(|idx| ColumnMeta {
                index: idx,
                name: format!("Column {}", idx + 1),
                col_type: infer_column_type(&data_rows, idx),
            })
            .collect();

        (columns, data_rows, row_numbers)
    };

    ParsedWorksheet {
        meta: grid.meta,
        header_row_index,
        columns,
        rows,
        sheet_row_numbers,
        key_values,
        total_non_empty_rows,
    }
}

/// Detects the most likely header row in the first 15 rows of a worksheet.
pub fn detect_header_row(rows: &[Vec<CellData>]) -> Option<usize> {
    let scan_limit = rows.len().min(15);
    let mut best: Option<(usize, i32)> = None;

    for (idx, row) in rows.iter().take(scan_limit).enumerate() {
        let non_empty: Vec<&CellData> = row.iter().filter(|c| !c.is_empty()).collect();
        if non_empty.len() < 2 {
            continue;
        }

        let text_cells = non_empty
            .iter()
            .filter(|c| matches!(c.raw, CellValue::Text(_)))
            .count();
        let numeric_cells = non_empty
            .iter()
            .filter(|c| matches!(c.raw, CellValue::Number(_)))
            .count();

        // A header row should be predominantly text labels
        if text_cells < 2 || numeric_cells > text_cells {
            continue;
        }

        // Prefer rows that have at least one non-empty row after them
        let has_following_data = rows
            .iter()
            .skip(idx + 1)
            .take(5)
            .any(|r| r.iter().filter(|c| !c.is_empty()).count() >= 2);

        let mut score = (text_cells as i32) * 10 - (numeric_cells as i32) * 8;
        if has_following_data {
            score += 25;
        }
        // Slight preference for earlier rows when scores are equal
        score -= idx as i32;

        if best.is_none_or(|(_, best_score)| score > best_score) {
            best = Some((idx, score));
        }
    }

    best.map(|(idx, _)| idx)
}

/// Extracts label/value pairs from summary sheets (such as Bilan or Réglages).
/// Only extracts values actually present in the sheet; never invents metrics.
fn extract_key_values(rows: &[Vec<CellData>]) -> Vec<KeyValueItem> {
    let mut items = Vec::new();
    let mut current_section: Option<String> = None;

    for row in rows {
        let non_empty: Vec<(usize, &CellData)> = row
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.is_empty())
            .collect();

        if non_empty.is_empty() {
            continue;
        }

        // Single text cell in a row often denotes a section heading
        if non_empty.len() == 1 {
            if let CellValue::Text(t) = &non_empty[0].1.raw {
                let trimmed = t.trim();
                if trimmed.len() >= 2 && trimmed.len() <= 80 {
                    current_section = Some(trimmed.to_string());
                }
            }
            continue;
        }

        // Two-cell row: [Text label, Value]
        if non_empty.len() == 2 {
            if let CellValue::Text(label) = &non_empty[0].1.raw {
                let cleaned = label.trim().trim_end_matches(':').trim();
                if !cleaned.is_empty() && cleaned.len() <= 90 {
                    items.push(KeyValueItem {
                        label: cleaned.to_string(),
                        value: non_empty[1].1.clone(),
                        section: current_section.clone(),
                    });
                }
            }
            continue;
        }

        // Side-by-side key/value blocks (e.g. col A=label, col B=value, col D=label, col E=value)
        if non_empty.len() == 4 {
            let pairs = [(non_empty[0], non_empty[1]), (non_empty[2], non_empty[3])];
            let all_label_value = pairs.iter().all(|((_, k), (_, v))| {
                matches!(k.raw, CellValue::Text(_))
                    && matches!(v.raw, CellValue::Number(_) | CellValue::Date(_))
            });
            if all_label_value {
                for ((_, k), (_, v)) in pairs {
                    let cleaned = k.formatted.trim().trim_end_matches(':').trim();
                    if !cleaned.is_empty() {
                        items.push(KeyValueItem {
                            label: cleaned.to_string(),
                            value: v.clone(),
                            section: current_section.clone(),
                        });
                    }
                }
            }
        }
    }

    items
}

fn pad_row(row: &[CellData], target_len: usize) -> Vec<CellData> {
    let mut padded = row.to_vec();
    while padded.len() < target_len {
        padded.push(CellData::empty());
    }
    padded
}

fn compute_active_columns(
    header_row: &[CellData],
    data_rows: &[Vec<CellData>],
    max_cols: usize,
) -> usize {
    let mut last_active = 0;
    for col in 0..max_cols {
        let header_present = header_row.get(col).is_some_and(|c| !c.is_empty());
        let data_present = data_rows
            .iter()
            .any(|r| r.get(col).is_some_and(|c| !c.is_empty()));
        if header_present || data_present {
            last_active = col + 1;
        }
    }
    last_active
}

pub fn infer_column_type(rows: &[Vec<CellData>], col_idx: usize) -> ColumnType {
    let mut total = 0usize;
    let mut currency = 0usize;
    let mut percent = 0usize;
    let mut number = 0usize;
    let mut date = 0usize;
    let mut boolean = 0usize;

    for row in rows.iter().take(200) {
        let Some(cell) = row.get(col_idx) else {
            continue;
        };
        if cell.is_empty() {
            continue;
        }
        total += 1;
        let fmt = cell.formatted.trim();
        match &cell.raw {
            CellValue::Number(_) => {
                if fmt.contains('€')
                    || fmt.contains('$')
                    || fmt.contains('£')
                    || fmt.contains("CHF")
                    || fmt.contains("EUR")
                {
                    currency += 1;
                } else if fmt.contains('%') {
                    percent += 1;
                } else {
                    number += 1;
                }
            }
            CellValue::Date(_) => date += 1,
            CellValue::Bool(_) => boolean += 1,
            CellValue::Text(_) => {
                if fmt.contains('%') {
                    percent += 1;
                }
            }
            CellValue::Empty => {}
        }
    }

    if total == 0 {
        return ColumnType::Text;
    }
    let threshold = (total * 60) / 100;
    if currency >= threshold && currency > 0 {
        ColumnType::Currency
    } else if percent >= threshold && percent > 0 {
        ColumnType::Percentage
    } else if date >= threshold && date > 0 {
        ColumnType::Date
    } else if (number + currency + percent) >= threshold && (number + currency + percent) > 0 {
        ColumnType::Number
    } else if boolean >= threshold && boolean > 0 {
        ColumnType::Boolean
    } else {
        ColumnType::Text
    }
}

/// Resolves a worksheet by logical key (e.g. "bilan", "reglages") or exact/normalized sheet name.
pub fn resolve_worksheet<'a>(
    snapshot: &'a WorkbookSnapshot,
    mapping: &HashMap<String, String>,
    key_or_name: &str,
) -> Option<&'a ParsedWorksheet> {
    let norm_query = normalize_name(key_or_name);

    // 1. Explicit user mapping override
    if let Some(mapped_title) = mapping
        .get(key_or_name)
        .or_else(|| mapping.get(&norm_query))
    {
        if !mapped_title.trim().is_empty() {
            let norm_mapped = normalize_name(mapped_title);
            if let Some(ws) = snapshot.worksheets.iter().find(|w| {
                w.meta.title == *mapped_title || normalize_name(&w.meta.title) == norm_mapped
            }) {
                return Some(ws);
            }
        }
    }

    // 2. Direct exact title match
    if let Some(ws) = snapshot
        .worksheets
        .iter()
        .find(|w| w.meta.title == key_or_name)
    {
        return Some(ws);
    }

    // 3. Expected worksheet logical key -> expected title match
    if let Some((_, expected_name)) = EXPECTED_WORKSHEETS
        .iter()
        .find(|(k, name)| *k == key_or_name || normalize_name(name) == norm_query)
    {
        let norm_expected = normalize_name(expected_name);
        if let Some(ws) = snapshot
            .worksheets
            .iter()
            .find(|w| normalize_name(&w.meta.title) == norm_expected)
        {
            return Some(ws);
        }
    }

    // 4. Normalized title match
    snapshot
        .worksheets
        .iter()
        .find(|w| normalize_name(&w.meta.title) == norm_query)
}

/// Builds the discovery & overview payload for all expected and discovered worksheets.
pub fn build_worksheets_overview(
    snapshot: &WorkbookSnapshot,
    mapping: &HashMap<String, String>,
) -> WorksheetsOverviewResponse {
    let mut matched_titles: HashMap<String, String> = HashMap::new();
    let mut expected = Vec::with_capacity(EXPECTED_WORKSHEETS.len());

    for (key, expected_name) in EXPECTED_WORKSHEETS {
        let is_mapped = mapping.get(*key).is_some_and(|v| !v.trim().is_empty());

        if let Some(ws) = resolve_worksheet(snapshot, mapping, key) {
            matched_titles.insert(ws.meta.title.clone(), (*key).to_string());
            let status =
                if is_mapped && normalize_name(&ws.meta.title) != normalize_name(expected_name) {
                    "mapped"
                } else {
                    "found"
                };
            expected.push(ExpectedWorksheetState {
                key: (*key).to_string(),
                expected_name: (*expected_name).to_string(),
                resolved_name: Some(ws.meta.title.clone()),
                status: status.to_string(),
                row_count: ws.total_non_empty_rows,
                column_count: ws.columns.len(),
            });
        } else {
            expected.push(ExpectedWorksheetState {
                key: (*key).to_string(),
                expected_name: (*expected_name).to_string(),
                resolved_name: None,
                status: "missing".to_string(),
                row_count: 0,
                column_count: 0,
            });
        }
    }

    let discovered: Vec<WorksheetPreview> = snapshot
        .worksheets
        .iter()
        .map(|ws| {
            let headers = ws.columns.iter().map(|c| c.name.clone()).collect();
            let sample_rows = ws
                .rows
                .iter()
                .take(5)
                .map(|r| r.iter().map(|c| c.formatted.clone()).collect())
                .collect();

            WorksheetPreview {
                title: ws.meta.title.clone(),
                index: ws.meta.index,
                row_count: ws.meta.row_count,
                column_count: ws.meta.column_count,
                non_empty_rows: ws.total_non_empty_rows,
                header_row_index: ws.header_row_index,
                headers,
                sample_rows,
                matched_role: matched_titles.get(&ws.meta.title).cloned(),
            }
        })
        .collect();

    let matched_set: HashSet<&str> = matched_titles.keys().map(String::as_str).collect();
    let extra_worksheets: Vec<String> = snapshot
        .worksheets
        .iter()
        .filter(|w| !matched_set.contains(w.meta.title.as_str()))
        .map(|w| w.meta.title.clone())
        .collect();

    WorksheetsOverviewResponse {
        spreadsheet_id: snapshot.spreadsheet_id.clone(),
        spreadsheet_title: snapshot.spreadsheet_title.clone(),
        synced_at: snapshot.synced_at,
        expected,
        discovered,
        extra_worksheets,
        worksheet_mapping: mapping.clone(),
    }
}

/// Builds the main Dashboard view strictly from actual workbook values.
/// Never invents calculations or fake financial metrics.
pub fn build_dashboard(
    snapshot: &WorkbookSnapshot,
    mapping: &HashMap<String, String>,
    is_stale: bool,
) -> DashboardResponse {
    let mut kpis = Vec::new();
    let mut bilan_items = Vec::new();
    let mut charts = Vec::new();

    if let Some(bilan) = resolve_worksheet(snapshot, mapping, "bilan") {
        bilan_items = bilan.key_values.clone();
        kpis.extend(extract_kpis_from_worksheet(bilan));

        if let Some(chart) = build_chart_from_key_values(
            "bilan-overview",
            "Bilan Breakdown",
            "Calculated values directly from the Bilan worksheet",
            &bilan.meta.title,
            &bilan.key_values,
        ) {
            charts.push(chart);
        }
    }

    if let Some(mensuel) = resolve_worksheet(snapshot, mapping, "mensuel") {
        charts.extend(build_charts_from_table(mensuel, 2));
    }

    if let Some(rendement) = resolve_worksheet(snapshot, mapping, "rendement") {
        charts.extend(build_charts_from_table(rendement, 1));
    }

    let missing_worksheets: Vec<String> = EXPECTED_WORKSHEETS
        .iter()
        .filter(|(k, _)| resolve_worksheet(snapshot, mapping, k).is_none())
        .map(|(_, name)| (*name).to_string())
        .collect();

    let available_worksheets: Vec<String> = snapshot
        .worksheets
        .iter()
        .map(|w| w.meta.title.clone())
        .collect();

    DashboardResponse {
        spreadsheet_id: snapshot.spreadsheet_id.clone(),
        spreadsheet_title: snapshot.spreadsheet_title.clone(),
        synced_at: snapshot.synced_at,
        is_stale,
        kpis,
        bilan_items,
        charts,
        missing_worksheets,
        available_worksheets,
    }
}

/// Returns true only for approved data-entry worksheets (`Achats`, `Ventes`, `Frais`, `Historique 2026`).
/// Summary/formula sheets (`Bilan`, `Mensuel`, `Rendement`, `Réglages`) remain strictly read-only.
pub fn is_worksheet_editable(
    requested_key: &str,
    resolved_title: &str,
    mapping: &HashMap<String, String>,
) -> bool {
    let norm_req = normalize_name(requested_key);
    let norm_title = normalize_name(resolved_title);

    for &key in EDITABLE_WORKSHEET_KEYS {
        if norm_req == normalize_name(key) {
            return true;
        }
        if let Some(mapped) = mapping.get(key) {
            if normalize_name(mapped) == norm_title {
                return true;
            }
        }
        if let Some((_, expected_name)) = EXPECTED_WORKSHEETS.iter().find(|(k, _)| *k == key) {
            if normalize_name(expected_name) == norm_title
                || normalize_name(expected_name) == norm_req
            {
                return true;
            }
        }
    }
    false
}

/// Identifies column indices whose cells predominantly contain formulas.
fn detect_formula_columns(ws: &ParsedWorksheet) -> Vec<usize> {
    let mut formula_cols = Vec::new();
    for col in &ws.columns {
        let mut non_empty = 0usize;
        let mut formulas = 0usize;
        for row in &ws.rows {
            if let Some(cell) = row.get(col.index) {
                if !cell.is_empty() {
                    non_empty += 1;
                    if cell.is_formula {
                        formulas += 1;
                    }
                }
            }
        }
        if formulas > 0 && non_empty > 0 && (formulas * 100) / non_empty >= 30 {
            formula_cols.push(col.index);
        }
    }
    formula_cols
}

/// Builds a response for a single worksheet (with Safe Write Mode metadata).
pub fn build_worksheet_response(
    requested_key: &str,
    ws: &ParsedWorksheet,
    snapshot: &WorkbookSnapshot,
    mapping: &HashMap<String, String>,
    is_stale: bool,
) -> WorksheetDataResponse {
    let mut charts = build_charts_from_table(ws, 2);
    if charts.is_empty() && !ws.key_values.is_empty() {
        if let Some(c) = build_chart_from_key_values(
            &format!("{}-kv", normalize_name(&ws.meta.title)),
            &format!("{} Summary", ws.meta.title),
            "Calculated values from worksheet",
            &ws.meta.title,
            &ws.key_values,
        ) {
            charts.push(c);
        }
    }

    let editable = is_worksheet_editable(requested_key, &ws.meta.title, mapping);
    let formula_columns = detect_formula_columns(ws);

    WorksheetDataResponse {
        requested_key: requested_key.to_string(),
        resolved_title: ws.meta.title.clone(),
        synced_at: snapshot.synced_at,
        is_stale,
        editable,
        columns: ws.columns.clone(),
        rows: ws.rows.clone(),
        sheet_row_numbers: ws.sheet_row_numbers.clone(),
        formula_columns,
        key_values: ws.key_values.clone(),
        charts,
        total_rows: ws.rows.len(),
    }
}

fn extract_kpis_from_worksheet(ws: &ParsedWorksheet) -> Vec<KpiCard> {
    let mut kpis = Vec::new();

    // Primary source: key-value summary items from Bilan
    for (idx, item) in ws.key_values.iter().enumerate() {
        if item.value.is_empty() {
            continue;
        }
        let numeric = item.value.as_f64();
        // Prioritize numeric/currency/percentage values as KPI cards
        if numeric.is_none() {
            continue;
        }

        let tone = infer_kpi_tone(&item.label, numeric);
        kpis.push(KpiCard {
            id: format!("bilan-kpi-{idx}"),
            label: item.label.clone(),
            formatted_value: item.value.formatted.clone(),
            numeric_value: numeric,
            source_sheet: ws.meta.title.clone(),
            tone,
        });
        if kpis.len() >= 12 {
            break;
        }
    }

    // Fallback if Bilan is laid out as a horizontal table with 1-2 rows
    if kpis.is_empty() && !ws.rows.is_empty() && ws.columns.len() >= 2 {
        let first_row = &ws.rows[0];
        for (idx, col) in ws.columns.iter().enumerate() {
            if let Some(cell) = first_row.get(idx) {
                if let Some(num) = cell.as_f64() {
                    kpis.push(KpiCard {
                        id: format!("bilan-col-{idx}"),
                        label: col.name.clone(),
                        formatted_value: cell.formatted.clone(),
                        numeric_value: Some(num),
                        source_sheet: ws.meta.title.clone(),
                        tone: infer_kpi_tone(&col.name, Some(num)),
                    });
                }
            }
        }
    }

    kpis
}

fn infer_kpi_tone(label: &str, numeric: Option<f64>) -> String {
    let norm = normalize_name(label);
    let is_profit_like = norm.contains("profit")
        || norm.contains("benefice")
        || norm.contains("resultat")
        || norm.contains("rendement")
        || norm.contains("roi")
        || norm.contains("plus value")
        || norm.contains("marge")
        || norm.contains("gain")
        || norm.contains("solde");

    if is_profit_like {
        if let Some(val) = numeric {
            if val > 0.0 {
                return "positive".to_string();
            } else if val < 0.0 {
                return "negative".to_string();
            }
        }
    }

    if norm.contains("total") || norm.contains("tresorerie") || norm.contains("cash") {
        return "accent".to_string();
    }

    "neutral".to_string()
}

fn build_chart_from_key_values(
    id: &str,
    title: &str,
    subtitle: &str,
    source_sheet: &str,
    items: &[KeyValueItem],
) -> Option<ChartSeries> {
    let points: Vec<ChartPoint> = items
        .iter()
        .filter_map(|item| {
            // Exclude percentage metrics from currency bar comparisons so scales stay meaningful
            if item.value.formatted.contains('%') {
                return None;
            }
            let val = item.value.as_f64()?;
            Some(ChartPoint {
                label: item.label.clone(),
                value: val,
                formatted: item.value.formatted.clone(),
            })
        })
        .take(10)
        .collect();

    if points.len() < 2 {
        return None;
    }

    Some(ChartSeries {
        id: id.to_string(),
        title: title.to_string(),
        subtitle: subtitle.to_string(),
        source_sheet: source_sheet.to_string(),
        chart_type: "bar".to_string(),
        unit: detect_unit_from_points(&points),
        points,
    })
}

/// Builds up to `max_charts` charts from a tabular worksheet if it has a label/date column
/// and numeric/currency/percentage columns with at least 2 data points.
pub fn build_charts_from_table(ws: &ParsedWorksheet, max_charts: usize) -> Vec<ChartSeries> {
    if ws.columns.len() < 2 || ws.rows.len() < 2 {
        return Vec::new();
    }

    // Pick first Date or Text column as X-axis labels
    let label_col = ws
        .columns
        .iter()
        .find(|c| matches!(c.col_type, ColumnType::Date | ColumnType::Text))
        .map(|c| c.index)
        .unwrap_or(0);

    let mut charts = Vec::new();
    for col in &ws.columns {
        if col.index == label_col {
            continue;
        }
        if !matches!(
            col.col_type,
            ColumnType::Currency | ColumnType::Number | ColumnType::Percentage
        ) {
            continue;
        }

        let mut points = Vec::new();
        for row in ws.rows.iter().take(36) {
            let label = row
                .get(label_col)
                .map(|c| c.formatted.trim())
                .unwrap_or_default();
            if label.is_empty() {
                continue;
            }
            // Skip "Total" summary rows in time-series charts
            let norm_label = normalize_name(label);
            if norm_label == "total" || norm_label.starts_with("total ") {
                continue;
            }

            if let Some(cell) = row.get(col.index) {
                if let Some(val) = cell.as_f64() {
                    points.push(ChartPoint {
                        label: label.to_string(),
                        value: val,
                        formatted: cell.formatted.clone(),
                    });
                }
            }
        }

        if points.len() >= 2 {
            let chart_type = if matches!(col.col_type, ColumnType::Percentage)
                || ws
                    .columns
                    .get(label_col)
                    .is_some_and(|c| c.col_type == ColumnType::Date)
            {
                "line"
            } else {
                "bar"
            };

            charts.push(ChartSeries {
                id: format!(
                    "{}-col-{}",
                    normalize_name(&ws.meta.title).replace(' ', "-"),
                    col.index
                ),
                title: format!("{} — {}", ws.meta.title, col.name),
                subtitle: format!("From {} worksheet", ws.meta.title),
                source_sheet: ws.meta.title.clone(),
                chart_type: chart_type.to_string(),
                unit: detect_unit_from_points(&points),
                points,
            });
        }

        if charts.len() >= max_charts {
            break;
        }
    }

    charts
}

fn detect_unit_from_points(points: &[ChartPoint]) -> Option<String> {
    for p in points {
        if p.formatted.contains('€') {
            return Some("€".to_string());
        }
        if p.formatted.contains('$') {
            return Some("$".to_string());
        }
        if p.formatted.contains('%') {
            return Some("%".to_string());
        }
    }
    None
}

/// Formats a numeric amount in French/European Euro format (e.g. `1 250,50 €`).
pub fn format_currency_eur(amount: f64) -> String {
    let negative = amount < 0.0;
    let abs = amount.abs();
    let rounded = (abs * 100.0).round() as u64;
    let whole = rounded / 100;
    let cents = rounded % 100;

    let whole_str = whole.to_string();
    let mut grouped = String::with_capacity(whole_str.len() + whole_str.len() / 3);
    for (i, ch) in whole_str.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            grouped.push('\u{00A0}');
        }
        grouped.push(ch);
    }
    let grouped: String = grouped.chars().rev().collect();

    if negative {
        format!("-{grouped},{cents:02}\u{00A0}€")
    } else {
        format!("{grouped},{cents:02}\u{00A0}€")
    }
}

/// Formats an ISO date (`YYYY-MM-DD`) into European display format (`DD/MM/YYYY`),
/// returning the original string unchanged if it is already formatted.
pub fn format_date_display(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() == 10 {
        let b = trimmed.as_bytes();
        if b[0..4].iter().all(u8::is_ascii_digit)
            && b[4] == b'-'
            && b[5..7].iter().all(u8::is_ascii_digit)
            && b[7] == b'-'
            && b[8..10].iter().all(u8::is_ascii_digit)
        {
            return format!("{}/{}/{}", &trimmed[8..10], &trimmed[5..7], &trimmed[0..4]);
        }
    }
    trimmed.to_string()
}
