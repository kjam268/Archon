# Archon — Full-Stack Technical Documentation

Welcome to the complete documentation for **Archon**, a cross-platform (macOS & Windows) desktop and local web application built in **Rust**, **Axum**, **SQLite**, **vanilla HTML/CSS/JavaScript**, and **Tauri v2**.

Archon turns a private **Google Sheets** workbook into a modern financial and Trading Card Game (TCG) portfolio dashboard with **Safe Write Mode**, live online EUR card & sealed product pricing, hoverable card visuals, and signed automatic updates.

---

## Documentation Map

| # | Document | What You Will Learn |
| :--- | :--- | :--- |
| **01** | [Architecture & Design Choices](./01_ARCHITECTURE_AND_DESIGN_CHOICES.md) | Full-stack architecture, Rust module responsibilities, Tauri desktop wrapper, and the engineering rationale behind every technology choice. |
| **02** | [Security, OAuth & Safe Write Mode](./02_SECURITY_AND_OAUTH.md) | Google OAuth 2.0 + PKCE (S256), OS Keychain storage, formula protection, conflict detection, CSP/CSRF headers, and Ed25519 update signing. |
| **03** | [Database Schema & REST API Reference](./03_DATABASE_AND_API_REFERENCE.md) | All SQLite tables, OS data paths, and complete reference for every `/api/*` endpoint, payload, and error code. |
| **04** | [Data Parsing, Algorithms & Math Formulas](./04_DATA_PARSING_AND_MATH_FORMULAS.md) | Exact formulas for header detection, type inference, USD→EUR conversion, -20% Cardmarket adjustment, P&L, F1 fuzzy matching, URL slug parsing, and staleness/backoff. |
| **05** | [Frontend & UI Sections Guide](./05_FRONTEND_AND_UI_SECTIONS.md) | Every page and component (`Dashboard`, `Market Prices`, all 8 worksheets, `Workbook Explorer`, `Settings`), accessible tables, SVG charts, card zoom, and smart modals. |
| **06** | [Testing, Development & Maintenance](./06_TESTING_AND_MAINTENANCE.md) | Local dev workflow, all 13 automated tests, how to add games/sheets/migrations, code quality gates, and debugging. |
| **07** | [Release, Installers & Auto-Update Guide](./RELEASE_AND_AUTO_UPDATE_GUIDE.md) | Beginner-friendly guide to signing keys, GitHub Secrets, Git tags, building macOS `.dmg` & Windows `.exe` installers, and shipping auto-updates. |

---

## High-Level System Overview

```mermaid
flowchart LR
    subgraph Desktop["Archon Desktop App (Tauri v2)"]
        UI["WebView / Browser UI<br/>(HTML + CSS + Vanilla JS)"]
        API["Embedded Rust Server<br/>(Axum + Tokio on 127.0.0.1:3000)"]
        DB[("Local SQLite Cache<br/>(archon.db)")]
        KC[("OS Keychain /<br/>Credential Manager")]
    end

    subgraph External["External Services"]
        GOAUTH["Google OAuth 2.0<br/>(System Browser + PKCE)"]
        GSHEETS["Google Sheets API v4<br/>(Source of Truth)"]
        TCGCSV["TCGCSV API<br/>(6 TCG Games, Daily Prices)"]
        FX["ECB Frankfurter API<br/>(Live USD → EUR FX)"]
        GH["GitHub Releases<br/>(latest.json + Signed Bundles)"]
    end

    UI <-->|"HTTP JSON (localhost)"| API
    API <--> DB
    API <-->|"Tokens & Client Secret"| KC
    API <-->|"PKCE Code Exchange & Refresh"| GOAUTH
    API <-->|"Read + Safe Write Mode"| GSHEETS
    API -->|"Daily Catalog Sync"| TCGCSV
    API -->|"Live EUR Rate"| FX
    Desktop -->|"Signed Auto-Update Check"| GH
```

---

## Technology Stack at a Glance

| Layer | Technology | Role |
| :--- | :--- | :--- |
| **Backend Language** | Rust (Edition 2021) | Memory-safe, fast, single-binary compilation |
| **Web Framework** | Axum 0.8 + Tokio 1 + Tower-HTTP 0.6 | Async HTTP API, security headers, CSRF middleware |
| **Local Storage** | SQLx 0.8 + SQLite | Settings, offline workbook cache, TCG market catalog, card links |
| **Secret Storage** | `keyring` 3 (`apple-native`, `windows-native`, `sync-secret-service`) | Stores OAuth tokens & client credentials in OS Keychain |
| **HTTP Client** | `reqwest` 0.12 (`rustls-tls`) | Pure-Rust TLS for Google APIs, TCGCSV, and Frankfurter FX |
| **Frontend** | Vanilla HTML5, CSS3, ES2022 JS | Zero bundler/framework overhead; compiled into binary via `include_bytes!` |
| **Desktop Packaging** | Tauri v2 + `tauri-plugin-updater` + `tauri-plugin-process` | Native macOS `.app`/`.dmg` & Windows `.exe`/`.msi` with signed auto-updates |
| **CI/CD** | GitHub Actions (`tauri-apps/tauri-action@v0`) | Automated cross-platform testing, signing, and GitHub Releases |
