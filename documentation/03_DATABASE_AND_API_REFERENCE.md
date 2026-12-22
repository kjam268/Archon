# 03 — Database Schema & REST API Reference

---

## 1. Local SQLite Database

### Database Path Resolution (`default_database_url()` in `src/lib.rs`)
1. If `DATABASE_URL` is set in the environment or `.env`, that URL is used.
2. If running from a development checkout (`Cargo.toml` or `data/kk_tcg.db` exists in CWD), Archon uses `sqlite://data/kk_tcg.db?mode=rwc`.
3. In installed desktop apps (macOS `.app` / Windows `.exe`), Archon resolves the OS standard user data directory via `directories::ProjectDirs::from("com", "kktcg", "Archon")`:
   - **macOS:** `~/Library/Application Support/Archon/archon.db`
   - **Windows:** `%APPDATA%\Archon\archon.db`
   - **Linux:** `~/.local/share/Archon/archon.db`

Migrations in `migrations/` run automatically on startup via `sqlx::migrate!("./migrations")`.

---

### Schema — Migration `0001_initial.sql`

#### `app_config` (single-row configuration table, `id = 1`)
| Column | Type | Description |
| :--- | :--- | :--- |
| `id` | `INTEGER PRIMARY KEY CHECK (id = 1)` | Enforces single configuration row |
| `spreadsheet_url` | `TEXT` | Full Google Sheets URL saved by user |
| `spreadsheet_id` | `TEXT` | Extracted Google Spreadsheet ID |
| `spreadsheet_title` | `TEXT` | Title fetched from Google Sheets metadata |
| `refresh_interval_secs` | `INTEGER NOT NULL DEFAULT 60` | Auto-sync interval in seconds (clamped `15`–`3600`) |
| `worksheet_mapping_json` | `TEXT NOT NULL DEFAULT '{}'` | JSON map `{ logical_key: actual_sheet_title }` |
| `updated_at` | `TEXT NOT NULL` | RFC 3339 UTC timestamp |

#### `sync_cache` (single-row read-through cache, `id = 1`)
| Column | Type | Description |
| :--- | :--- | :--- |
| `id` | `INTEGER PRIMARY KEY CHECK (id = 1)` | Enforces single snapshot row |
| `spreadsheet_id` | `TEXT NOT NULL` | Spreadsheet ID of cached snapshot |
| `spreadsheet_title` | `TEXT NOT NULL` | Workbook title |
| `payload_json` | `TEXT NOT NULL` | Full serialized `WorkbookSnapshot` JSON |
| `synced_at` | `TEXT NOT NULL` | RFC 3339 UTC timestamp of last successful sync |

---

### Schema — Migration `0002_market_prices.sql`

#### `market_catalog` (cached online TCG singles & sealed products)
| Column | Type | Description |
| :--- | :--- | :--- |
| `product_id` | `INTEGER PRIMARY KEY` | TCGplayer / TCGCSV product ID |
| `category_id` | `INTEGER NOT NULL` | Game ID (`68`, `71`, `80`, `89`, `3`, `79`) — indexed |
| `game_name` | `TEXT NOT NULL` | Human-readable game name |
| `group_id` | `INTEGER NOT NULL` | Expansion / set ID |
| `group_name` | `TEXT NOT NULL` | Expansion / set name |
| `name` | `TEXT NOT NULL` | Full English product/card name |
| `clean_name` | `TEXT NOT NULL` | Normalized searchable name — indexed |
| `image_url` | `TEXT` | TCGplayer CDN thumbnail URL |
| `product_url` | `TEXT` | External TCGplayer product link |
| `sub_type` | `TEXT NOT NULL DEFAULT 'Normal'` | Printing variant (`Normal`, `Foil`, `Holofoil`, etc.) |
| `market_price_usd` | `REAL` | Primary USD market price (fallback: mid → low) |
| `low_price_usd` | `REAL` | USD low price |
| `mid_price_usd` | `REAL` | USD mid price |
| `updated_at` | `TEXT NOT NULL` | RFC 3339 UTC timestamp |

#### `market_fx` (single-row currency exchange cache, `id = 1`)
| Column | Type | Description |
| :--- | :--- | :--- |
| `id` | `INTEGER PRIMARY KEY CHECK (id = 1)` | Single row |
| `usd_to_eur` | `REAL NOT NULL` | Latest USD → EUR multiplier |
| `source` | `TEXT NOT NULL` | e.g., `ECB (Frankfurter)` |
| `updated_at` | `TEXT NOT NULL` | RFC 3339 UTC timestamp |

#### `market_sync_meta` (per-game sync timestamps & counts)
| Column | Type | Description |
| :--- | :--- | :--- |
| `category_id` | `INTEGER PRIMARY KEY` | TCGCSV category ID |
| `game_name` | `TEXT NOT NULL` | Game name |
| `product_count` | `INTEGER NOT NULL` | Number of cached products in this category |
| `synced_at` | `TEXT NOT NULL` | RFC 3339 UTC timestamp |

#### `stock_price_links` (local user-confirmed item-to-product overrides)
| Column | Type | Description |
| :--- | :--- | :--- |
| `item_key` | `TEXT PRIMARY KEY` | Normalized item key (`Historique 2026` or `rendement::url::label`) |
| `item_label` | `TEXT NOT NULL` | Display label from spreadsheet |
| `product_id` | `INTEGER NOT NULL` | Linked `market_catalog.product_id` |
| `updated_at` | `TEXT NOT NULL` | RFC 3339 UTC timestamp |

---

## 2. Complete REST API Reference (`/api/*`)

All endpoints return JSON. Error responses share the uniform envelope:
```json
{ "error": "Human-friendly message", "code": "MACHINE_ERROR_CODE" }
```

### Status & Synchronization
| Method | Path | Description |
| :--- | :--- | :--- |
| `GET` | `/api/status` | Returns `ConnectionStatus`: auth state, `write_enabled`, `oauth_configured`, `account_email`, spreadsheet config, and `SyncStatus`. Never includes tokens or secrets. |
| `GET` | `/api/sync/status` | Lightweight sync status (`is_syncing`, `has_cached_data`, `last_synced_at`, `last_error`, `is_stale`, `refresh_interval_secs`). |
| `POST` | `/api/sync/refresh` | Triggers an immediate single-flight Google Sheets sync. Returns `{ ok, synced_at, spreadsheet_title, worksheet_count }`. |

### Google Authentication
| Method | Path | Description |
| :--- | :--- | :--- |
| `GET` | `/api/auth/google/start` | Generates PKCE + `state` and returns `307 Temporary Redirect` to Google OAuth consent screen. |
| `POST` | `/api/auth/google/open-browser` | Generates PKCE + `state` and opens Google OAuth in the OS default browser (used by Tauri desktop window). |
| `GET` | `/api/auth/google/callback` | Validates `state`, exchanges `code` + `code_verifier`, stores tokens in Keychain, kicks off background sync, redirects to `/#settings?connected=1`. |
| `POST` | `/api/auth/google/disconnect` | Clears Keychain tokens, clears local `sync_cache`, revokes token best-effort. |

### Configuration & Connection Testing
| Method | Path | Request Body | Description |
| :--- | :--- | :--- | :--- |
| `POST` | `/api/config/oauth` | `{ "client_id": "...", "client_secret": "..." }` | Saves Google OAuth client credentials into OS Keychain at runtime. |
| `GET` | `/api/config/spreadsheet` | — | Returns current `SpreadsheetConfig`. |
| `POST` | `/api/config/spreadsheet` | `{ "spreadsheet_input": "...", "refresh_interval_secs": 60 }` | Extracts & validates ID, saves config, clears old cache if sheet changed, triggers sync if authenticated. |
| `POST` | `/api/config/mapping` | `{ "worksheet_mapping": { "ventes": "Ventes 2026" } }` | Saves custom logical-key → sheet-title mapping overrides. |
| `POST` | `/api/config/test` | `{ "spreadsheet_input": "..." }` *(optional)* | Reads spreadsheet metadata only to verify connectivity and permissions; returns title and worksheet names. |

### Dashboard, Worksheets & Safe Write Mode
| Method | Path | Request Body | Description |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/dashboard` | — | Returns `DashboardResponse`: `Bilan` KPI cards, `bilan_items`, charts from `Bilan`/`Mensuel`/`Rendement`, missing & available sheet lists. |
| `GET` | `/api/worksheets` | — | Returns `WorksheetsOverviewResponse`: status of all 8 expected sheets (`found`/`mapped`/`missing`), previews (dimensions, headers, 5 sample rows), and extra sheets. |
| `GET` | `/api/worksheets/{name}` | — | Returns `WorksheetDataResponse` for logical key or exact sheet title: `editable`, `columns`, `rows`, `sheet_row_numbers`, `formula_columns`, `key_values`, `charts`. |
| `POST` | `/api/worksheets/{name}/rows` | `{ "values": ["...", ...] }` | **Safe Write Mode:** Appends a row to `Achats`, `Ventes`, `Frais`, or `Historique 2026`, then re-syncs. Rejects read-only sheets (`403`) and formulas (`400`). |
| `PUT` | `/api/worksheets/{name}/rows/{row}` | `{ "updates": { "1": "New" }, "expected_values": [...] }` | **Safe Write Mode:** Updates non-formula cells in 1-based sheet row `{row}` after conflict check (`409` if changed) and formula lock check, then re-syncs. |

### Online TCG Market Prices & Valuation
| Method | Path | Query / Body | Description |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/market/status` | — | Returns sync progress, per-game product counts/timestamps across all 6 games, and USD→EUR FX rate. |
| `POST` | `/api/market/sync` | `{ "category_ids": [68, ...] }` *(optional)* | Starts background TCGCSV + Frankfurter FX sync for specified games (or all 6). |
| `GET` | `/api/market/search` | `?q=...&category_id=...&limit=20` | Searches cached English singles & sealed products; returns both raw TCGCSV EUR and `-20%` Cardmarket-adjusted EUR prices. |
| `GET` | `/api/market/valuation` | — | Evaluates `Historique 2026` stock against cached `-20%` EUR market prices and local links. |
| `GET` | `/api/market/rendement` | — | Evaluates `Rendement` Column 1 Cardmarket/TCGplayer links for card visuals, `-20%` EUR prices, and P&L. |
| `POST` | `/api/market/link` | `{ "item_key": "...", "item_label": "...", "product_id": 500001 }` | Saves a local item-to-product match in SQLite (pass `product_id: null` to unlink). |
| `GET` | `/api/market/links/export` | — | Downloads all local card matches as a `PriceLinksBundle` JSON for partner sharing. |
| `POST` | `/api/market/links/import` | `PriceLinksBundle` JSON | Merges/upserts a partner's exported card matches into local SQLite. |

---

## 3. Standard Error Codes (`src/error.rs`)

| HTTP | Code | Meaning |
| :--- | :--- | :--- |
| `400` | `INVALID_SPREADSHEET_URL` / `INVALID_SPREADSHEET_ID` | Malformed URL, non-Google host, or invalid ID characters/length |
| `400` | `OAUTH_STATE_MISMATCH` | Missing, expired (>10 min), or replayed OAuth state |
| `400` | `INVALID_INPUT` | Missing required fields or formula injection (`=...`) attempt |
| `401` | `NOT_AUTHENTICATED` / `TOKEN_REFRESH_FAILED` | No Google session or expired refresh token |
| `403` | `GOOGLE_PERMISSION_DENIED` | Connected Google account lacks access to the spreadsheet |
| `403` | `WORKSHEET_READ_ONLY` | Write attempted on a protected summary sheet (`Bilan`, `Mensuel`, `Rendement`, `Réglages`) |
| `403` | `WRITE_SCOPE_REQUIRED` | Session still uses `.readonly` scope; user must reconnect |
| `403` | `CSRF_BLOCKED` | Cross-origin or cross-site mutation blocked by middleware |
| `404` | `SPREADSHEET_NOT_FOUND` / `WORKSHEET_NOT_FOUND` | Spreadsheet or requested tab does not exist |
| `409` | `ROW_CONFLICT` | Row was edited in Google Sheets since the last sync |
| `428` | `SPREADSHEET_NOT_CONFIGURED` | No spreadsheet URL/ID saved yet |
| `429` | `GOOGLE_RATE_LIMITED` | Google Sheets API quota exceeded after retries |
| `502` | `GOOGLE_API_ERROR` / `NETWORK_ERROR` / `OAUTH_NOT_CONFIGURED` | Upstream Google/network failure or missing OAuth client config |
