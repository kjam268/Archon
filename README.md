# K&K TCG — Read-Only Google Sheets Financial Dashboard

A secure, modern, **strictly read-only** financial dashboard built in Rust (Axum + Tokio + SQLx/SQLite) that uses your private Google Sheets workbook as the single source of truth.

> **Strictly Read-Only Guarantee:** This application only requests the `https://www.googleapis.com/auth/spreadsheets.readonly` Google OAuth scope and only implements read-only `GET` requests to the Google Sheets API. It cannot edit cells, add rows, delete records, or modify formulas. Google Sheets remains the only place where business data is edited.

---

## Features

- **Private Google Sheets Support** via Google OAuth 2.0 Authorization Code flow with **PKCE (S256)** and cryptographic **state validation**.
- **macOS Keychain Credential Storage**: OAuth access and refresh tokens are stored securely in your OS Keychain (`kk-tcg-dashboard`), never in SQLite, Git, or browser JavaScript.
- **Automatic Token Refresh**: Expired access tokens are refreshed transparently on the Rust backend.
- **Dynamic Worksheet Discovery & Mapping**: Supports the expected K&K TCG worksheets (`Bilan`, `Mensuel`, `Achats`, `Ventes`, `Frais`, `Réglages`, `Historique 2026`, `Rendement`), gracefully detects missing/renamed/extra sheets, and lets you map renamed tabs from the **Workbook Explorer** without touching code.
- **Reliable Auto-Sync & Offline Cache**: Auto-refreshes every 60 seconds (configurable), prevents duplicate simultaneous API calls, and keeps displaying the last valid cached snapshot with a clear warning if Google is temporarily unreachable.
- **Modern Responsive Dashboard**: Financial KPI cards, SVG charts derived directly from Google Sheets calculated values, and sortable/searchable/filterable read-only tables across desktop, tablet, and mobile.

---

## Beginner-Friendly Installation Guide for macOS (VS Code)

### 1. Install Rust (if not already installed)

Open **Terminal** on macOS and run:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Follow the on-screen prompts (press Enter for the default installation), then reload your shell:

```bash
source "$HOME/.cargo/env"
rustc --version
cargo --version
```

### 2. Open the Project in Visual Studio Code

1. Open **Visual Studio Code**.
2. Go to **File → Open Folder...** and select the project directory.
3. Recommended VS Code extensions:
   - **rust-analyzer** (`rust-lang.rust-analyzer`)
   - **Even Better TOML** (`tamasfe.even-better-toml`)
4. Open the integrated terminal in VS Code (**Terminal → New Terminal** or `` Ctrl+` ``).

### 3. Install Dependencies & Verify Build

Rust downloads and compiles all crate dependencies automatically via Cargo:

```bash
cargo check
```

### 4. Configure Google Cloud & Enable the Google Sheets API

1. Go to the [Google Cloud Console](https://console.cloud.google.com/).
2. Click the project dropdown at the top-left and choose **New Project** (for example: `KK-TCG-Dashboard`), then select it.
3. In the left sidebar, go to **APIs & Services → Library**.
4. Search for **Google Sheets API**, click it, and click **Enable**.

### 5. Configure OAuth Consent Screen & Create OAuth Credentials

1. In Google Cloud Console, go to **APIs & Services → OAuth consent screen** (or **Google Auth Platform → Branding / Audience**).
2. Choose **External** (unless you use Google Workspace Internal), enter an app name (e.g., `K&K TCG Dashboard`) and your email address.
3. Under **Test users**, add the Google email address(es) that have permission to view your K&K TCG Google Sheet.
   - *Note:* Keeping the app in **Testing** mode is ideal for a private personal/team dashboard—only listed test users can sign in.
4. Go to **APIs & Services → Credentials → Create Credentials → OAuth client ID**.
5. Choose **Web application** as the Application type.
6. Under **Authorized redirect URIs**, add this exact URI:
   ```text
   http://127.0.0.1:3000/api/auth/google/callback
   ```
7. Click **Create** and copy your **Client ID** and **Client Secret**.

### 6. Configure Environment Variables

Create your local `.env` file from the provided template:

```bash
cp .env.example .env
```

Open `.env` in VS Code and paste your Google OAuth credentials:

```env
APP_HOST=127.0.0.1
APP_PORT=3000
DATABASE_URL=sqlite://data/kk_tcg.db?mode=rwc
GOOGLE_CLIENT_ID=your-real-client-id.apps.googleusercontent.com
GOOGLE_CLIENT_SECRET=your-real-client-secret
GOOGLE_REDIRECT_URI=http://127.0.0.1:3000/api/auth/google/callback
DEFAULT_REFRESH_INTERVAL_SECS=60
RUST_LOG=info,kk_tcg_dashboard=debug
```

> **Security:** `.env` and `data/` are listed in `.gitignore`. Never commit `.env` or real credentials to Git.

### 7. Start the Application

In the VS Code terminal, run:

```bash
cargo run
```

When you see:

```text
K&K TCG Read-Only Google Sheets Dashboard listening on http://127.0.0.1:3000
```

Open your browser and go to:

```text
http://127.0.0.1:3000
```

### 8. Connect Your Google Account & Spreadsheet

1. Click **Settings** in the left sidebar.
2. Click **Connect Google Account** and sign in with the Google account that has view access to your private K&K TCG spreadsheet.
   - On macOS, you may be prompted once to allow the app to access your **Keychain** (`kk-tcg-dashboard`) — click **Always Allow**.
3. Copy the normal URL of your Google Sheet from your browser (e.g., `https://docs.google.com/spreadsheets/d/.../edit#gid=0`) and paste it into **Google Sheets URL or Spreadsheet ID**.
4. Click **Test Connection** to verify metadata access, then click **Save Connection**.
5. Navigate to **Dashboard** or **Workbook Explorer** to view your financial data and optionally map any renamed worksheets.

---

## Running Automated Tests

The test suite uses a local mock Google API server and does **not** require a live Google account:

```bash
cargo fmt --check
cargo check
cargo test
```

---

## Backing Up Application Configuration Safely

Your business data lives safely in Google Sheets. Locally, the application stores only:
- `.env` — your OAuth Client ID/Secret and local port settings.
- `data/kk_tcg.db` — your saved spreadsheet URL, refresh interval, custom worksheet mapping, and read-only cache.
- macOS Keychain entry (`kk-tcg-dashboard`) — your OAuth tokens.

To back up your configuration safely:
1. Back up `data/kk_tcg.db` to an encrypted drive or password-protected archive:
   ```bash
   cp data/kk_tcg.db ~/Documents/kk_tcg_config_backup_$(date +%Y%m%d).db
   ```
2. Store your `.env` values (especially `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET`) in a password manager (such as 1Password, Bitwarden, or Apple Passwords) rather than plain-text cloud folders or Git.
3. You do **not** need to back up Keychain tokens—you can always reconnect your Google account in one click from **Settings**.

---

## Troubleshooting Common Errors

| Symptom | Cause | Fix |
| :--- | :--- | :--- |
| `redirect_uri_mismatch` during Google sign-in | Redirect URI in Google Cloud Console doesn't match `.env` | Ensure Google Cloud Console has `http://127.0.0.1:3000/api/auth/google/callback` (exact match, no trailing slash). |
| `Access blocked: app has not completed Google verification` | Your Google account isn't listed as a Test User | Add your email under **OAuth consent screen → Test users** in Google Cloud Console. |
| `Permission denied` (HTTP 403) | Signed-in Google account cannot view the spreadsheet | Share the Google Sheet (Viewer access is enough) with the connected Google account, or reconnect with the right account. |
| `Spreadsheet not found` (HTTP 404) | Wrong URL/ID or deleted spreadsheet | Copy the full URL directly from Google Sheets and click **Test Connection** in Settings. |
| `Worksheet '...' was not found` | A tab was renamed in Google Sheets | Open **Workbook Explorer**, map the expected section to the renamed tab, and click **Save Worksheet Mapping**. |
| `Showing last successfully cached data` | Temporary internet drop or Google API rate limit | Keep viewing your cached dashboard; click **Refresh** once connectivity returns or increase the refresh interval in Settings. |
| Port 3000 already in use | Another process is bound to port 3000 | Change `APP_PORT=3001` and `GOOGLE_REDIRECT_URI=http://127.0.0.1:3001/api/auth/google/callback` in `.env` and Google Cloud Console. |
