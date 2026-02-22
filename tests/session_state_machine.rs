//! Integration tests for the WebSocket session state machine.
//!
//! Each test spins up a minimal axum server using `tabby_gw::session::handle_ws_session`
//! and drives it through the full control handshake via a tokio-tungstenite client.

use std::net::SocketAddr;
use std::time::Duration;

use axum::{Router, extract::WebSocketUpgrade, response::IntoResponse, routing::get};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

use tabby_gw::auth::AuthMode;
use tabby_gw::session::handle_ws_session;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Start a TCP echo server; returns its address.
async fn spawn_echo_server() -> SocketAddr {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                loop {
                    match stream.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if stream.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });
    addr
}

/// Receive the next text (JSON) frame; panic on timeout.
async fn recv_json(
    ws: &mut (impl StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin),
) -> Value {
    let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("timeout waiting for message")
        .expect("stream ended")
        .expect("ws error");

    match msg {
        Message::Text(t) => serde_json::from_str(t.as_str()).expect("valid JSON"),
        other => panic!("expected text/JSON, got {other:?}"),
    }
}

/// Spawn a session server with the given `AuthMode`; returns WS URL.
async fn spawn_session_server(auth: AuthMode) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let app = Router::new().route(
        "/",
        get(move |ws: WebSocketUpgrade| {
            let auth = auth.clone();
            async move {
                ws.on_upgrade(move |socket| async move {
                    handle_ws_session(socket, auth, 2000, None).await;
                })
                .into_response()
            }
        }),
    );

    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    format!("ws://127.0.0.1:{port}/")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Happy path with auth: hello → (client hello with token) → ready → connect → connected
#[tokio::test]
async fn sends_hello_then_ready_then_connected() {
    let echo = spawn_echo_server().await;
    let url = spawn_session_server(AuthMode::Token("tok".to_string())).await;

    let (mut ws, _) = connect_async(url).await.unwrap();

    // 1. Server sends hello
    let hello = recv_json(&mut ws).await;
    assert_eq!(hello["_"], "hello");
    assert_eq!(hello["auth_required"], true);

    // 2. Client sends hello with correct token
    ws.send(Message::Text(
        json!({"_": "hello", "auth_token": "tok"})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();

    // 3. Server sends ready
    let ready = recv_json(&mut ws).await;
    assert_eq!(ready["_"], "ready");

    // 4. Client sends connect
    ws.send(Message::Text(
        json!({"_": "connect", "host": echo.ip().to_string(), "port": echo.port()})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();

    // 5. Server sends connected
    let connected = recv_json(&mut ws).await;
    assert_eq!(connected["_"], "connected");
}

/// no-auth mode: server sends hello with auth_required=false; no token needed
#[tokio::test]
async fn no_auth_skips_token_check() {
    let echo = spawn_echo_server().await;
    let url = spawn_session_server(AuthMode::NoAuth).await;

    let (mut ws, _) = connect_async(url).await.unwrap();

    let hello = recv_json(&mut ws).await;
    assert_eq!(hello["_"], "hello");
    assert_eq!(hello["auth_required"], false);

    // Client hello without token
    ws.send(Message::Text(json!({"_": "hello"}).to_string().into()))
        .await
        .unwrap();

    let ready = recv_json(&mut ws).await;
    assert_eq!(ready["_"], "ready");

    ws.send(Message::Text(
        json!({"_": "connect", "host": echo.ip().to_string(), "port": echo.port()})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();

    let connected = recv_json(&mut ws).await;
    assert_eq!(connected["_"], "connected");
}

/// Wrong token returns expected-auth-token or incorrect-auth-token error code
#[tokio::test]
async fn wrong_token_returns_error_code() {
    let url = spawn_session_server(AuthMode::Token("correct".to_string())).await;

    let (mut ws, _) = connect_async(url).await.unwrap();

    let _hello = recv_json(&mut ws).await;

    // Send wrong token
    ws.send(Message::Text(
        json!({"_": "hello", "auth_token": "wrong"})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();

    let err = recv_json(&mut ws).await;
    assert_eq!(err["_"], "error");
    let code = err["code"].as_str().unwrap();
    assert!(
        code == "incorrect-auth-token" || code == "expected-auth-token",
        "unexpected error code: {code}"
    );
}

/// Sending wrong message type (not hello) returns expected-hello error
#[tokio::test]
async fn returns_expected_hello_error_on_bad_sequence() {
    let url = spawn_session_server(AuthMode::NoAuth).await;

    let (mut ws, _) = connect_async(url).await.unwrap();

    // Server sends hello; ignore it
    let _hello = recv_json(&mut ws).await;

    // Send a connect instead of hello — bad sequence
    ws.send(Message::Text(
        json!({"_": "connect", "host": "127.0.0.1", "port": 22})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();

    let err = recv_json(&mut ws).await;
    assert_eq!(err["_"], "error");
    assert_eq!(err["code"], "expected-hello");
}

/// Connect to a closed port returns connection-failed error
#[tokio::test]
async fn connection_failed_error_on_unreachable_host() {
    let url = spawn_session_server(AuthMode::NoAuth).await;

    let (mut ws, _) = connect_async(url).await.unwrap();

    let _hello = recv_json(&mut ws).await;
    ws.send(Message::Text(json!({"_": "hello"}).to_string().into()))
        .await
        .unwrap();
    let _ready = recv_json(&mut ws).await;

    // Connect to port 1 (closed)
    ws.send(Message::Text(
        json!({"_": "connect", "host": "127.0.0.1", "port": 1})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();

    let err = recv_json(&mut ws).await;
    assert_eq!(err["_"], "error");
    assert_eq!(err["code"], "connection-failed");
}
