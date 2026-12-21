-- K&K TCG Local Configuration and Read-Only Cache Schema
-- Google Sheets remains the single source of truth for all business data.
-- OAuth tokens are stored in the OS Keychain, never in SQLite.

CREATE TABLE IF NOT EXISTS app_config (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    spreadsheet_url TEXT,
    spreadsheet_id TEXT,
    spreadsheet_title TEXT,
    refresh_interval_secs INTEGER NOT NULL DEFAULT 60,
    worksheet_mapping_json TEXT NOT NULL DEFAULT '{}',
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_cache (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    spreadsheet_id TEXT NOT NULL,
    spreadsheet_title TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    synced_at TEXT NOT NULL
);
