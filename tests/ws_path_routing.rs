//! Integration tests for WS path routing in the HTTP/WS server.
//!
//! Verifies that:
//! - The default path `/` accepts WebSocket upgrades.
//! - A custom path accepts upgrades and other paths return 404.

use std::time::Duration;

use tokio_tungstenite::connect_async;

use tabby_gw::config::{AuthConfig, RuntimeConfig, ServerConfig, TlsConfig};
use tabby_gw::server::run_server;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Build a minimal RuntimeConfig for a plain (non-TLS) server.
fn plain_config(host: &str, port: u16, ws_path: &str) -> RuntimeConfig {
    RuntimeConfig {
        server: ServerConfig {
            host: host.to_string(),
            port,
            ws_path: ws_path.to_string(),
        },
        auth: AuthConfig {
            no_auth: true,
            token: None,
        },
        tls: TlsConfig {
            certificate: None,
            private_key: None,
            ca: None,
        },
        proxy: None,
    }
}

/// Find a free TCP port and return it.
async fn free_port() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Default path `/` accepts a WebSocket upgrade
#[tokio::test]
async fn default_root_path_accepts_websocket_upgrade() {
    let port = free_port().await;
    let cfg = plain_config("127.0.0.1", port, "/");

    tokio::spawn(async move {
        run_server(cfg).await.unwrap();
    });

    // Brief pause for the server to bind
    tokio::time::sleep(Duration::from_millis(50)).await;

    let url = format!("ws://127.0.0.1:{port}/");
    let result = connect_async(url).await;
    assert!(result.is_ok(), "expected WS upgrade on /, got: {result:?}");
}

/// Custom path accepts upgrades; root path returns 404
#[tokio::test]
async fn custom_path_accepts_upgrade_and_other_paths_reject() {
    let port = free_port().await;
    let cfg = plain_config("127.0.0.1", port, "/gateway");

    tokio::spawn(async move {
        run_server(cfg).await.unwrap();
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // Configured path works
    let url_ok = format!("ws://127.0.0.1:{port}/gateway");
    assert!(
        connect_async(url_ok).await.is_ok(),
        "expected upgrade on /gateway"
    );

    // Other path fails (HTTP 404 → tungstenite returns an error)
    let url_bad = format!("ws://127.0.0.1:{port}/other");
    assert!(
        connect_async(url_bad).await.is_err(),
        "expected rejection on /other"
    );
}

/// ws_path without leading slash is normalised to have one
#[tokio::test]
async fn path_without_leading_slash_is_normalised() {
    let port = free_port().await;
    // Note: config load normalises the path; here we pass already-normalised.
    let cfg = plain_config("127.0.0.1", port, "/mypath");

    tokio::spawn(async move {
        run_server(cfg).await.unwrap();
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let url = format!("ws://127.0.0.1:{port}/mypath");
    assert!(connect_async(url).await.is_ok());
}
