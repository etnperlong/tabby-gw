//! Integration tests for TLS configuration.
//!
//! Tests cover:
//! - `build_rustls_config` returns `None` for plain mode
//! - `build_rustls_config` returns `Some` when cert+key are provided
//! - `build_rustls_config` returns an error when only cert or only key is provided
//! - A TLS server actually accepts WSS connections
//! - mTLS: client without cert is rejected when CA is configured

use std::path::PathBuf;
use std::time::Duration;

use tabby_gw::config::{AuthConfig, RuntimeConfig, ServerConfig, TlsConfig};
use tabby_gw::tls::build_rustls_config;

fn cert_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/certs")
        .join(name)
}

// ---------------------------------------------------------------------------
// Unit-level tests for build_rustls_config
// ---------------------------------------------------------------------------

/// No cert/key → plain mode (None returned)
#[tokio::test]
async fn no_tls_config_returns_none() {
    let cfg = tls_cfg(None, None, None);
    let result = build_rustls_config(&cfg.tls).await;
    assert!(result.is_ok());
    assert!(result.unwrap().is_none());
}

/// cert+key → TLS enabled (Some returned)
#[tokio::test]
async fn tls_with_cert_and_key_returns_some() {
    let cfg = tls_cfg(
        Some(cert_path("server.crt")),
        Some(cert_path("server.key")),
        None,
    );
    let result = build_rustls_config(&cfg.tls).await;
    assert!(result.is_ok(), "expected Ok, got: {result:?}");
    assert!(result.unwrap().is_some());
}

/// cert only (no key) → startup error
#[tokio::test]
async fn cert_without_key_is_error() {
    let cfg = tls_cfg(Some(cert_path("server.crt")), None, None);
    assert!(build_rustls_config(&cfg.tls).await.is_err());
}

/// key only (no cert) → startup error
#[tokio::test]
async fn key_without_cert_is_error() {
    let cfg = tls_cfg(None, Some(cert_path("server.key")), None);
    assert!(build_rustls_config(&cfg.tls).await.is_err());
}

/// cert+key+CA → mTLS mode (Some returned without error)
#[tokio::test]
async fn mtls_config_builds_successfully() {
    let cfg = tls_cfg(
        Some(cert_path("server.crt")),
        Some(cert_path("server.key")),
        Some(cert_path("ca.crt")),
    );
    let result = build_rustls_config(&cfg.tls).await;
    assert!(result.is_ok(), "mTLS config should build: {result:?}");
    assert!(result.unwrap().is_some());
}

// ---------------------------------------------------------------------------
// Integration: TLS server actually accepts WSS connection
// ---------------------------------------------------------------------------

/// A WSS server built from cert+key accepts a native-TLS client connection
#[tokio::test]
async fn tls_server_accepts_wss_connection() {
    use tabby_gw::auth::AuthMode;
    use tabby_gw::server::build_router;

    let cfg = full_cfg(
        "127.0.0.1",
        0,
        "/",
        Some(cert_path("server.crt")),
        Some(cert_path("server.key")),
        None,
    );

    let rustls_cfg = build_rustls_config(&cfg.tls).await.unwrap().unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = build_router("/".to_string(), AuthMode::NoAuth, None);

    tokio::spawn(async move {
        axum_server::from_tcp_rustls(listener.into_std().unwrap(), rustls_cfg)
            .serve(app.into_make_service())
            .await
            .unwrap();
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // Connect with native-tls (accepts self-signed in test env)
    let url = format!("wss://127.0.0.1:{port}/");
    let connector = tokio_tungstenite::Connector::NativeTls(
        native_tls::TlsConnector::builder()
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap(),
    );
    let result =
        tokio_tungstenite::connect_async_tls_with_config(url, None, false, Some(connector)).await;
    assert!(result.is_ok(), "WSS connection should succeed: {result:?}");
}

/// mTLS server should reject clients that don't present a certificate.
#[tokio::test]
async fn mtls_rejects_client_without_cert() {
    use tabby_gw::auth::AuthMode;
    use tabby_gw::server::build_router;

    let cfg = full_cfg(
        "127.0.0.1",
        0,
        "/",
        Some(cert_path("server.crt")),
        Some(cert_path("server.key")),
        Some(cert_path("ca.crt")),
    );

    let rustls_cfg = build_rustls_config(&cfg.tls).await.unwrap().unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = build_router("/".to_string(), AuthMode::NoAuth, None);

    tokio::spawn(async move {
        axum_server::from_tcp_rustls(listener.into_std().unwrap(), rustls_cfg)
            .serve(app.into_make_service())
            .await
            .unwrap();
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let url = format!("wss://127.0.0.1:{port}/");
    let connector = tokio_tungstenite::Connector::NativeTls(
        native_tls::TlsConnector::builder()
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap(),
    );

    let result =
        tokio_tungstenite::connect_async_tls_with_config(url, None, false, Some(connector)).await;

    assert!(
        result.is_err(),
        "mTLS connection without client certificate should fail: {result:?}"
    );
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn tls_cfg(
    certificate: Option<PathBuf>,
    private_key: Option<PathBuf>,
    ca: Option<PathBuf>,
) -> RuntimeConfig {
    RuntimeConfig {
        server: ServerConfig {
            host: "127.0.0.1".to_string(),
            port: 0,
            ws_path: "/".to_string(),
        },
        auth: AuthConfig {
            no_auth: true,
            token: None,
        },
        tls: TlsConfig {
            certificate,
            private_key,
            ca,
        },
        proxy: None,
    }
}

fn full_cfg(
    host: &str,
    port: u16,
    ws_path: &str,
    certificate: Option<PathBuf>,
    private_key: Option<PathBuf>,
    ca: Option<PathBuf>,
) -> RuntimeConfig {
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
            certificate,
            private_key,
            ca,
        },
        proxy: None,
    }
}
