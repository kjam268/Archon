-- Daily portfolio snapshots recorded automatically to power the Portfolio "Curve" view over time.
CREATE TABLE IF NOT EXISTS portfolio_history (
    snapshot_date TEXT PRIMARY KEY,
    stock_cost_eur REAL NOT NULL,
    stock_market_eur REAL,
    updated_at TEXT NOT NULL
);
