-- Local cache for online TCG market prices (One Piece, Lorcana, DBZ Fusion World, Riftbound)
-- and local item-to-product links for Historique 2026.
-- Google Sheets remains strictly read-only and is never modified.

CREATE TABLE IF NOT EXISTS market_catalog (
    product_id INTEGER PRIMARY KEY,
    category_id INTEGER NOT NULL,
    game_name TEXT NOT NULL,
    group_id INTEGER NOT NULL,
    group_name TEXT NOT NULL,
    name TEXT NOT NULL,
    clean_name TEXT NOT NULL,
    image_url TEXT,
    product_url TEXT,
    sub_type TEXT NOT NULL DEFAULT 'Normal',
    market_price_usd REAL,
    low_price_usd REAL,
    mid_price_usd REAL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_market_catalog_cat ON market_catalog(category_id);
CREATE INDEX IF NOT EXISTS idx_market_catalog_clean ON market_catalog(clean_name);

CREATE TABLE IF NOT EXISTS market_fx (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    usd_to_eur REAL NOT NULL,
    source TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS market_sync_meta (
    category_id INTEGER PRIMARY KEY,
    game_name TEXT NOT NULL,
    product_count INTEGER NOT NULL,
    synced_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS stock_price_links (
    item_key TEXT PRIMARY KEY,
    item_label TEXT NOT NULL,
    product_id INTEGER NOT NULL,
    updated_at TEXT NOT NULL
);
