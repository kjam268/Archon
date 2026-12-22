# 01 — Architecture & Design Choices

This document explains how Archon is structured across its Rust backend, embedded frontend, and Tauri v2 desktop wrapper, along with the engineering rationale behind every major design choice.

---

## 1. Repository Layout

```text
Archon/
├── Cargo.toml                  # Main Rust library & CLI server crate (kk-tcg-dashboard)
├── .env.example                # Template for optional local dev environment variables
├── migrations/
│   ├── 0001_initial.sql        # app_config & sync_cache tables
│   └── 0002_market_prices.sql  # market_catalog, market_fx, market_sync_meta, stock_price_links
├── src/
│   ├── main.rs                 # CLI entry point (for `cargo run` development)
│   ├── lib.rs                  # Public module exports, DB path resolution, `start_embedded_server`
│   ├── error.rs                # Typed `AppError` enum -> HTTP status + JSON error codes
│   ├── models.rs               # All domain structs, DTOs, and worksheet constants
│   ├── google_auth.rs          # OAuth 2.0 + PKCE (S256), token refresh, Keychain store
│   ├── google_sheets.rs        # Google Sheets API v4 client (read + Safe Write Mode)
│   ├── spreadsheet_config.rs   # URL/ID extraction, validation, SQLite config persistence
│   ├── sync_service.rs         # Single-flight sync, background auto-refresh, conflict-checked writes
│   ├── dashboard.rs            # Header detection, column typing, KPI/chart extraction, formatting
│   ├── market_prices.rs        # TCGCSV 6-game catalog, ECB FX, -20% adj., fuzzy & URL matching
│   └── routes.rs               # Axum router, CSRF middleware, CSP headers, embedded static serving
├── static/
│   ├── index.html              # Single-page shell & sidebar navigation
│   ├── styles.css              # Design tokens, light/dark themes, responsive tables, modals
│   ├── app.js                  # SPA router, safe DOM builder, charts, modals, Tauri updater hooks
│   └── logo.png                # 256x256 optimized brand logo (61 KB)
├── src-tauri/
│   ├── Cargo.toml              # Tauri v2 desktop binary crate (archon-desktop)
│   ├── tauri.conf.json         # Window config, bundle targets, updater pubkey & endpoint
│   ├── capabilities/default.json # Remote localhost capability + updater/process permissions
│   ├── icons/                  # Generated macOS (.icns), Windows (.ico), and PNG icons
│   └── src/main.rs             # Spawns embedded Axum server, opens native window, IPC commands
├── tests/
│   └── integration_tests.rs    # 13 unit & end-to-end tests using local mock HTTP servers
├── .github/workflows/
│   └── release.yml             # Cross-platform macOS & Windows signed installer CI/CD
└── documentation/              # Exhaustive project documentation (this folder)
```

---

## 2. Backend Module Responsibilities

| Module | Core Responsibility |
| :--- | :--- |
| **`lib.rs`** | Resolves the SQLite database path per OS (`default_database_url`), runs SQLx migrations (`init_db_pool`), and exposes `start_embedded_server` shared by both the CLI (`src/main.rs`) and desktop app (`src-tauri/src/main.rs`). |
| **`error.rs`** | Centralizes all failure modes (`AppError`), logs diagnostics server-side without secrets, and maps each variant to an accurate HTTP status code (`400`, `401`, `403`, `404`, `409`, `428`, `429`, `502`, `500`) and machine-readable `code`. |
| **`google_auth.rs`** | Implements OAuth 2.0 Authorization Code flow with PKCE `S256` and single-use `state` tokens (10-min TTL). Persists both OAuth tokens and optional OAuth client credentials in the OS Keychain via a `TokenStore` trait (`KeychainTokenStore` in prod, `InMemoryTokenStore` in tests). |
| **`google_sheets.rs`** | Communicates with Google Sheets API v4. Reads `FORMATTED_VALUE`, `UNFORMATTED_VALUE`, and `FORMULA` in parallel `batchGet` calls, retries transient `429`/`5xx`/network failures with backoff, and performs Safe Write Mode `values:batchUpdate` and `values/{range}:append`. |
| **`spreadsheet_config.rs`** | Parses Google Sheets URLs (including `/u/0/d/<ID>/...` variants) and raw IDs, clamps refresh intervals (`15s`–`3600s`), and saves/loads `app_config` in SQLite. |
| **`sync_service.rs`** | Coordinates single-flight synchronization using a Tokio `Mutex` + `AtomicBool` so concurrent manual and background refreshes never fire duplicate API calls. Preserves the last valid cached snapshot during outages and runs conflict/formula checks before writes. |
| **`dashboard.rs`** | Parses raw worksheet grids into typed columns and rows, tracks exact 1-based Google Sheets row numbers, resolves accent-insensitive / user-mapped sheet names, builds KPI cards and charts strictly from real data, and formats Euro currency and dates. |
| **`market_prices.rs`** | Syncs daily TCGCSV catalogs for 6 games (One Piece, Lorcana, DBZ Fusion World, Riftbound, Pokémon, Star Wars Unlimited) + live ECB USD→EUR exchange rates, applies the `-20%` Cardmarket adjustment, evaluates `Historique 2026` stock and `Rendement` Column 1 links, and supports JSON export/import of card matches. |
| **`routes.rs`** | Defines all `/api/*` routes, embeds `static/*` into the binary via `include_bytes!`, enforces CSP/security headers, and blocks cross-origin browser mutations via `require_same_origin_on_mutations`. |

---

## 3. Key Design Choices & Rationale

### Why Google Sheets as Single Source of Truth (with SQLite as Local Cache)?
- **Zero lock-in:** Financial data remains editable directly in Google Sheets with full spreadsheet formula power, version history, and sharing.
- **Instant UX & offline resilience:** SQLite caches the latest full `WorkbookSnapshot` so pages load in milliseconds and remain viewable with a warning banner if Google or Wi-Fi goes down.
- **No unnecessary server infrastructure:** Partners stay synchronized simply by sharing the same Google Sheet—no central cloud database to host, secure, or pay for.

### Why Axum + Local HTTP Server Inside Tauri v2?
- **Single codebase for web & desktop:** Both `cargo run` (development in Chrome/Safari) and the bundled Tauri v2 desktop app execute the exact same `start_embedded_server("127.0.0.1", 3000, ...)` function.
- **Native OAuth callback:** Google OAuth 2.0 requires a standard HTTP redirect URI (`http://127.0.0.1:3000/api/auth/google/callback`). Running the local Axum server handles the system-browser callback seamlessly without custom URL schemes.
- **Static assets embedded with `include_bytes!`:** In local development, `serve_asset()` checks if `static/` exists on disk first (giving instant browser-refresh editing); in bundled `.app`/`.exe` installations, it serves the bytes compiled into the binary so the app works regardless of working directory.

### Why Vanilla HTML/CSS/JS (Zero Frontend Build Step)?
- **Zero npm/Webpack/Vite maintenance:** No `node_modules` dependency churn or build pipeline breakage—anyone can edit `static/app.js` or `static/styles.css` and refresh immediately.
- **Zero-XSS DOM construction:** All spreadsheet values are rendered through a tiny `el()` helper using `textContent` (never `innerHTML`), eliminating DOM XSS even if a spreadsheet cell contains HTML/script characters.
- **Self-contained SVG charts:** Charts render natively as accessible `<svg>` elements with zero external CDN scripts, working 100% offline.

### Why `reqwest` with `rustls-tls`?
- Avoids OpenSSL linking issues on macOS and Windows, making cross-platform GitHub Actions builds deterministic and self-contained.

### Why TCGCSV + ECB Frankfurter (Instead of Scraping Cardmarket)?
- Cardmarket closed public API registration for personal accounts and blocks automated scraping via Cloudflare anti-bot protection.
- **TCGCSV** (`tcgcsv.com`) is free, requires no API key, updates daily, and covers all 6 games in the workbook (singles + sealed). Combined with the free **European Central Bank (Frankfurter)** USD→EUR feed and a `-20%` Cardmarket adjustment (with hover access to raw TCGCSV EUR), it provides reliable, legal, zero-cost EU market estimates.

### Why OS Keychain for Secrets?
- Storing OAuth tokens or client secrets in SQLite or `.env` leaves credentials in plain text on disk. Using `keyring` delegates encryption to **macOS Keychain** (`apple-native`), **Windows Credential Manager** (`windows-native`), or Linux Secret Service (`sync-secret-service`).
