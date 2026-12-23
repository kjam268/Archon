use crate::google_sheets::RawWorksheetGrid;
use crate::market_prices::StockValuationResponse;
use crate::models::{
    AnalysisResponse, BreakdownBucket, CashSummaryCard, CellData, CellValue, ChartPoint,
    ChartSeries, ColumnMeta, ColumnType, DashboardResponse, DashboardStockItem,
    ExpectedWorksheetState, KeyValueItem, KpiCard, ParsedWorksheet, ParticipantPaymentStatus,
    PortfolioHistoryPoint, PortfolioSlice, TrendAssetItem, WhatsNextItem, WorkbookSnapshot,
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

    // Extra worksheets: exclude hidden legacy tabs (Mensuel, Rendement) from cluttering the sidebar
    let hidden_legacy: HashSet<&str> = ["mensuel", "rendement"].into_iter().collect();
    let matched_set: HashSet<&str> = matched_titles.keys().map(String::as_str).collect();
    let extra_worksheets: Vec<String> = snapshot
        .worksheets
        .iter()
        .filter(|w| {
            !matched_set.contains(w.meta.title.as_str())
                && !hidden_legacy.contains(normalize_name(&w.meta.title).as_str())
        })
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

/// Builds the main Dashboard view strictly from actual workbook values:
/// 1. Portfolio (full-width from Bilan `Portefeuille` + Stock total)
/// 2. Current Money in the bank, À verser, À venir (from Bilan & Mensuel)
/// 3. What's next (pending payments, next month forecast, Bilan Contrôles alerts)
/// 4. Stock list (from the Stock worksheet)
pub fn build_dashboard(
    snapshot: &WorkbookSnapshot,
    mapping: &HashMap<String, String>,
    is_stale: bool,
) -> DashboardResponse {
    let mut kpis = Vec::new();
    let mut bilan_items = Vec::new();
    let mut charts = Vec::new();
    let mut portfolio = Vec::new();
    let mut active_period: Option<String> = None;
    let mut whats_next: Vec<WhatsNextItem> = Vec::new();
    let mut participant_statuses: Vec<ParticipantPaymentStatus> = Vec::new();

    let mut bank_balance = CashSummaryCard {
        label: "Current Money in the bank".to_string(),
        formatted_value: "—".to_string(),
        numeric_value: None,
        subtitle: "Solde de gestion actuel (Bilan)".to_string(),
        tone: "neutral".to_string(),
        details: Vec::new(),
    };

    let mut a_verser = CashSummaryCard {
        label: "À verser".to_string(),
        formatted_value: "—".to_string(),
        numeric_value: None,
        subtitle: "Pending contributions for active month".to_string(),
        tone: "warning".to_string(),
        details: Vec::new(),
    };

    let mut a_venir = CashSummaryCard {
        label: "À venir".to_string(),
        formatted_value: "—".to_string(),
        numeric_value: None,
        subtitle: "Next upcoming planned month (Mensuel)".to_string(),
        tone: "accent".to_string(),
        details: Vec::new(),
    };

    let bilan_ws = resolve_worksheet(snapshot, mapping, "bilan");
    let mensuel_ws = resolve_worksheet(snapshot, mapping, "mensuel");
    let stock_ws = resolve_worksheet(snapshot, mapping, "stock");
    let rendement_ws = resolve_worksheet(snapshot, mapping, "rendement");

    // Extract Stock total & Stock items first (Section 4 + Portfolio supplement)
    let (stock_total_formatted, stock_items) = stock_ws
        .map(extract_dashboard_stock)
        .unwrap_or((None, Vec::new()));

    if let Some(bilan) = bilan_ws {
        bilan_items = bilan.key_values.clone();
        kpis.extend(extract_kpis_from_worksheet(bilan));

        // Reconstruct all rows including header row for structured Bilan scanning
        let all_bilan_rows = reconstruct_bilan_rows(bilan);

        // 1. Active Period + À verser total (Row: "Mois affiché | January 2027 | ... | À verser")
        for row in &all_bilan_rows {
            let c0 = cell_text(row, 0);
            let n0 = normalize_name(&c0);
            if n0 == "mois affiche" {
                let period = cell_text(row, 1);
                if !period.is_empty() {
                    active_period = Some(period.clone());
                    a_verser.subtitle = format!("Due for {period} (Bilan)");
                }
                if let Some(cell) = row.get(5).filter(|c| !c.is_empty()) {
                    a_verser.formatted_value = cell.formatted.clone();
                    a_verser.numeric_value = cell.as_f64();
                    a_verser.tone = if cell.as_f64().unwrap_or(0.0) > 0.0 {
                        "warning".to_string()
                    } else {
                        "positive".to_string()
                    };
                }
            } else if n0.contains("solde de gestion") {
                // Current Money in the bank (C5 or first numeric cell in that row)
                if let Some(cell) = row
                    .iter()
                    .skip(1)
                    .find(|c| c.as_f64().is_some() || !c.is_empty())
                {
                    let num = cell.as_f64();
                    bank_balance.formatted_value = cell.formatted.clone();
                    bank_balance.numeric_value = num;
                    bank_balance.tone = match num {
                        Some(v) if v > 0.0 => "positive".to_string(),
                        Some(v) if v < 0.0 => "negative".to_string(),
                        _ => "neutral".to_string(),
                    };
                    if let Some(note_cell) = row.get(4).filter(|c| !c.is_empty()) {
                        bank_balance.subtitle = note_cell.formatted.clone();
                    }
                }
            }
        }

        // 2. Participant table in Bilan ("Participant | Cotisation | Report | Avances | Déjà versé | À verser | Crédit")
        if let Some(part_hdr_idx) = all_bilan_rows
            .iter()
            .position(|r| normalize_name(&cell_text(r, 0)) == "participant")
        {
            for row in all_bilan_rows.iter().skip(part_hdr_idx + 1) {
                let name = cell_text(row, 0);
                let norm = normalize_name(&name);
                if name.is_empty() || norm == "total" || norm.starts_with("quentin •") {
                    if norm == "total" && a_verser.numeric_value.is_none() {
                        if let Some(cell) = row.get(5).filter(|c| !c.is_empty()) {
                            a_verser.formatted_value = cell.formatted.clone();
                            a_verser.numeric_value = cell.as_f64();
                        }
                    }
                    break;
                }
                if let Some(due_cell) = row.get(5) {
                    let due = due_cell.as_f64().unwrap_or(0.0);
                    let paid_cell = row.get(4);
                    let paid = paid_cell.and_then(|c| c.as_f64()).unwrap_or(0.0);
                    let credit_cell = row.get(6);
                    let credit = credit_cell.and_then(|c| c.as_f64()).unwrap_or(0.0);
                    let is_paid = due <= 0.005;

                    participant_statuses.push(ParticipantPaymentStatus {
                        name: name.clone(),
                        due_eur: due,
                        due_formatted: due_cell.formatted.clone(),
                        paid_eur: paid,
                        paid_formatted: paid_cell
                            .map(|c| c.formatted.clone())
                            .unwrap_or_else(|| format_currency_eur(paid)),
                        credit_eur: credit,
                        credit_formatted: credit_cell
                            .map(|c| c.formatted.clone())
                            .unwrap_or_else(|| format_currency_eur(credit)),
                        is_paid,
                    });

                    if due > 0.005 {
                        a_verser
                            .details
                            .push(format!("{name}: {}", due_cell.formatted));
                        whats_next.push(WhatsNextItem {
                            category: "payment".to_string(),
                            badge: "À verser".to_string(),
                            title: format!("{name} — Payment due"),
                            detail: format!(
                                "Contribution due for {}",
                                active_period.as_deref().unwrap_or("current month")
                            ),
                            amount: Some(due_cell.formatted.clone()),
                            route: "#sheet/bilan".to_string(),
                            tone: "warning".to_string(),
                        });
                    }
                }
            }
        }

        // 3. Portfolio section in Bilan ("Portefeuille | Achats | Frais hors vente | Ventes nettes | Coût net | Stock coté | Marge partielle")
        if let Some(port_hdr_idx) = all_bilan_rows
            .iter()
            .position(|r| normalize_name(&cell_text(r, 0)) == "portefeuille")
        {
            let hdr_row = &all_bilan_rows[port_hdr_idx];
            if let Some(val_row) = all_bilan_rows.get(port_hdr_idx + 1) {
                for col_idx in 1..hdr_row.len() {
                    let label = cell_text(hdr_row, col_idx);
                    if label.is_empty() {
                        continue;
                    }
                    if let Some(cell) = val_row.get(col_idx).filter(|c| !c.is_empty()) {
                        portfolio.push(KpiCard {
                            id: format!("portfolio-{col_idx}"),
                            label: label.clone(),
                            formatted_value: cell.formatted.clone(),
                            numeric_value: cell.as_f64(),
                            source_sheet: bilan.meta.title.clone(),
                            tone: infer_kpi_tone(&label, cell.as_f64()),
                        });
                    }
                }
            }
        }

        // Add Apports en nature if present in Bilan
        if let Some(apport_row) = all_bilan_rows
            .iter()
            .find(|r| normalize_name(&cell_text(r, 0)) == "apports en nature")
        {
            if let Some(cell) = apport_row.get(1).filter(|c| !c.is_empty()) {
                portfolio.push(KpiCard {
                    id: "portfolio-apports".to_string(),
                    label: "Apports en nature".to_string(),
                    formatted_value: cell.formatted.clone(),
                    numeric_value: cell.as_f64(),
                    source_sheet: bilan.meta.title.clone(),
                    tone: "neutral".to_string(),
                });
            }
        }

        // Add Montant en stock from Stock sheet into Portfolio strip if available
        if let Some(ref stock_total) = stock_total_formatted {
            portfolio.push(KpiCard {
                id: "portfolio-stock-total".to_string(),
                label: "Montant en stock".to_string(),
                formatted_value: stock_total.clone(),
                numeric_value: None,
                source_sheet: "Stock".to_string(),
                tone: "accent".to_string(),
            });
        }

        // Fallback for simpler/legacy Bilan sheets (keeps legacy tests working!)
        if portfolio.is_empty() {
            portfolio = kpis.clone();
        }

        // 4. Contrôles section in Bilan -> What's Next action items
        if let Some(ctrl_idx) = all_bilan_rows
            .iter()
            .position(|r| normalize_name(&cell_text(r, 0)) == "controles")
        {
            for row in all_bilan_rows.iter().skip(ctrl_idx + 1).take(6) {
                let label = cell_text(row, 0);
                if label.is_empty() || normalize_name(&label).starts_with("comment tenir") {
                    break;
                }
                let count = row.get(1).and_then(|c| c.as_f64()).unwrap_or(0.0);
                let where_to_check = cell_text(row, 2);
                if count > 0.0 {
                    let route = if normalize_name(&where_to_check).starts_with("ventes") {
                        "#sheet/ventes"
                    } else {
                        "#sheet/achats"
                    };
                    whats_next.push(WhatsNextItem {
                        category: "control".to_string(),
                        badge: "Contrôle".to_string(),
                        title: format!("{label} ({count:.0} lots)"),
                        detail: where_to_check,
                        amount: Some(format!("{count:.0} lots")),
                        route: route.to_string(),
                        tone: "info".to_string(),
                    });
                }
            }
        }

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

    // 5. Compute "À venir" from Mensuel (next upcoming planned month with Situation == "Prévu")
    if let Some(mensuel) = mensuel_ws {
        populate_a_venir_from_mensuel(
            mensuel,
            active_period.as_deref(),
            &mut a_venir,
            &mut whats_next,
        );
        charts.extend(build_charts_from_table(mensuel, 2));
    }

    if let Some(rendement) = rendement_ws {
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

    let (portfolio_by_game, portfolio_by_type) =
        stock_ws.map(extract_portfolio_slices).unwrap_or_default();

    DashboardResponse {
        spreadsheet_id: snapshot.spreadsheet_id.clone(),
        spreadsheet_title: snapshot.spreadsheet_title.clone(),
        synced_at: snapshot.synced_at,
        is_stale,
        active_period,
        portfolio,
        portfolio_by_game,
        portfolio_by_type,
        portfolio_curve: Vec::new(),
        bank_balance,
        a_verser,
        participant_statuses,
        a_venir,
        whats_next,
        stock_total_formatted,
        stock_items,
        kpis,
        bilan_items,
        charts,
        missing_worksheets,
        available_worksheets,
    }
}

/// Parses `DD/MM/YYYY` or `YYYY-MM-DD` into canonical ISO `YYYY-MM-DD`.
fn parse_to_iso_date(raw: &str) -> Option<String> {
    let t = raw.trim();
    let b = t.as_bytes();
    if b.len() >= 10
        && b[0..4].iter().all(u8::is_ascii_digit)
        && (b[4] == b'-' || b[4] == b'/')
        && b[5..7].iter().all(u8::is_ascii_digit)
        && (b[7] == b'-' || b[7] == b'/')
        && b[8..10].iter().all(u8::is_ascii_digit)
    {
        return Some(format!("{}-{}-{}", &t[0..4], &t[5..7], &t[8..10]));
    }
    if b.len() >= 10
        && b[0..2].iter().all(u8::is_ascii_digit)
        && (b[2] == b'/' || b[2] == b'-')
        && b[3..5].iter().all(u8::is_ascii_digit)
        && (b[5] == b'/' || b[5] == b'-')
        && b[6..10].iter().all(u8::is_ascii_digit)
    {
        return Some(format!("{}-{}-{}", &t[6..10], &t[3..5], &t[0..2]));
    }
    None
}

/// Builds a chronological stock evolution curve from dated `Achats` & `Ventes` entries
/// merged with daily SQLite `portfolio_history` snapshots.
pub fn build_portfolio_curve(
    snapshot: &WorkbookSnapshot,
    mapping: &HashMap<String, String>,
    db_snapshots: &[(String, f64, Option<f64>)],
    current_stock_cost_eur: f64,
    current_market_eur: Option<f64>,
) -> Vec<PortfolioHistoryPoint> {
    use std::collections::BTreeMap;

    // 1. Collect chronological cost deltas from dated Achats (+) and dated Ventes (-)
    let mut deltas_by_date: BTreeMap<String, f64> = BTreeMap::new();

    if let Some(achats) = resolve_worksheet(snapshot, mapping, "achats") {
        let date_col = achats
            .columns
            .iter()
            .find(|c| normalize_name(&c.name).contains("date"))
            .map(|c| c.index);
        let cost_col = achats
            .columns
            .iter()
            .find(|c| normalize_name(&c.name).contains("cout du lot"))
            .map(|c| c.index);

        if let (Some(dc), Some(cc)) = (date_col, cost_col) {
            for row in &achats.rows {
                if let (Some(iso), Some(cost)) = (
                    row.get(dc).and_then(|c| parse_to_iso_date(&c.formatted)),
                    row.get(cc).and_then(|c| c.as_f64()),
                ) {
                    if cost > 0.0 {
                        *deltas_by_date.entry(iso).or_insert(0.0) += cost;
                    }
                }
            }
        }
    }

    if let Some(ventes) = resolve_worksheet(snapshot, mapping, "ventes") {
        let date_col = ventes
            .columns
            .iter()
            .find(|c| normalize_name(&c.name).contains("date"))
            .map(|c| c.index);
        let sold_cost_col = ventes
            .columns
            .iter()
            .find(|c| {
                let n = normalize_name(&c.name);
                n.contains("cout vendu") || n.contains("vente nette")
            })
            .map(|c| c.index);

        if let (Some(dc), Some(sc)) = (date_col, sold_cost_col) {
            for row in &ventes.rows {
                if let (Some(iso), Some(cost)) = (
                    row.get(dc).and_then(|c| parse_to_iso_date(&c.formatted)),
                    row.get(sc).and_then(|c| c.as_f64()),
                ) {
                    if cost > 0.0 {
                        *deltas_by_date.entry(iso).or_insert(0.0) -= cost;
                    }
                }
            }
        }
    }

    // Reconstruct running cost anchored to current_stock_cost_eur
    let total_dated_delta: f64 = deltas_by_date.values().sum();
    let baseline = (current_stock_cost_eur - total_dated_delta).max(0.0);

    let mut points_map: BTreeMap<String, (f64, Option<f64>)> = BTreeMap::new();
    if !deltas_by_date.is_empty() && baseline > 0.01 {
        points_map.insert("0000-00-00".to_string(), (baseline, None));
    }

    let mut running = baseline;
    for (date, delta) in deltas_by_date {
        running = (running + delta).max(0.0);
        points_map.insert(date, (running, None));
    }

    // 2. Overlay daily SQLite snapshots (which include exact daily cost + live market value)
    for (date, cost, mkt) in db_snapshots {
        points_map.insert(date.clone(), (*cost, *mkt));
    }

    // 3. Always include today's latest snapshot
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    if current_stock_cost_eur > 0.0 || current_market_eur.is_some() {
        points_map.insert(today, (current_stock_cost_eur, current_market_eur));
    }

    points_map
        .into_iter()
        .map(|(date, (cost, mkt))| {
            let label = if date == "0000-00-00" {
                "Initial Stock".to_string()
            } else {
                format_date_display(&date)
            };
            PortfolioHistoryPoint {
                date,
                label,
                cost_eur: cost,
                cost_formatted: format_currency_eur(cost),
                market_eur: mkt,
                market_formatted: mkt.map(format_currency_eur),
            }
        })
        .collect()
}

fn extract_portfolio_slices(ws: &ParsedWorksheet) -> (Vec<PortfolioSlice>, Vec<PortfolioSlice>) {
    let find_col = |keys: &[&str]| -> Option<usize> {
        ws.columns.iter().find_map(|c| {
            let n = normalize_name(&c.name);
            if keys.iter().any(|k| n == *k || n.contains(k)) {
                Some(c.index)
            } else {
                None
            }
        })
    };
    let name_col = find_col(&["nom", "inventaire", "produit"]).unwrap_or(0);
    let game_col = find_col(&["jeu", "game"]);
    let type_col = find_col(&["type de stock", "type"]);
    let cost_col = find_col(&["cout en stock", "prix reel", "cout"]);

    let mut by_game: HashMap<String, (f64, usize)> = HashMap::new();
    let mut by_type: HashMap<String, (f64, usize)> = HashMap::new();
    let mut total = 0.0f64;

    for row in &ws.rows {
        let name = cell_text(row, name_col);
        let norm = normalize_name(&name);
        if name.is_empty() || norm == "total" || norm.starts_with("montant en stock") {
            continue;
        }
        let cost = cost_col
            .and_then(|c| row.get(c))
            .and_then(|cell| cell.as_f64())
            .unwrap_or(0.0);
        if cost <= 0.0 {
            continue;
        }
        total += cost;
        let game = game_col
            .map(|c| cell_text(row, c))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Other".to_string());
        let stype = type_col
            .map(|c| cell_text(row, c))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Other".to_string());

        let g = by_game.entry(game).or_insert((0.0, 0));
        g.0 += cost;
        g.1 += 1;

        let t = by_type.entry(stype).or_insert((0.0, 0));
        t.0 += cost;
        t.1 += 1;
    }

    let to_slices = |map: HashMap<String, (f64, usize)>| -> Vec<PortfolioSlice> {
        let denom = if total > 0.01 { total } else { 1.0 };
        let mut out: Vec<PortfolioSlice> = map
            .into_iter()
            .map(|(label, (val, count))| PortfolioSlice {
                label,
                value_eur: val,
                formatted_value: format_currency_eur(val),
                share_pct: (val / denom) * 100.0,
                item_count: count,
            })
            .collect();
        out.sort_by(|a, b| {
            b.value_eur
                .partial_cmp(&a.value_eur)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        out
    };

    (to_slices(by_game), to_slices(by_type))
}

fn cell_text(row: &[CellData], idx: usize) -> String {
    row.get(idx)
        .map(|c| c.formatted.trim().to_string())
        .unwrap_or_default()
}

/// Reconstructs Bilan's header row + body rows so multi-section layouts (Période, Participant,
/// Portefeuille, Contrôles) are scanned completely even when row 3 was chosen as the table header.
fn reconstruct_bilan_rows(ws: &ParsedWorksheet) -> Vec<Vec<CellData>> {
    let mut rows = Vec::with_capacity(ws.rows.len() + 1);
    let header_cells: Vec<CellData> = ws
        .columns
        .iter()
        .map(|c| CellData {
            raw: CellValue::Text(c.name.clone()),
            formatted: c.name.clone(),
            is_formula: false,
            hyperlink: None,
        })
        .collect();
    if !header_cells.is_empty() {
        rows.push(header_cells);
    }
    rows.extend(ws.rows.iter().cloned());
    rows
}

fn populate_a_venir_from_mensuel(
    mensuel: &ParsedWorksheet,
    active_period: Option<&str>,
    a_venir: &mut CashSummaryCard,
    whats_next: &mut Vec<WhatsNextItem>,
) {
    let find_col = |keys: &[&str]| -> Option<usize> {
        mensuel.columns.iter().find_map(|c| {
            let n = normalize_name(&c.name);
            if keys.iter().any(|k| n == *k || n.contains(k)) {
                Some(c.index)
            } else {
                None
            }
        })
    };

    let month_col = find_col(&["mois"]).unwrap_or(0);
    let participant_col = find_col(&["participant"]).unwrap_or(1);
    let cotisation_col = find_col(&["cotisation"]).unwrap_or(2);
    let due_col = find_col(&["a verser"]).unwrap_or(7);
    let situation_col = find_col(&["situation"]).unwrap_or(9);

    // Normalize active_period ("January 2027" -> "jan 2027") to find the NEXT month after active_period
    let active_short = active_period.map(short_month_key);

    // Collect rows grouped by month in sheet order for Situation == "Prévu"
    let mut next_month_label: Option<String> = None;
    let mut next_month_cotisation = 0.0f64;
    let mut next_month_due = 0.0f64;
    let mut next_month_details: Vec<String> = Vec::new();

    for row in &mensuel.rows {
        let situation = normalize_name(&cell_text(row, situation_col));
        if situation != "prevu" {
            continue;
        }
        let month = cell_text(row, month_col);
        if month.is_empty() {
            continue;
        }

        // Skip rows belonging to the currently active month (already counted in "À verser")
        if let Some(ref act) = active_short {
            if short_month_key(&month) == *act {
                continue;
            }
        }

        if next_month_label.is_none() {
            next_month_label = Some(month.clone());
        }
        if next_month_label.as_deref() != Some(month.as_str()) {
            break;
        }

        let participant = cell_text(row, participant_col);
        let cot = row
            .get(cotisation_col)
            .and_then(|c| c.as_f64())
            .unwrap_or(0.0);
        let due = row.get(due_col).and_then(|c| c.as_f64()).unwrap_or(0.0);
        next_month_cotisation += cot;
        next_month_due += due;
        if !participant.is_empty() {
            next_month_details.push(format!(
                "{participant}: {}",
                format_currency_eur(due.max(cot))
            ));
        }
    }

    if let Some(next_month) = next_month_label {
        let display_val = if next_month_cotisation > 0.0 {
            next_month_cotisation
        } else {
            next_month_due
        };
        a_venir.formatted_value = format_currency_eur(display_val);
        a_venir.numeric_value = Some(display_val);
        a_venir.subtitle = format!("Next planned month: {next_month} (Mensuel)");
        a_venir.details = next_month_details;

        whats_next.push(WhatsNextItem {
            category: "upcoming".to_string(),
            badge: "À venir".to_string(),
            title: format!("Next monthly contributions — {next_month}"),
            detail: format!(
                "Planned monthly cotisations ({}) · Cumulative due: {}",
                format_currency_eur(next_month_cotisation),
                format_currency_eur(next_month_due)
            ),
            amount: Some(format_currency_eur(display_val)),
            route: "#sheet/mensuel".to_string(),
            tone: "positive".to_string(),
        });
    }
}

fn short_month_key(s: &str) -> String {
    let norm = normalize_name(s);
    let mut parts = norm.split_whitespace();
    let m = parts.next().unwrap_or("");
    let y = parts.next().unwrap_or("");
    let prefix: String = m.chars().take(3).collect();
    format!("{prefix} {y}")
}

fn extract_dashboard_stock(ws: &ParsedWorksheet) -> (Option<String>, Vec<DashboardStockItem>) {
    let find_col = |keys: &[&str]| -> Option<usize> {
        ws.columns.iter().find_map(|c| {
            let n = normalize_name(&c.name);
            if keys.iter().any(|k| n == *k || n.contains(k)) {
                Some(c.index)
            } else {
                None
            }
        })
    };

    let name_col = find_col(&["nom", "inventaire", "produit"]).unwrap_or(0);
    let lang_col = find_col(&["langue", "language"]);
    let qty_col = find_col(&["quantite", "qte", "qty"]);
    let link_col = find_col(&["lien", "cardmarket", "url"]);
    let unit_col = find_col(&["prix d achat", "prix achat", "prix unitaire"]);
    let edition_col = find_col(&["edition", "set"]);
    let type_col = find_col(&["type de stock", "type"]);
    let game_col = find_col(&["jeu", "game"]);
    let lot_col = find_col(&["lot"]);
    let cost_col = find_col(&["cout en stock", "cout", "prix total"]);
    let notes_col = find_col(&["remarques", "notes"]);

    let mut total_cost_sum = 0.0f64;
    let mut items = Vec::with_capacity(ws.rows.len());

    for row in &ws.rows {
        let name = cell_text(row, name_col);
        if name.is_empty() {
            continue;
        }
        let norm_name = normalize_name(&name);
        if norm_name == "total" || norm_name.starts_with("montant en stock") {
            continue;
        }

        let cardmarket_url = link_col.and_then(|idx| {
            row.get(idx).and_then(|c| {
                c.hyperlink.clone().or_else(|| {
                    let t = c.formatted.trim();
                    if t.starts_with("http://") || t.starts_with("https://") {
                        Some(t.to_string())
                    } else {
                        None
                    }
                })
            })
        });

        if let Some(c_idx) = cost_col {
            if let Some(val) = row.get(c_idx).and_then(|c| c.as_f64()) {
                total_cost_sum += val;
            }
        }

        items.push(DashboardStockItem {
            item_key: norm_name,
            name,
            language: lang_col.map(|i| cell_text(row, i)).unwrap_or_default(),
            quantity: qty_col
                .map(|i| cell_text(row, i))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "1".to_string()),
            cardmarket_url,
            unit_price: unit_col.map(|i| cell_text(row, i)).unwrap_or_default(),
            edition: edition_col.map(|i| cell_text(row, i)).unwrap_or_default(),
            stock_type: type_col.map(|i| cell_text(row, i)).unwrap_or_default(),
            game: game_col.map(|i| cell_text(row, i)).unwrap_or_default(),
            lot: lot_col.map(|i| cell_text(row, i)).unwrap_or_default(),
            total_cost: cost_col.map(|i| cell_text(row, i)).unwrap_or_default(),
            notes: notes_col.map(|i| cell_text(row, i)).unwrap_or_default(),
            image_url: None,
            unit_market_eur: None,
            unit_market_formatted: "—".to_string(),
            total_market_eur: None,
            total_market_formatted: "—".to_string(),
            tcgcsv_unit_formatted: None,
            is_manual_price: false,
            price_trend: "neutral".to_string(),
        });
    }

    // Prefer "Montant en stock" key-value from Stock row 2 if available, else sum
    let total_fmt = ws
        .key_values
        .iter()
        .find(|kv| normalize_name(&kv.label).contains("montant en stock"))
        .map(|kv| kv.value.formatted.clone())
        .or_else(|| {
            if total_cost_sum > 0.0 {
                Some(format_currency_eur(total_cost_sum))
            } else {
                None
            }
        });

    (total_fmt, items)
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

/// Enriches Dashboard Stock items with matched card thumbnails, live `-20%` EUR market prices,
/// and any local manual market price overrides.
pub fn enrich_dashboard_stock_with_market(
    dash: &mut DashboardResponse,
    valuation: Option<&StockValuationResponse>,
    manual_overrides: &HashMap<String, f64>,
) {
    let mut val_by_key: HashMap<&str, &crate::market_prices::StockValuationRow> = HashMap::new();
    if let Some(val) = valuation {
        for r in &val.rows {
            val_by_key.entry(r.item_key.as_str()).or_insert(r);
        }
    }

    for item in &mut dash.stock_items {
        let matched = val_by_key.get(item.item_key.as_str()).copied();
        let qty: f64 = item
            .quantity
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| *v > 0.0)
            .unwrap_or(1.0);

        if let Some(m) = matched {
            item.image_url = m.matched_product.as_ref().and_then(|p| p.image_url.clone());
            if m.unit_tcgcsv_eur.is_some() {
                item.tcgcsv_unit_formatted = Some(m.unit_tcgcsv_formatted.clone());
            }
        }

        let (unit_mkt, is_manual) = if let Some(&manual_val) = manual_overrides.get(&item.item_key)
        {
            (Some(manual_val), true)
        } else {
            (matched.and_then(|m| m.unit_market_eur), false)
        };

        if let Some(unit) = unit_mkt {
            let total = unit * qty;
            item.unit_market_eur = Some(unit);
            item.unit_market_formatted = format_currency_eur(unit);
            item.total_market_eur = Some(total);
            item.total_market_formatted = format_currency_eur(total);
            item.is_manual_price = is_manual;

            // Compare total market against buying cost for green/red color coding
            let cost_opt = matched.and_then(|m| m.cost_eur);
            if let Some(cost) = cost_opt {
                let diff = total - cost;
                item.price_trend = if diff > 0.005 {
                    "higher".to_string()
                } else if diff < -0.005 {
                    "lower".to_string()
                } else {
                    "neutral".to_string()
                };
            }
        }
    }
}

/// Builds the full Portfolio & Market Trend Analysis payload from `Stock` + live `-20%` Market Valuation.
pub fn build_analysis(
    snapshot: &WorkbookSnapshot,
    mapping: &HashMap<String, String>,
    valuation: Option<&StockValuationResponse>,
    is_stale: bool,
) -> AnalysisResponse {
    let stock_ws = resolve_worksheet(snapshot, mapping, "stock");
    let (_, stock_items) = stock_ws
        .map(extract_dashboard_stock)
        .unwrap_or((None, Vec::new()));

    // Index live valuation rows by normalized item name
    let mut val_by_key: HashMap<String, &crate::market_prices::StockValuationRow> = HashMap::new();
    if let Some(val) = valuation {
        for r in &val.rows {
            val_by_key.entry(r.item_key.clone()).or_insert(r);
        }
    }

    // Parse exact numeric cost & channel from Stock worksheet
    let mut assets: Vec<(TrendAssetItem, String)> = Vec::new();
    let mut total_stock_cost_eur = 0.0f64;

    if let Some(ws) = stock_ws {
        let find_col = |keys: &[&str]| -> Option<usize> {
            ws.columns.iter().find_map(|c| {
                let n = normalize_name(&c.name);
                if keys.iter().any(|k| n == *k || n.contains(k)) {
                    Some(c.index)
                } else {
                    None
                }
            })
        };
        let name_col = find_col(&["nom", "inventaire", "produit"]).unwrap_or(0);
        let lang_col = find_col(&["langue", "language"]);
        let qty_col = find_col(&["quantite", "qte", "qty"]);
        let link_col = find_col(&["lien", "cardmarket", "url"]);
        let type_col = find_col(&["type de stock", "type"]);
        let channel_col = find_col(&["lieu d achat", "plateforme"]);
        let game_col = find_col(&["jeu", "game"]);
        let cost_col = find_col(&["cout en stock", "prix reel", "cout"]);

        for row in &ws.rows {
            let name = cell_text(row, name_col);
            let norm = normalize_name(&name);
            if name.is_empty() || norm == "total" || norm.starts_with("montant en stock") {
                continue;
            }
            let qty = qty_col
                .and_then(|c| row.get(c))
                .and_then(|cell| cell.as_f64())
                .filter(|v| *v > 0.0)
                .unwrap_or(1.0);
            let cost_eur = cost_col
                .and_then(|c| row.get(c))
                .and_then(|cell| cell.as_f64())
                .unwrap_or(0.0);
            total_stock_cost_eur += cost_eur;

            let game = game_col
                .map(|c| cell_text(row, c))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Other".to_string());
            let stock_type = type_col
                .map(|c| cell_text(row, c))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Other".to_string());
            let language = lang_col
                .map(|c| cell_text(row, c))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "—".to_string());
            let channel = channel_col
                .map(|c| cell_text(row, c))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Other".to_string());
            let cardmarket_url = link_col.and_then(|idx| {
                row.get(idx).and_then(|c| {
                    c.hyperlink.clone().or_else(|| {
                        let t = c.formatted.trim();
                        if t.starts_with("http://") || t.starts_with("https://") {
                            Some(t.to_string())
                        } else {
                            None
                        }
                    })
                })
            });

            let matched = val_by_key.get(&norm).copied();
            let market_eur = matched.and_then(|m| m.total_market_eur);
            let tcgcsv_eur = matched.and_then(|m| m.total_tcgcsv_eur);
            let pnl_eur = market_eur.map(|m| m - cost_eur);
            let roi_pct = match (pnl_eur, cost_eur) {
                (Some(pnl), c) if c > 0.01 => Some((pnl / c) * 100.0),
                _ => None,
            };
            let image_url = matched
                .and_then(|m| m.matched_product.as_ref())
                .and_then(|p| p.image_url.clone());

            assets.push((
                TrendAssetItem {
                    name,
                    game,
                    stock_type,
                    language,
                    quantity: qty,
                    cost_eur,
                    cost_formatted: format_currency_eur(cost_eur),
                    share_pct: 0.0,
                    market_eur,
                    market_formatted: market_eur
                        .map(format_currency_eur)
                        .unwrap_or_else(|| "—".to_string()),
                    tcgcsv_eur,
                    tcgcsv_formatted: tcgcsv_eur
                        .map(format_currency_eur)
                        .unwrap_or_else(|| "—".to_string()),
                    pnl_eur,
                    pnl_formatted: pnl_eur
                        .map(format_currency_eur)
                        .unwrap_or_else(|| "—".to_string()),
                    roi_pct,
                    image_url,
                    cardmarket_url,
                },
                channel,
            ));
        }
    }

    // Populate portfolio share percentages
    let denom = if total_stock_cost_eur > 0.01 {
        total_stock_cost_eur
    } else {
        1.0
    };
    for (asset, _) in &mut assets {
        asset.share_pct = (asset.cost_eur / denom) * 100.0;
    }

    let by_game = aggregate_buckets(&assets, total_stock_cost_eur, |(a, _)| a.game.as_str());
    let by_type = aggregate_buckets(&assets, total_stock_cost_eur, |(a, _)| {
        a.stock_type.as_str()
    });
    let by_language =
        aggregate_buckets(&assets, total_stock_cost_eur, |(a, _)| a.language.as_str());
    let by_channel = aggregate_buckets(&assets, total_stock_cost_eur, |(_, ch)| ch.as_str());

    let mut charts = Vec::new();
    if by_game.len() >= 2 {
        charts.push(ChartSeries {
            id: "analyse-cost-by-game".to_string(),
            title: "Portfolio Allocation by Game (Cost Basis)".to_string(),
            subtitle: "Total EUR invested per TCG in Stock".to_string(),
            source_sheet: "Stock".to_string(),
            chart_type: "bar".to_string(),
            unit: Some("€".to_string()),
            points: by_game
                .iter()
                .map(|b| ChartPoint {
                    label: b.label.clone(),
                    value: b.cost_eur,
                    formatted: format!("{} ({:.1}%)", b.cost_formatted, b.share_pct),
                })
                .collect(),
        });
    }

    let game_pnl_points: Vec<ChartPoint> = by_game
        .iter()
        .filter_map(|b| {
            let pnl = b.pnl_eur?;
            Some(ChartPoint {
                label: b.label.clone(),
                value: pnl,
                formatted: b.pnl_formatted.clone(),
            })
        })
        .collect();
    if game_pnl_points.len() >= 2 {
        charts.push(ChartSeries {
            id: "analyse-pnl-by-game".to_string(),
            title: "Unrealized Market P&L by Game (-20% Cardmarket Adj.)".to_string(),
            subtitle: "Live market value minus cost basis for matched items".to_string(),
            source_sheet: "Stock + Market".to_string(),
            chart_type: "bar".to_string(),
            unit: Some("€".to_string()),
            points: game_pnl_points,
        });
    }

    if by_type.len() >= 2 {
        charts.push(ChartSeries {
            id: "analyse-by-type".to_string(),
            title: "Sealed vs. Singles Allocation".to_string(),
            subtitle: "Capital split by stock type".to_string(),
            source_sheet: "Stock".to_string(),
            chart_type: "bar".to_string(),
            unit: Some("€".to_string()),
            points: by_type
                .iter()
                .map(|b| ChartPoint {
                    label: b.label.clone(),
                    value: b.cost_eur,
                    formatted: format!("{} ({:.1}%)", b.cost_formatted, b.share_pct),
                })
                .collect(),
        });
    }

    if by_channel.len() >= 2 {
        charts.push(ChartSeries {
            id: "analyse-by-channel".to_string(),
            title: "Sourcing Channels (Lieu d'achat)".to_string(),
            subtitle: "Where current stock was acquired".to_string(),
            source_sheet: "Stock".to_string(),
            chart_type: "bar".to_string(),
            unit: Some("€".to_string()),
            points: by_channel
                .iter()
                .take(8)
                .map(|b| ChartPoint {
                    label: b.label.clone(),
                    value: b.cost_eur,
                    formatted: format!("{} ({:.1}%)", b.cost_formatted, b.share_pct),
                })
                .collect(),
        });
    }

    // Top gainers, losers, and largest positions (concentration risk)
    let mut gainers: Vec<TrendAssetItem> = assets
        .iter()
        .map(|(a, _)| a.clone())
        .filter(|a| a.pnl_eur.is_some_and(|p| p > 0.01))
        .collect();
    gainers.sort_by(|a, b| {
        b.pnl_eur
            .unwrap_or(0.0)
            .partial_cmp(&a.pnl_eur.unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    gainers.truncate(8);

    let mut losers: Vec<TrendAssetItem> = assets
        .iter()
        .map(|(a, _)| a.clone())
        .filter(|a| a.pnl_eur.is_some_and(|p| p < -0.01))
        .collect();
    losers.sort_by(|a, b| {
        a.pnl_eur
            .unwrap_or(0.0)
            .partial_cmp(&b.pnl_eur.unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    losers.truncate(8);

    let mut concentrations: Vec<TrendAssetItem> = assets.iter().map(|(a, _)| a.clone()).collect();
    concentrations.sort_by(|a, b| {
        b.cost_eur
            .partial_cmp(&a.cost_eur)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    concentrations.truncate(8);

    let matched_items = assets
        .iter()
        .filter(|(a, _)| a.market_eur.is_some())
        .count();
    let total_market_eur: f64 = assets.iter().filter_map(|(a, _)| a.market_eur).sum();
    let matched_cost_eur: f64 = assets
        .iter()
        .filter(|(a, _)| a.market_eur.is_some())
        .map(|(a, _)| a.cost_eur)
        .sum();
    let unrealized_pnl_eur = total_market_eur - matched_cost_eur;
    let unrealized_roi_pct = if matched_cost_eur > 0.01 {
        Some((unrealized_pnl_eur / matched_cost_eur) * 100.0)
    } else {
        None
    };

    AnalysisResponse {
        synced_at: snapshot.synced_at,
        is_stale,
        total_stock_cost_eur,
        total_stock_cost_formatted: format_currency_eur(total_stock_cost_eur),
        total_market_eur,
        total_market_formatted: format_currency_eur(total_market_eur),
        matched_cost_eur,
        matched_cost_formatted: format_currency_eur(matched_cost_eur),
        unrealized_pnl_eur,
        unrealized_pnl_formatted: format_currency_eur(unrealized_pnl_eur),
        unrealized_roi_pct,
        matched_items,
        total_items: stock_items.len().max(assets.len()),
        by_game,
        by_type,
        by_language,
        by_channel,
        charts,
        top_gainers: gainers,
        top_losers: losers,
        top_concentrations: concentrations,
    }
}

fn aggregate_buckets<F>(
    assets: &[(TrendAssetItem, String)],
    total_cost: f64,
    key_fn: F,
) -> Vec<BreakdownBucket>
where
    F: Fn(&(TrendAssetItem, String)) -> &str,
{
    #[derive(Default)]
    struct Acc {
        count: usize,
        qty: f64,
        cost: f64,
        matched_cost: f64,
        market: f64,
        has_market: bool,
    }

    let mut map: HashMap<String, Acc> = HashMap::new();
    for item in assets {
        let key = key_fn(item).to_string();
        let acc = map.entry(key).or_default();
        acc.count += 1;
        acc.qty += item.0.quantity;
        acc.cost += item.0.cost_eur;
        if let Some(m) = item.0.market_eur {
            acc.has_market = true;
            acc.market += m;
            acc.matched_cost += item.0.cost_eur;
        }
    }

    let denom = if total_cost > 0.01 { total_cost } else { 1.0 };
    let mut out: Vec<BreakdownBucket> = map
        .into_iter()
        .map(|(label, acc)| {
            let market_eur = acc.has_market.then_some(acc.market);
            let pnl_eur = acc.has_market.then_some(acc.market - acc.matched_cost);
            let roi_pct = match (pnl_eur, acc.matched_cost) {
                (Some(pnl), mc) if mc > 0.01 => Some((pnl / mc) * 100.0),
                _ => None,
            };
            BreakdownBucket {
                label,
                item_count: acc.count,
                total_quantity: acc.qty,
                cost_eur: acc.cost,
                cost_formatted: format_currency_eur(acc.cost),
                share_pct: (acc.cost / denom) * 100.0,
                market_eur,
                market_formatted: market_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                pnl_eur,
                pnl_formatted: pnl_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                roi_pct,
            }
        })
        .collect();

    out.sort_by(|a, b| {
        b.cost_eur
            .partial_cmp(&a.cost_eur)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}
