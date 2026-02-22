//! WebSocket session state machine.
//!
//! State sequence (per connection):
//! ```text
//! Init → WaitHello → WaitConnect → Relaying → Closed
//! ```
//!
//! Each state corresponds to a specific control message exchange. Any
//! protocol violation results in a Python-compatible `error` message being
//! sent to the client before the connection is closed.

use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use tracing::{debug, warn};

use crate::auth::{AuthMode, verify};
use crate::dialer::connect_target;
use crate::protocol::{
    ClientHello, ConnectRequest, ConnectedMessage, ERR_CONNECTION_FAILED, ERR_EXPECTED_AUTH_TOKEN,
    ERR_EXPECTED_CONNECT, ERR_EXPECTED_HELLO, ERR_INCORRECT_AUTH_TOKEN, ErrorMessage, ReadyMessage,
    ServerHello,
};
use crate::proxy::ProxyConfig;
use crate::relay::relay_bidirectional;

/// Drive a single WebSocket connection through the full Tabby control handshake
/// and then hand off to the relay engine.
///
/// - `auth`: configured authentication mode
/// - `dial_timeout_ms`: TCP connection timeout in milliseconds
///
/// Errors during the control phase are sent as protocol-level `error` messages
/// and the socket is then closed. Errors during relay are silently dropped.
pub async fn handle_ws_session(
    mut ws: WebSocket,
    auth: AuthMode,
    dial_timeout_ms: u64,
    proxy: Option<Arc<ProxyConfig>>,
) {
    let auth_required = !matches!(auth, AuthMode::NoAuth);

    // ── Step 1: send ServerHello ─────────────────────────────────────────────
    let hello_msg = match serde_json::to_string(&ServerHello {
        version: 1,
        auth_required,
        extra: Default::default(),
    }) {
        Ok(text) => text,
        Err(err) => {
            warn!(error = ?err, "failed to serialize ServerHello");
            return;
        }
    };

    if ws.send(Message::Text(hello_msg.into())).await.is_err() {
        return;
    }
    debug!("sent ServerHello (auth_required={auth_required})");

    // ── Step 2: receive ClientHello ──────────────────────────────────────────
    let client_hello = match recv_text(&mut ws).await {
        Some(text) => match serde_json::from_str::<ClientHello>(&text) {
            Ok(m) => m,
            Err(_) => {
                send_error_and_close(&mut ws, ERR_EXPECTED_HELLO, None).await;
                return;
            }
        },
        None => return,
    };

    // Check the "_" tag in extra to detect wrong message type
    if client_hello.extra.get("_").and_then(|v| v.as_str()) != Some("hello") {
        send_error_and_close(&mut ws, ERR_EXPECTED_HELLO, None).await;
        return;
    }

    // ── Step 3: verify auth token ────────────────────────────────────────────
    let provided = client_hello.auth_token.as_deref();
    if auth_required && provided.is_none() {
        send_error_and_close(&mut ws, ERR_EXPECTED_AUTH_TOKEN, None).await;
        return;
    }
    if !verify(&auth, provided) {
        send_error_and_close(&mut ws, ERR_INCORRECT_AUTH_TOKEN, None).await;
        return;
    }

    // ── Step 4: send Ready ───────────────────────────────────────────────────
    let ready_msg = match serde_json::to_string(&ReadyMessage) {
        Ok(text) => text,
        Err(err) => {
            warn!(error = ?err, "failed to serialize Ready message");
            return;
        }
    };
    if ws.send(Message::Text(ready_msg.into())).await.is_err() {
        return;
    }
    debug!("sent Ready");

    // ── Step 5: receive ConnectRequest ───────────────────────────────────────
    let connect_req = match recv_text(&mut ws).await {
        Some(text) => match serde_json::from_str::<ConnectRequest>(&text) {
            Ok(m) => m,
            Err(_) => {
                send_error_and_close(&mut ws, ERR_EXPECTED_CONNECT, None).await;
                return;
            }
        },
        None => return,
    };

    // Verify the message type tag
    if connect_req.extra.get("_").and_then(|v| v.as_str()) != Some("connect") {
        send_error_and_close(&mut ws, ERR_EXPECTED_CONNECT, None).await;
        return;
    }

    debug!(
        "received ConnectRequest host={} port={}",
        connect_req.host, connect_req.port
    );

    // ── Step 6: dial TCP target ──────────────────────────────────────────────
    let tcp = match connect_target(
        &connect_req.host,
        connect_req.port,
        dial_timeout_ms,
        proxy.as_deref(),
    )
    .await
    {
        Ok(stream) => stream,
        Err(e) => {
            warn!("dial failed: {e}");
            send_error_and_close(&mut ws, ERR_CONNECTION_FAILED, Some(e.to_string())).await;
            return;
        }
    };

    // ── Step 7: send Connected ───────────────────────────────────────────────
    let connected_msg = match serde_json::to_string(&ConnectedMessage) {
        Ok(text) => text,
        Err(err) => {
            warn!(error = ?err, "failed to serialize Connected message");
            return;
        }
    };
    if ws.send(Message::Text(connected_msg.into())).await.is_err() {
        return;
    }
    debug!("sent Connected; entering relay phase");

    // ── Step 8: relay ────────────────────────────────────────────────────────
    relay_bidirectional(ws, tcp).await;
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Receive the next text frame from the WebSocket.
/// Returns `None` if the connection was closed or an error occurred.
async fn recv_text(ws: &mut WebSocket) -> Option<String> {
    loop {
        match ws.next().await? {
            Ok(Message::Text(t)) => return Some(t.to_string()),
            Ok(Message::Close(_)) | Err(_) => return None,
            // Skip binary/ping/pong during control phase
            Ok(_) => {}
        }
    }
}

/// Send an `error` message and then close the WebSocket.
async fn send_error_and_close(ws: &mut WebSocket, code: &str, message: Option<String>) {
    let err = ErrorMessage {
        code: code.to_string(),
        message,
        extra: Default::default(),
    };
    if let Ok(text) = serde_json::to_string(&err) {
        let _ = ws.send(Message::Text(text.into())).await;
    }
    let _ = ws.close().await;
}
