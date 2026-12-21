#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use kk_tcg_dashboard::start_embedded_server;
use std::net::TcpStream;
use std::time::Duration;
use tracing::error;
use tracing_subscriber::EnvFilter;

fn main() {
    let _ = dotenvy::dotenv();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,kk_tcg_dashboard=info")),
        )
        .init();

    let host = std::env::var("APP_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("APP_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3000);

    // Start the embedded Archon Axum server on a background Tokio runtime
    let server_host = host.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");
        rt.block_on(async move {
            if let Err(err) = start_embedded_server(&server_host, port, false).await {
                error!(error = %err, "Embedded Archon server exited with error");
            }
        });
    });

    // Wait briefly until the local HTTP server is accepting connections (typically <50ms)
    let addr = format!("{host}:{port}");
    for _ in 0..80 {
        if TcpStream::connect(&addr).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running Archon desktop application");
}
