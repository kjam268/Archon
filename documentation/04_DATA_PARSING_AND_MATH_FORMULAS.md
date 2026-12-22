# 04 — Data Parsing, Algorithms & Math Formulas

Archon never invents financial figures—all accounting totals come directly from Google Sheets' calculated values. This document specifies every parsing heuristic, matching algorithm, and mathematical formula implemented in Rust and JavaScript.

---

## 1. Spreadsheet URL Parsing & A1 Notation

### Spreadsheet ID Extraction (`src/spreadsheet_config.rs`)
1. Accepts either a full URL (`docs.google.com` or `sheets.google.com`) or a raw ID.
2. URL path segments must include `spreadsheets` and `d`, extracting the segment immediately after `d` (supporting both `/spreadsheets/d/<ID>/edit` and multi-account `/spreadsheets/u/1/d/<ID>/view`).
3. Valid ID rules: length between **15 and 128** characters, strictly matching `[A-Za-z0-9-_]`.

### 0-Based Column Index → A1 Column Letter (`column_index_to_a1` in `src/google_sheets.rs`)
Converts a 0-based column index $c$ into Google Sheets bijective base-26 letters (`0 → A`, `25 → Z`, `26 → AA`):
- Repeat: emit $\text{char}(\text{'A'} + (c \bmod 26))$; stop if $c < 26$; otherwise $c \leftarrow \lfloor c / 26 \rfloor - 1$. Reverse collected characters.

---

## 2. Dynamic Header Detection & Column Typing (`src/dashboard.rs`)

### Accent-Insensitive Normalization (`normalize_name`)
Lowercases text, collapses whitespace, maps `_`/`-` to space, and folds French diacritics (`éèêë → e`, `àâä → a`, `îï → i`, `ôö → o`, `ùûü → u`, `ç → c`) so `Réglages` matches `reglages` and `Quantité` matches `quantite`.

### Header Row Scoring Formula (`detect_header_row`)
Scans the first $\min(\text{rows}, 15)$ rows. For each candidate row at index $i$ with at least 2 non-empty text cells and $\text{numeric\_cells} \le \text{text\_cells}$:

$$\text{score}(i) = 10 \cdot N_{\text{text}} - 8 \cdot N_{\text{numeric}} + 25 \cdot \mathbb{I}(\text{has\_following\_data}) - i$$

- $\mathbb{I}(\text{has\_following\_data}) = 1$ if any of the next 5 rows contains $\ge 2$ non-empty cells.
- The row with the highest $\text{score}(i)$ is selected as the header row.
- Duplicate header names are disambiguated as `"Name (2)"`, `"Name (3)"`, etc.
- Each kept data row records its exact **1-based Google Sheets row index**:
  $$\text{sheet\_row\_number} = \text{header\_row\_index} + 1 + \text{offset} + 1$$

### Column Type Inference (`infer_column_type`)
Samples up to the first **200** data rows per column and counts non-empty cells $T$. A column is classified using a **60% majority threshold**:
$$\theta = \left\lfloor \frac{60 \cdot T}{100} \right\rfloor$$

Checked in priority order:
1. **Currency:** Numeric cells whose formatted text contains `€`, `$`, `£`, `CHF`, or `EUR` $\ge \theta$ (and $> 0$).
2. **Percentage:** Formatted text contains `%` $\ge \theta$ (and $> 0$).
3. **Date:** `CellValue::Date` (`YYYY-MM-DD`, `YYYY/MM/DD`, `DD/MM/YYYY`, `DD-MM-YYYY`) $\ge \theta$ (and $> 0$).
4. **Number:** Numeric + Currency + Percentage count $\ge \theta$ (and $> 0$).
5. **Boolean:** `CellValue::Bool` $\ge \theta$ (and $> 0$).
6. **Text:** Fallback default.

### Formula Column Detection (`detect_formula_columns`)
A column is flagged as an auto-calculated formula column (omitted from the Add Row modal) when at least one cell starts with `=` and:
$$\frac{100 \cdot N_{\text{formula}}}{N_{\text{non\_empty}}} \ge 30$$

---

## 3. Synchronization, Staleness & Retry Math

### Exponential Backoff (`src/google_sheets.rs`)
For transient HTTP `429`, `5xx`, or network failures, Archon retries up to `MAX_RETRY_ATTEMPTS = 3` with quadratic backoff:
$$\text{backoff\_ms}(a) = 400 \cdot a^2 \quad (a \in \{1, 2\})$$
- Attempt 1 fails → waits **400 ms**
- Attempt 2 fails → waits **1600 ms**
- Attempt 3 fails → returns structured `AppError` (never overwrites valid cached data).

### Cache Staleness Rule (`SyncService::sync_status`)
Given configured `refresh_interval_secs` $R$ (clamped to $[15, 3600]$, default $60$):
$$\text{stale\_threshold} = \max(2 R,\; 120)\text{ seconds}$$
$$\text{is\_stale} = \text{has\_cached\_data} \land \Bigl(\text{last\_error} \neq \text{None} \;\lor\; (\text{now} - \text{last\_synced\_at}) > \text{stale\_threshold}\Bigr)$$

---

## 4. Market Pricing, Currency Conversion & P&L Formulas (`src/market_prices.rs`)

### Step 1 — Raw TCGCSV USD to EUR Conversion
Using the live European Central Bank rate $r_{\text{FX}}$ from Frankfurter (`https://api.frankfurter.app/latest?from=USD&to=EUR`, fallback $0.92$):
$$P_{\text{tcgcsv, EUR}} = \frac{\operatorname{round}\bigl(P_{\text{USD}} \cdot r_{\text{FX}} \cdot 100\bigr)}{100}$$
- Product USD price selection priority: `marketPrice` → `midPrice` → `lowPrice`.
- When multiple sub-types exist for a product ID, `Normal` with a non-null `marketPrice` is preferred.

### Step 2 — Automatic Cardmarket EU Adjustment (-20%)
Because US TCGplayer prices average higher than European Cardmarket prices, Archon applies `CARDMARKET_ADJUSTMENT_FACTOR = 0.80` (`CARDMARKET_DISCOUNT_PCT = 20.0`):
$$P_{\text{adj, EUR}} = \frac{\operatorname{round}\bigl(P_{\text{tcgcsv, EUR}} \cdot 0.80 \cdot 100\bigr)}{100}$$
Both $P_{\text{adj, EUR}}$ (displayed) and $P_{\text{tcgcsv, EUR}}$ (shown on hover) are returned to the frontend.

### Step 3 — Per-Item & Portfolio Valuation (`Historique 2026` & `Rendement`)
For each row with quantity $q > 0$ (default $q = 1$) and cost basis $C_{\text{EUR}}$:
$$V_{\text{total, EUR}} = P_{\text{adj, EUR}} \cdot q$$
$$V_{\text{tcgcsv total, EUR}} = P_{\text{tcgcsv, EUR}} \cdot q$$
$$\text{PnL}_{\text{row}} = V_{\text{total, EUR}} - C_{\text{EUR}}$$

**Color-coding classification (`price_trend`):**
$$\text{price\_trend} = \begin{cases} \text{"higher"} \text{ (Green)} & \text{if } \text{PnL}_{\text{row}} > 0.005 \\ \text{"lower"} \text{ (Red)} & \text{if } \text{PnL}_{\text{row}} < -0.005 \\ \text{"neutral"} & \text{otherwise} \end{cases}$$

**Portfolio totals (across all matched in-stock items $S$):**
$$V_{\text{portfolio}} = \sum_{i \in S} V_{\text{total, EUR}}^{(i)}, \qquad C_{\text{matched}} = \sum_{i \in S} C_{\text{EUR}}^{(i)}, \qquad \text{PnL}_{\text{portfolio}} = V_{\text{portfolio}} - C_{\text{matched}}$$

---

## 5. Fuzzy Matching & Cardmarket URL Matching Algorithms

### Tokenization (`token_set`)
Normalizes text, splits on non-alphanumeric characters, removes stop words (`the`, `and`, `of`, `en`, `fr`, `tcg`, `card`, `game`) and tokens shorter than 2 characters.

### `Historique 2026` Auto-Matching (`auto_match_item`)
Given query token set $Q$ ($|Q| \ge 2$) and catalog product token set $P$ (name + set name):
1. Filters by detected game hint if present (`one piece`/`op0`/`op1` → `68`, `lorcana` → `71`, `dbz`/`fusion world`/`fb0` → `80`, `riftbound` → `89`).
2. Requires token overlap $k = |Q \cap P| \ge 2$.
3. Computes harmonic mean **F1 score**:
   $$\text{recall} = \frac{k}{|Q|}, \qquad \text{precision} = \frac{k}{|P|}, \qquad F_1 = \frac{2 \cdot \text{recall} \cdot \text{precision}}{\text{recall} + \text{precision}}$$
4. Accepts the highest-scoring product with $F_1 \ge 0.62$; confidence is $\min\bigl(99,\; \operatorname{round}(100 \cdot F_1)\bigr)\%$.

### `Rendement` Column 1 URL Matching (`parse_card_link` + `match_from_parsed_link`)
1. **Manual local link** in `stock_price_links` → confidence `100%` (`match_type: "linked"`).
2. **TCGplayer URL** (`/product/{productId}/...`) → exact `product_id` lookup → confidence `100%` (`match_type: "url_exact"`).
3. **Cardmarket URL** (`/{lang}/{Game}/Products/{Type}/{SetOrSlug}/{CardSlug?}`):
   - Maps `{Game}` segment to TCGCSV category ID (`OnePiece → 68`, `Lorcana → 71`, `DragonBallSuper` + `fusion-world` → `80`, `Riftbound → 89`, `Pokemon → 3`, `StarWarsUnlimited → 79`).
   - Cleans slug (`-`/`_` → spaces, drops version suffixes `v1`–`v4` and `Fusion World`).
   - Computes F1 against catalog product tokens plus a **set-match bonus** when the URL set slug $S_{\text{url}}$ overlaps the catalog `group_name` tokens $G$:
     $$\text{score} = F_1 + 0.12 \cdot \frac{|S_{\text{url}} \cap G|}{|S_{\text{url}}|}$$
   - Accepts the best match with $\text{score} \ge 0.58$ (`match_type: "url_auto"`).

---

## 6. Formatting & Smart Pre-Fill Rules

- **Euro Currency (`format_currency_eur`):** Rounds to 2 decimals using integer cents $\operatorname{round}(|x| \cdot 100)$, groups thousands with non-breaking spaces (`\u00A0`), uses comma decimal separator, and appends `\u00A0€` (e.g., `1250.5 → "1 250,50 €"`, `-42.1 → "-42,10 €"`).
- **Date Display (`format_date_display`):** Converts ISO `YYYY-MM-DD` to European `DD/MM/YYYY`; leaves already-formatted dates untouched.
- **Sequential Lot Pre-Fill (`computeNextSequentialLot` in `static/app.js`):** Scans existing `Lot` cells matching `^([A-Za-z]+)(\d+)$`, finds $\max(\text{number})$ and max digit width $w$, and returns `${prefix}${zeroPad(max + 1, w)}` (e.g., `L509 → L510`).
