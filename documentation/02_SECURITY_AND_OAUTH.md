# 02 — Security, OAuth & Safe Write Mode

Archon handles private financial data and Google account access. This document details every security layer built into the application.

---

## 1. Google OAuth 2.0 Flow (Authorization Code + PKCE + State)

Implemented in `src/google_auth.rs`:

1. **Scope requested:**
   ```text
   https://www.googleapis.com/auth/spreadsheets openid email
   ```
   - `include_granted_scopes` is **omitted** so Google never silently attaches unrelated previously granted scopes.
   - `access_type=offline` and `prompt=consent` ensure Google issues a refresh token.
2. **PKCE (`S256`):**
   - On every login attempt, Archon generates a 48-byte cryptographically random `code_verifier` (URL-safe Base64 without padding) and computes:
     $$\text{code\_challenge} = \text{Base64UrlNoPad}\bigl(\text{SHA-256}(\text{code\_verifier})\bigr)$$
   - Only `code_challenge` is sent to Google's authorization endpoint; `code_verifier` is sent server-side during code exchange.
3. **Single-use CSRF `state` token:**
   - A 32-byte random `state` is stored in memory with a **10-minute TTL** (`PENDING_STATE_TTL_MINUTES = 10`).
   - On callback (`/api/auth/google/callback`), `consume_state()` removes and validates the entry in one atomic operation. Unknown, expired, or replayed states are rejected with `400 OAUTH_STATE_MISMATCH`.
4. **System Browser Handoff in Desktop Mode (Tauri):**
   - Google blocks OAuth inside embedded WebViews (`disallowed_useragent`).
   - When running inside the Tauri desktop app, clicking **Connect Google Account** calls `POST /api/auth/google/open-browser`, which opens Google's login URL in the OS default browser (Safari/Chrome/Edge) via the `open` crate. After approval, Google redirects to `http://127.0.0.1:3000/api/auth/google/callback`, tokens are saved to Keychain, and the desktop window automatically detects the new session.
5. **Automatic Token Refresh:**
   - `get_valid_access_token()` checks if `expires_at <= now + 60s`.
   - A Tokio `AsyncMutex` (`refresh_lock`) serializes concurrent refresh calls so only one refresh request is sent to Google even if multiple API calls hit expiry simultaneously.
6. **Disconnect:**
   - `POST /api/auth/google/disconnect` deletes the Keychain entry, clears the local `sync_cache`, and sends a best-effort revocation request to `https://oauth2.googleapis.com/revoke`.

---

## 2. Credential & Secret Storage

| Secret | Where It Is Stored | Exposed to Browser JS? | Committed to Git? |
| :--- | :--- | :---: | :---: |
| Google Access & Refresh Tokens | OS Keychain (`service: "kk-tcg-dashboard"`, `account: "google_oauth_tokens"`) | **Never** | **Never** |
| Google OAuth Client ID & Secret | `.env` (dev) **or** OS Keychain (`account: "google_oauth_client"`) | **Never** | **Never** |
| Tauri Private Signing Key | `~/.tauri/archon.key` + GitHub Actions Secret (`TAURI_SIGNING_PRIVATE_KEY`) | **Never** | **Never** |
| Tauri Public Key | `src-tauri/tauri.conf.json` (`pubkey`) | Public by design | Yes |

- Server-side logs (`tracing`) log error codes and HTTP status codes but **never** print bearer tokens, refresh tokens, or client secrets.
- Verified by automated test `test_end_to_end_sync_discovery_cache_resilience_and_readonly_api`.

---

## 3. Safe Write Mode Security Model

Archon protects your workbook from accidental corruption through **five independent guards**:

1. **Worksheet Allowlist (`EDITABLE_WORKSHEET_KEYS`):**
   - Only **`Achats`**, **`Ventes`**, **`Frais`**, and **`Historique 2026`** accept write endpoints (`POST /api/worksheets/{name}/rows`, `PUT /api/worksheets/{name}/rows/{row}`).
   - Summary/calculation sheets (`Bilan`, `Mensuel`, `Rendement`, `Réglages`, and any unknown extra sheets) return **`403 WORKSHEET_READ_ONLY`**.
2. **Write Scope Check (`has_write_scope()`):**
   - If a user is still signed in with an older `spreadsheets.readonly` token, write calls return **`403 WRITE_SCOPE_REQUIRED`** with instructions to reconnect.
3. **Server-Side & UI Formula Locking:**
   - During sync, Archon reads `valueRenderOption=FORMULA` and marks every cell starting with `=` (`is_formula: true`).
   - In the UI, formula columns are completely hidden from the Add/Edit modal.
   - Server-side, before any `PUT` update, Archon fetches the live row's formulas (`fetch_single_row_state`) and **skips any column containing a formula** (`=...`), ensuring formulas can never be overwritten even by a crafted API call.
4. **Formula Injection Blocking:**
   - Any input string starting with `=` submitted to `POST` or `PUT` is rejected with **`400 INVALID_INPUT`**.
5. **Optimistic Concurrency / Conflict Detection (`409 Conflict`):**
   - Every `PUT` update sends `expected_values` (what the user saw before editing).
   - Archon compares every non-formula cell in the live Google Sheet row against `expected_values`. If someone edited that row directly in Google Sheets since the last sync, Archon aborts with **`409 ROW_CONFLICT`** instead of overwriting newer data.

---

## 4. Web & Localhost Security Controls

Implemented in `src/routes.rs`:

- **Localhost Binding:** Server binds to `127.0.0.1:3000` by default (unreachable from LAN or internet).
- **CSRF / Cross-Origin Mutation Guard (`require_same_origin_on_mutations`):**
  - On all non-safe HTTP methods (`POST`, `PUT`, `PATCH`, `DELETE`), rejects requests with:
    - `Sec-Fetch-Site: cross-site` → `403 CSRF_BLOCKED`
    - `Origin` header whose host is not `127.0.0.1`, `localhost`, or `::1` → `403 CSRF_BLOCKED`
- **HTTP Security Headers (applied to all responses):**
  - `Content-Security-Policy`:
    ```text
    default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https://tcgplayer-cdn.tcgplayer.com; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'
    ```
  - `X-Content-Type-Options: nosniff`
  - `X-Frame-Options: DENY`
  - `Referrer-Policy: strict-origin-when-cross-origin`
- **XSS Prevention:** All dynamic content in `static/app.js` uses `document.createTextNode` / `textContent` rather than `innerHTML`.

---

## 5. Desktop Auto-Updater Cryptographic Signing

- Updates are signed during GitHub Actions CI using **Minisign / Ed25519** (`TAURI_SIGNING_PRIVATE_KEY`).
- `tauri-plugin-updater` verifies the `.sig` signature of every downloaded update archive against the embedded `pubkey` in `src-tauri/tauri.conf.json` before extracting or installing anything.
- Tauri v2 capabilities (`src-tauri/capabilities/default.json`) restrict remote IPC access strictly to `http://127.0.0.1:3000/*` and `http://localhost:3000/*`.
