-- Local editable "Next Target" chase cards, sealed items, and lots displayed on the Dashboard.
CREATE TABLE IF NOT EXISTS next_targets (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    game TEXT NOT NULL DEFAULT '',
    target_type TEXT NOT NULL DEFAULT 'Single',
    target_price_eur REAL,
    priority TEXT NOT NULL DEFAULT 'Medium',
    link_url TEXT,
    notes TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'hunting',
    created_at TEXT NOT NULL
);
