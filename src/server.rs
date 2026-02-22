//! HTTP/WebSocket server entry point.
//!
//! Builds an axum `Router` with a single WebSocket route at the configured
//! path, then binds a TCP listener (plain or TLS) and starts serving.

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::anyhow;
use axum::{Router, extract::WebSocketUpgrade, response::IntoResponse, routing::get};
use tracing::info;

use crate::auth::AuthMode;
use crate::config::RuntimeConfig;
use crate::proxy::ProxyConfig;
use crate::session::handle_ws_session;
use crate::tls::build_rustls_config;

/// Start the gateway server and serve requests until the process exits.
///
/// Uses `axum-server` for plain TCP.  TLS is handled in Task 9 via
/// `crate::tls`; this function delegates to `run_tls_server` when TLS
/// config is present (wired in Task 9).
pub async fn run_server(cfg: RuntimeConfig) -> anyhow::Result<()> {
    let addr: SocketAddr = format!("{}:{}", cfg.server.host, cfg.server.port).parse()?;

    let auth_mode = build_auth_mode(&cfg)?;
    let ws_path = cfg.server.ws_path.clone();
    let proxy = cfg.proxy.map(Arc::new);

    // Log startup info (but never log the token value)
    if cfg.auth.no_auth {
        tracing::warn!(
            "INSECURE: authentication disabled (--no-auth). \
             Only use in trusted networks."
        );
    }
    info!(%addr, ws_path, "starting gateway");

    let app = build_router(ws_path, auth_mode, proxy);
    let tls_cfg = build_rustls_config(&cfg.tls).await?;

    match tls_cfg {
        None => {
            // Plain HTTP
            axum_server::bind(addr)
                .serve(app.into_make_service())
                .await?;
        }
        Some(rustls_cfg) => {
            // TLS / mTLS
            axum_server::bind_rustls(addr, rustls_cfg)
                .serve(app.into_make_service())
                .await?;
        }
    }

    Ok(())
}

/// Build the axum router for the given WS path and auth mode.
pub fn build_router(
    ws_path: String,
    auth_mode: AuthMode,
    proxy: Option<Arc<ProxyConfig>>,
) -> Router {
    let auth = Arc::new(auth_mode);

    Router::new().route(
        &ws_path,
        get(move |ws: WebSocketUpgrade| {
            let auth = Arc::clone(&auth);
            let proxy = proxy.clone();
            async move {
                ws.on_upgrade(move |socket| async move {
                    handle_ws_session(socket, (*auth).clone(), 5000, proxy).await;
                })
                .into_response()
            }
        }),
    )
}

fn build_auth_mode(cfg: &RuntimeConfig) -> anyhow::Result<AuthMode> {
    if cfg.auth.no_auth {
        Ok(AuthMode::NoAuth)
    } else if let Some(token) = &cfg.auth.token {
        Ok(AuthMode::Token(token.clone()))
    } else {
        Err(anyhow!("token must be set when no_auth=false"))
    }
}
