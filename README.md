<p align="center">
  <img src="./static/logo.png" alt="Archon Logo" width="96" height="96" />
</p>

<h1 align="center">Archon</h1>

<p align="center">
  <strong>Modern Financial &amp; TCG Portfolio Desktop Dashboard powered by Google Sheets, Rust &amp; Tauri v2</strong>
</p>

<p align="center">
  <a href="https://kjam268.github.io/Archon/">
    <img src="https://img.shields.io/badge/Download-macOS%20%26%20Windows-2563eb?style=for-the-badge" alt="Download Archon" />
  </a>
  <a href="https://github.com/kjam268/Archon/releases/latest">
    <img src="https://img.shields.io/github/v/release/kjam268/Archon?style=for-the-badge&color=10b981" alt="Latest Release" />
  </a>
  <img src="https://img.shields.io/badge/Rust-Axum%20%2B%20Tauri%20v2-f97316?style=for-the-badge" alt="Rust + Tauri v2" />
</p>

---

**Archon** transforms a private **Google Sheets** workbook into a fast, native **macOS** and **Windows** desktop application. Google Sheets remains your single source of truth while Archon adds **Safe Write Mode** (formula-protected editing), live online EUR card pricing across **6 TCGs**, interactive portfolio analytics, and signed automatic updates.

> **Quick Download:** Visit the **[Archon Download Page](https://kjam268.github.io/Archon/)** (auto-detects macOS or Windows) or browse **[GitHub Releases](https://github.com/kjam268/Archon/releases/latest)**.

---

## Key Features

- **5-Mode Interactive Portfolio Dashboard:** Switch seamlessly between **Donut**, **Graph**, **Curve** (stock value evolution over time), **Cards**, and **Treemap** views, inspect **Current Money in the bank**, interactive **À verser** (with red/green participant payment dots & `+ Add Versement`), **À venir**, **What's next**, editable **Next Target** chase list, and searchable **Stock** with hoverable card visuals and editable market prices.
- **Portfolio & Market Analytics (`Analyse`):** Capital exposure by game, Sealed vs. Singles split, sourcing channels, top gainers/underperformers, and concentration risk.
- **Interactive Cost Word Map (`Frais`):** Radial mind-map breakdown of expenses organized by category (Grading, Shipping, Advances, Supplies, Platform Fees).
- **Live Online TCG Prices in EUR (-20% Cardmarket Adj.):** Free daily catalog from **TCGCSV** + live ECB USD→EUR exchange rate covering **One Piece**, **Lorcana**, **DBZ Fusion World**, **Riftbound**, **Pokémon**, and **Star Wars Unlimited** (singles & sealed). Hover any adjusted EUR price to inspect the raw converted TCGCSV EUR price; hover any card thumbnail to zoom.
- **Safe Write Mode & Formula Protection:** Add and edit rows on `Stock`, `Achats`, `Ventes`, and `Frais` with smart dropdowns and automatic pre-fill (next Lot number, today's date, Qty = 1). Formula cells (`=...`) are locked server-side and hidden from edit modals; optimistic conflict checks (`409 Conflict`) prevent overwriting concurrent edits.
- **Security First:** Google OAuth 2.0 with **PKCE (S256)** and state validation, credentials stored in **macOS Keychain / Windows Credential Manager**, strict CSP & localhost CSRF protection, and Ed25519-signed auto-updates.

---

## Installation (End Users — No Coding Required)

1. Download the installer for your OS from **[kjam268.github.io/Archon](https://kjam268.github.io/Archon/)** or **[GitHub Releases](https://github.com/kjam268/Archon/releases/latest)**:
   - **macOS (Apple Silicon):**
     1. Open `Archon_X.Y.Z_aarch64.dmg` and drag **Archon** into **Applications**.
     2. **First launch only:** Because Archon is not notarized with a paid Apple Developer certificate, macOS Gatekeeper may show *"“archon-desktop” is damaged and can’t be opened"*. The app is **not** damaged — click **Cancel**, open **Terminal**, and run once:
        ```bash
        xattr -cr /Applications/Archon.app
        ```
     3. Double-click **Archon** in **Applications** — it will now open normally.
   - **Windows (64-bit):** Double-click `Archon_X.Y.Z_x64-setup.exe`. First launch only: click **More info → Run anyway** on Windows SmartScreen.
2. Open **Archon → Settings**:
   - Expand **Step 1: Enter Google OAuth Client ID & Secret** and save them to your OS Keychain (no `.env` file needed).
   - Click **Connect Google Account**, sign in with your Gmail, and **tick the Google Sheets permission checkbox**.
   - Paste your native Google Sheet URL and click **Save Connection**.
3. Open **Market Prices** and click **Sync Online Prices (All 6 Games)** to populate card visuals and live EUR prices.

---

## Sharing with Partners (Team Setup)

1. **Owner (one-time):**
   - Add each partner's primary Gmail under **Google Cloud Console → Google Auth Platform → Audience → Test users**.
   - Share your native Google Sheet with their Gmail (**Editor** for Safe Write Mode, or **Viewer** for read-only).
   - Send them the shared `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET`, and Sheet URL via a private encrypted channel (never commit secrets to Git).
   - *(Optional)* Click **Export Matches** in **Market Prices** and share `archon-card-matches.json` so partners can import all card matches in one click.
2. **Partner:** Install the `.dmg` or `.exe` above—future updates install automatically via the in-app **Update & Restart** banner!

---

## Local Development (Rust + VS Code)

```bash
# 1. Clone & configure local .env
git clone https://github.com/kjam268/Archon.git
cd Archon
cp .env.example .env   # fill in GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET

# 2. Run the local web server (http://127.0.0.1:3000)
cargo run

# 3. Run the native Tauri desktop window in dev mode
npx -y @tauri-apps/cli@2 dev

# 4. Run all quality checks & automated tests (no live Google account required)
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

---

## Full Technical Documentation

Explore the complete full-stack documentation in [`documentation/`](./documentation/00_INDEX.md):

- [00 — Documentation Index & Architecture Diagram](./documentation/00_INDEX.md)
- [01 — Architecture & Design Choices](./documentation/01_ARCHITECTURE_AND_DESIGN_CHOICES.md)
- [02 — Security, OAuth & Safe Write Mode](./documentation/02_SECURITY_AND_OAUTH.md)
- [03 — Database Schema & REST API Reference](./documentation/03_DATABASE_AND_API_REFERENCE.md)
- [04 — Data Parsing, Algorithms & Math Formulas](./documentation/04_DATA_PARSING_AND_MATH_FORMULAS.md)
- [05 — Frontend & UI Sections Guide](./documentation/05_FRONTEND_AND_UI_SECTIONS.md)
- [06 — Testing, Development & Maintenance](./documentation/06_TESTING_AND_MAINTENANCE.md)
- [07 — Releases, Installers & Auto-Update Guide](./documentation/RELEASE_AND_AUTO_UPDATE_GUIDE.md)
