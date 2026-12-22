-- Local manual unit market price overrides (EUR) for Stock items edited from the Dashboard.
CREATE TABLE IF NOT EXISTS manual_market_prices (
    item_key TEXT PRIMARY KEY,
    unit_price_eur REAL NOT NULL,
    updated_at TEXT NOT NULL
);
