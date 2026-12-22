# 06 — Testing, Development & Maintenance

This guide covers day-to-day development, running the automated test suite, extending Archon cleanly, and debugging common issues.

---

## 1. Local Development Workflow

```bash
# 1. Start the local server (reads .env if present, serves static/ directly from disk)
cargo run

# 2. Open in browser
open http://127.0.0.1:3000
```

- **Editing HTML/CSS/JS (`static/`):** Just save the file and hard-refresh your browser (`Cmd + Shift + R`)—no `cargo run` restart needed!
- **Editing Rust (`src/`):** Stop (`Ctrl + C`) and run `cargo run` again.
- **Testing the Desktop Window locally (Tauri):**
  ```bash
  npx -y @tauri-apps/cli@2 dev
  ```

---

## 2. Code Quality Gates (Run Before Every Commit/Release)

Run all checks in one command:

```bash
cargo fmt --check && \
cargo clippy --all-targets -- -D warnings && \
cargo check && \
cargo check --manifest-path src-tauri/Cargo.toml && \
cargo test && \
node --check static/app.js
```

All 6 gates must exit with code `0` and zero warnings.

---

## 3. Automated Test Suite (`tests/integration_tests.rs`)

All **13 tests** run completely offline with an in-memory SQLite database (`sqlite::memory:`), `InMemoryTokenStore`, and a local mock Axum HTTP server simulating Google OAuth, Google Sheets API v4, TCGCSV, and Frankfurter FX.

| Test Name | What It Verifies |
| :--- | :--- |
| `test_spreadsheet_url_parsing_and_id_extraction` | Standard URLs, `/u/1/d/...` multi-account URLs, raw IDs, and rejection of invalid hosts/IDs. |
| `test_header_detection_and_spreadsheet_response_parsing` | Skipping title/blank rows, column type inference (`Date`, `Currency`, `Number`), and formatted vs raw values. |
| `test_date_and_currency_formatting` | `format_currency_eur` (positive, negative, zero, non-breaking spaces) and `format_date_display`. |
| `test_oauth_state_validation_and_pkce_and_safe_write_scope` | `S256` PKCE challenge verification, single-use state rejection on replay, and `spreadsheets openid email` scope. |
| `test_a1_column_letter_conversion` | `0 → A`, `25 → Z`, `26 → AA`, `27 → AB`. |
| `test_automatic_token_refresh_when_expired` | Transparent refresh of an expired access token via mock `/token` endpoint. |
| `test_empty_cell_handling` | Empty cell defaults and numeric conversion. |
| `test_security_headers_and_csrf_protection` | Strict `Content-Security-Policy` header, blocking cross-origin `POST` (`403`), allowing localhost `POST` (`200`). |
| `test_end_to_end_sync_discovery_cache_resilience_and_readonly_api` | Full sync, secret redaction in `/api/status`, found/mapped/missing/extra sheet discovery, `404` on missing sheet, `405` on write verbs against `/api/worksheets/{name}`, and retaining valid cache during Google `503` outages. |
| `test_market_price_sync_search_eur_conversion_and_historique_valuation` | Mock TCGCSV + FX sync, USD→EUR conversion, `-20%` Cardmarket adjustment, raw TCGCSV preservation, local linking, `Historique 2026` valuation, and `price_trend = "higher"`. |
| `test_safe_write_mode_formula_protection_and_conflict_detection` | `403` on read-only `Bilan`, `200` on `Achats` append, `409 Conflict` on stale `expected_values`, skipping formula cells (`=C2*2`) during `PUT`, and `400` on formula injection. |
| `test_card_link_parsing_cardmarket_tcgplayer_and_others` | Cardmarket game/slug parsing (Lorcana, DBZ Fusion World), TCGplayer exact product ID extraction, eBay host labeling. |
| `test_export_and_import_price_links_for_partner_sharing` | Roundtrip JSON export & import of card matches between two independent SQLite databases. |

---

## 4. Common Maintenance Tasks

### How to Add a New TCG Game to Market Prices
1. Look up the game's TCGCSV `categoryId` at `https://tcgcsv.com/tcgplayer/categories`.
2. Add `(category_id, "Game Name")` to `SUPPORTED_GAMES` in `src/market_prices.rs`.
3. Add a matching URL game mapping in `parse_card_link()` (for Cardmarket URLs) and `detect_game_hint()` in `src/market_prices.rs`.
4. Add `{ id: '<id>', label: 'Game Name' }` to `MARKET_GAMES` in `static/app.js`.
5. Run `cargo test` and click **Sync Online Prices** in the UI.

### How to Make Another Worksheet Editable (or Read-Only)
- Edit `EDITABLE_WORKSHEET_KEYS` in `src/models.rs`:
  ```rust
  pub const EDITABLE_WORKSHEET_KEYS: &[&str] = &["achats", "ventes", "frais", "historique_2026"];
  ```
- Both the backend (`403 WORKSHEET_READ_ONLY` guard) and the frontend (**+ Add Row** / **Edit** buttons) automatically obey this single constant.

### How to Change the Cardmarket Discount Percentage
- Update `CARDMARKET_ADJUSTMENT_FACTOR` and `CARDMARKET_DISCOUNT_PCT` at the top of `src/market_prices.rs` (currently `0.80` / `20.0`), and update the corresponding assertions in `tests/integration_tests.rs`.

### How to Add a New SQLite Migration
1. Create a new numbered SQL file in `migrations/` (e.g., `migrations/0003_my_feature.sql`).
2. `sqlx::migrate!("./migrations")` automatically applies it once on next startup. Never modify an already-applied migration file (`0001_...` or `0002_...`).

### How to Replace the App Logo
1. Save a square PNG (`256×256` recommended, keep under 100 KB) to `static/logo.png`.
2. Regenerate native desktop icons for macOS & Windows:
   ```bash
   npx -y @tauri-apps/cli@2 icon static/logo.png
   ```

---

## 5. Debugging & Logs

- Control verbosity via `RUST_LOG` (e.g., `RUST_LOG=debug cargo run`).
- Inspect local SQLite cache directly on macOS:
  ```bash
  sqlite3 data/kk_tcg.db ".tables"
  sqlite3 data/kk_tcg.db "SELECT * FROM app_config;"
  sqlite3 data/kk_tcg.db "SELECT * FROM market_sync_meta;"
  ```
- In an installed macOS desktop app, the database is at:
  `~/Library/Application Support/Archon/archon.db`
- To reset OAuth tokens completely, click **Settings → Disconnect Account** (or remove the `kk-tcg-dashboard` entry in macOS Keychain Access / Windows Credential Manager).

---

## 6. Releasing New Versions

For the complete step-by-step release, signing key, Git tag, and auto-update workflow, see [RELEASE_AND_AUTO_UPDATE_GUIDE.md](./RELEASE_AND_AUTO_UPDATE_GUIDE.md).
