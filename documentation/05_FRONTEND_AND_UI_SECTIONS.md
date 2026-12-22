# 05 — Frontend & UI Sections Guide

Archon's frontend lives in four static files (`static/index.html`, `static/styles.css`, `static/app.js`, `static/logo.png`) embedded directly into the Rust binary. This guide documents every view, interactive component, and frontend architecture pattern.

---

## 1. Navigation Shell & SPA Routing

Routing is hash-based (`window.location.hash`) with zero page reloads:

| Hash Route | View Function | Purpose |
| :--- | :--- | :--- |
| `#dashboard` | `renderDashboardView` | Executive overview: `Bilan` KPI cards, missing-sheet warnings, SVG charts, and `Bilan` summary grid. |
| `#market` | `renderMarketView` | Online TCG market catalog sync (6 games), quick EUR price lookup, Export/Import card matches, and `Historique 2026` live stock valuation. |
| `#sheet/bilan` | `renderWorksheetView` | Overall financial balance sheet: key-value cards, charts, and full table (**Read-Only**). |
| `#sheet/mensuel` | `renderWorksheetView` | Monthly financial breakdown with charts and sortable table (**Read-Only**). |
| `#sheet/achats` | `renderWorksheetView` | Purchases table with search, dropdown filters, sorting, **+ Add Row** (auto Lot & Date), and **Edit** (**Safe Write Mode**). |
| `#sheet/ventes` | `renderWorksheetView` | Sales table with search, filters, sorting, **+ Add Row**, and **Edit** (**Safe Write Mode**). |
| `#sheet/frais` | `renderWorksheetView` | Shared expenses table with **+ Add Row** and **Edit** (**Safe Write Mode**). |
| `#sheet/reglages` | `renderWorksheetView` | Workbook configuration key-values and table (**Read-Only**). |
| `#sheet/historique_2026` | `renderWorksheetView` | Current stock & 2026 history with **+ Add Row** and **Edit** (**Safe Write Mode**). |
| `#sheet/rendement` | `renderWorksheetView` | **Live Card Visuals & Market Valuation** enriched from Column 1 Cardmarket/TCGplayer links + full Rendement table with formatted link buttons (**Read-Only**). |
| `#sheet/<extra>` | `renderWorksheetView` | Any additional tab discovered in the workbook automatically appears under **Additional Sheets** in the sidebar. |
| `#explorer` | `renderExplorerView` | Workbook discovery: status pills (`found`, `mapped`, `missing`), custom sheet-to-section mapping dropdowns, grid dimensions, detected headers, and 5-row previews. |
| `#settings` | `renderSettingsView` | Google OAuth Client ID/Secret Keychain form, Google Connect/Disconnect, Spreadsheet URL/ID, Test Connection, Auto-Refresh interval, and Desktop Auto-Updater card. |

### Top Bar & Sidebar Indicators
- **Sidebar Mode Pill (`#mode-pill`):** Dynamically shows `✏️ Safe Write Mode`, `🔒 Read-Only (Reconnect)`, or `🔒 Not Connected`.
- **Worksheet Status Dots (`data-dot`):** Green (`found`), Blue (`mapped`), Amber (`missing`).
- **Connection Badge (`#connection-badge`):** `Connected · Live`, `Cached (Stale)`, `Ready to Sync`, `No Spreadsheet`, or `Google Disconnected`.
- **Auto-Poll Loop:** Every 15 seconds, `app.js` polls lightweight `/api/status`; if `last_synced_at` advanced (from the backend's 60s auto-sync), the active view refreshes automatically.
- **Theme Toggle:** Respects `prefers-color-scheme`, persists user choice in `localStorage` (`kk_theme`), and toggles `[data-theme="dark"]` CSS custom properties.

---

## 2. Core UI Components

### Safe DOM Builder (`el()`)
All DOM creation goes through `el(tag, attrs, ...children)`, which assigns text exclusively via `textContent` / `document.createTextNode`. Untrusted spreadsheet cells are never parsed as HTML.

### Accessible Sortable & Responsive Data Tables (`renderDataTableCard`)
Follows modern web platform best practices:
- **Semantics:** Wrapped in `<div tabindex="0" role="region" aria-labelledby="...">` with `<table>`, `<caption>`, sticky `<thead>`, and `<th scope="col">`.
- **Sorting:** Each sortable header wraps a `<button type="button" commandfor="..." command="--sort" aria-description="Sortable">` (with automatic `click` listener fallback when `HTMLButtonElement.prototype.commandForElement` is unsupported).
  - Updates `aria-sort="ascending" | "descending"` on the active `<th>` only; visual arrows (`▲`/`▼`/`⇅`) are driven purely by CSS.
  - Compares numeric/currency/percentage/date columns via raw `data-value` attributes and text columns via `Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })`.
  - Reorders existing `<tr>` DOM nodes in-place (`tbody.moveBefore(row, null)` with `tbody.appendChild(row)` fallback) and announces the result via a visually hidden `role="status"` live region (`#sr-status`).
- **Filtering:** Full-text live search input plus up to 2 auto-detected categorical `<select>` filters (text columns with 2–25 unique values).
- **Responsive Narrow Layout:** Uses CSS Container Queries (`@container (width < 560px)`) to transform rows into stacked key-value cards via `td::before { content: attr(data-label); }`.

### Platform Link Button Formatter (`formatUrlLinkButton`)
Any cell whose value is an `http(s)://` URL renders as a styled pill button opening safely in a new tab (`target="_blank" rel="noopener noreferrer"`):
- `cardmarket.com` → **`Cardmarket ↗`** (blue)
- `tcgplayer.com` → **`TCGplayer ↗`** (green)
- `ebay.*` → **`eBay ↗`**, `vinted.*` → **`Vinted ↗`**, other hosts → **`<Domain> ↗`**

### Hoverable Card Image Zoom (`initCardImageZoom`)
- A single floating `#card-zoom-preview` element uses the **Popover API** (`popover="manual"` + `showPopover()`) so enlarged card visuals render in the browser **Top Layer**—never clipped by scrollable tables (`overflow: auto`) or `<dialog>` modals.
- Automatically upgrades `_200w.jpg` thumbnails to `_400w.jpg` (falling back to `_200w.jpg` on error) and repositions dynamically to stay inside the viewport.

### Cardmarket -20% Hover Tooltips (`.price-hover`)
Every adjusted EUR market price has a subtle dotted underline and CSS `::after` tooltip (plus native `title` attribute) revealing the raw converted TCGCSV EUR price on hover or keyboard focus.

### Smart Add / Edit Row Modals (`openRowEditorModal`)
- **Formula fields removed:** Columns flagged as formulas (and unnamed blank columns on Add) are omitted from the form while preserving positional slots in API payloads.
- **Smart dropdowns:** Categorical columns (`Plateforme`, `Payeur`, `Grading`, `Société`, `Type`, `Motif`, `Language`, `Note`, and `Lot` on `Ventes`/`Frais`) render as `<select>` menus populated from existing sheet values, plus a **`+ Other (type custom value)…`** option that reveals a text input.
- **Smart pre-fill (Add mode):**
  - `Lot` on `Achats` → auto-incremented next sequential lot (e.g., `L509 → L510`)
  - `Date` / `Date achat` → today's date (`DD/MM/YYYY`)
  - `Quantité` → `1`

### Custom SVG Charts (`renderChartCard`)
Renders bar charts and line charts as crisp, scalable `<svg>` elements with 4 Y-axis gridlines, zero baseline, compact number formatting (`1.2k €`), negative-value red bars/dots, and native `<title>` hover tooltips.
