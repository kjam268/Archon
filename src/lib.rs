pub mod dashboard;
pub mod error;
pub mod google_auth;
pub mod google_sheets;
pub mod market_prices;
pub mod models;
pub mod routes;
pub mod spreadsheet_config;
pub mod sync_service;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::path::Path;
use std::str::FromStr;

pub async fn init_db_pool(database_url: &str) -> Result<SqlitePool, sqlx::Error> {
    // Ensure parent directory exists for file-based SQLite databases
    if let Some(path_part) = database_url.strip_prefix("sqlite://") {
        let file_path = path_part.split('?').next().unwrap_or(path_part);
        if !file_path.is_empty() && file_path != ":memory:" {
            if let Some(parent) = Path::new(file_path).parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = std::fs::create_dir_all(parent);
                }
            }
        }
    }

    let options = SqliteConnectOptions::from_str(database_url)?.create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}
