# Archon — Beginner's Guide to Releases, Installers & Auto-Updates

This guide explains step-by-step how to build and publish **macOS (`.dmg`)** and **Windows (`.exe` / `.msi`)** installers for Archon using GitHub Actions, and how automatic in-app updates work for you and your partner.

---

## 1. What Is the "Private Signing Key"?

Think of it like a **wax seal** on a letter:

- **Public key** (already saved inside `src-tauri/tauri.conf.json`): Safe for anyone to see. Every installed copy of Archon uses it to *verify* that an update genuinely came from you.
- **Private signing key** (saved on your Mac at `~/.tauri/archon.key`, **outside** this project folder): Secret stamp used only during builds to *sign* the installers.
- **Why it matters:** If someone ever tampered with a download, Archon would see the signature doesn't match and refuse to install it.
- **Security rules:**
  - **Never** copy `~/.tauri/archon.key` into your Git repository.
  - Keep a backup of `~/.tauri/archon.key` in your password manager (Apple Passwords, 1Password, Bitwarden, etc.).
  - Putting it in **GitHub Repository Secrets** is safe even on a **public** repository—GitHub encrypts it and never shows it to anyone.

---

## 2. One-Time GitHub Setup

Do this once before your first release:

1. **Copy your private signing key to your clipboard** (in the VS Code terminal on macOS):
   ```bash
   cat ~/.tauri/archon.key | pbcopy
   ```
   *(Nothing prints on screen—it is now copied to your clipboard.)*

2. **Save it as a GitHub Actions Secret:**
   - Open: `https://github.com/kjam268/Archon/settings/secrets/actions`
   - Click **New repository secret**
   - **Name:** `TAURI_SIGNING_PRIVATE_KEY` *(exact spelling, all caps)*
   - **Secret:** press `Cmd + V` to paste
   - Click **Add secret**

3. **Keep the repository Public for automatic in-app updates:**
   - Archon checks `https://github.com/kjam268/Archon/releases/latest/download/latest.json`.
   - Making the repo Public is safe because `.env`, `data/` (SQLite), `dist/`, and `~/.tauri/archon.key` are never committed to Git.

---

## 3. How Git Tags Work

Think of commits like pages in a book, and a **Git tag** (like `v0.1.0` or `v0.2.0`) like a **bookmark** marking an official release.

In `.github/workflows/release.yml`, GitHub Actions is configured to run automatically **only when you push a tag starting with `v`**:

- Normal `git push` → saves your code to GitHub **without** triggering a 5-minute installer build.
- `git tag v0.2.0` + `git push --tags` → tells GitHub to build, sign, and publish the macOS & Windows installers + `latest.json`.

---

## 4. How to Publish Any New Version (e.g., `v0.2.0`)

Whenever you add a new feature or fix a bug and want to ship it to the installed desktop apps:

### Step 1 — Bump the version number
Open `src-tauri/tauri.conf.json` and update `"version"` to the new number (higher than the previous one):

```json
"version": "0.2.0",
```

*(Version numbering tip: `0.1.1` for small bug fixes, `0.2.0` for new features, `1.0.0` for major milestones.)*

### Step 2 — Commit, tag, and push
Run these 5 commands in your VS Code terminal (replace `v0.2.0` with your new version):

```bash
git add .
git commit -m "Release v0.2.0"
git push
git tag v0.2.0
git push --tags
```

### Step 3 — Wait for GitHub Actions (~4–6 minutes)
1. Open **`https://github.com/kjam268/Archon/actions`**.
2. Wait until both jobs (`macos-latest` and `windows-latest`) show green checkmarks.
3. Open **`https://github.com/kjam268/Archon/releases`** to see your published release with:
   - `Archon_0.2.0_aarch64.dmg` (macOS installer)
   - `Archon_0.2.0_x64-setup.exe` & `.msi` (Windows installers)
   - `latest.json`, `.app.tar.gz`, and `.sig` files (used automatically by the auto-updater)

---

## 5. How Auto-Updates Work for You & Your Partner

Once Archon is installed:
- **Automatic check on startup:** 2 seconds after Archon opens, it silently checks GitHub Releases (`latest.json`).
- If a newer version is published, a banner appears at the top:  
  **`A new version of Archon (v0.2.0) is available! [Update to v0.2.0 & Restart]`**
- Clicking the button downloads the update, verifies your cryptographic signature, installs it, and restarts Archon automatically.
- You can also check manually anytime in **Settings → Desktop App Updates → Check for Updates**.

---

## 6. First-Time Installation Guide (macOS & Windows)

Send your partner the link to **`https://github.com/kjam268/Archon/releases`**:

### macOS
1. Download `Archon_X.Y.Z_aarch64.dmg`, double-click it, and drag **Archon** into **Applications**.
2. First launch only (because the app doesn't have a paid Apple Developer certificate):
   - Open **Applications**, **Right-click (or Control-click) Archon → Open → Open**.

### Windows
1. Download `Archon_X.Y.Z_x64-setup.exe` and double-click it.
2. First launch only (Windows SmartScreen popup):
   - Click **More info → Run anyway**, then follow the installer prompts.

### First-Time Setup Inside Archon (No `.env` File Needed)
1. Open **Settings**.
2. Expand **Step 1: Enter Google OAuth Client ID & Secret**, paste the shared credentials, and click **Save Credentials to Keychain**.
3. Click **Connect Google Account** (signs in via your browser—make sure to tick the Google Sheets permission checkbox).
4. Paste your Google Sheet URL and click **Save Connection**.
5. *(Optional)* Open **Market Prices**, click **Sync Online Prices (All 6 Games)**, and click **Import Matches** to load a shared `archon-card-matches.json`.

---

## 7. Quick Troubleshooting

| Issue | Fix |
| :--- | :--- |
| **Made a typo in a tag before pushing** | Delete it locally with `git tag -d v0.2.0`, then re-create it. |
| **Need to re-run the same tag after a fix** | Commit your fix, push, then move the tag: `git tag -f v0.2.0 && git push --tags -f`. |
| **Release shows a yellow "Draft" badge** | Open the release on GitHub → click **Edit** → click **Publish release** so the auto-updater can see `latest.json`. |
| **macOS asks for Keychain password** | Enter your normal Mac login password and click **Always Allow**. |
| **Partner gets Google "Access blocked"** | Add their primary Gmail under **Google Cloud Console → Google Auth Platform → Audience → Test users** and share the Google Sheet with them. |
