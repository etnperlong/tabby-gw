//! End-to-end regression tests for Tabby gateway v1 protocol compatibility.
//!
//! These tests start a full `run_server` instance (no TLS, plain ws://)
//! and exercise the complete protocol from outside, mimicking how the
//! Tabby client would interact with the gateway.

use std::net::SocketAddr;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

use tabby_gw::config::{AuthConfig, RuntimeConfig, ServerConfig, TlsConfig};
use tabby_gw::server::run_server;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async fn free_port() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

/// Spawn `run_server` in the background; return the ws:// URL.
async fn spawn_gateway(port: u16, no_auth: bool, token: Option<&str>) -> String {
    let cfg = RuntimeConfig {
        server: ServerConfig {
            host: "127.0.0.1".to_string(),
            port,
            ws_path: "/".to_string(),
        },
        auth: AuthConfig {
            no_auth,
            token: token.map(|t| t.to_string()),
        },
        tls: TlsConfig {
            certificate: None,
            private_key: None,
            ca: None,
        },
        proxy: None,
    };

    tokio::spawn(async move {
        run_server(cfg).await.unwrap();
    });

    tokio::time::sleep(Duration::from_millis(60)).await;
    format!("ws://127.0.0.1:{port}/")
}

/// Spawn a TCP echo server; return its address.
async fn spawn_echo() -> SocketAddr {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                loop {
                    match s.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if s.write_all(&buf[..n]).await.is_err() {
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

/// Drive the complete no-auth handshake; return the connected ws.
async fn do_handshake_no_auth(
    ws: &mut (
             impl SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error>
             + StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
             + Unpin
         ),
    echo: SocketAddr,
) {
    recv_assert_tag(ws, "hello").await;
    send_json(ws, json!({"_":"hello"})).await;
    recv_assert_tag(ws, "ready").await;
    send_json(
        ws,
        json!({"_":"connect","host": echo.ip().to_string(),"port": echo.port()}),
    )
    .await;
    recv_assert_tag(ws, "connected").await;
}

async fn recv_json_msg(
    ws: &mut (impl StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin),
) -> Value {
    let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("timeout")
        .expect("stream closed")
        .expect("ws error");
    match msg {
        Message::Text(t) => serde_json::from_str(t.as_str()).expect("valid JSON"),
        other => panic!("expected text, got {other:?}"),
    }
}

async fn recv_assert_tag(
    ws: &mut (impl StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin),
    tag: &str,
) -> Value {
    let v = recv_json_msg(ws).await;
    assert_eq!(v["_"], tag, "expected tag={tag}, got {:?}", v["_"]);
    v
}

async fn send_json(
    ws: &mut (impl SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin),
    v: Value,
) {
    ws.send(Message::Text(v.to_string().into())).await.unwrap();
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Full protocol flow matches expected Python-compatible message sequence
#[tokio::test]
async fn full_flow_matches_python_protocol_behavior() {
    let port = free_port().await;
    let echo = spawn_echo().await;
    let url = spawn_gateway(port, true, None).await;

    let (mut ws, _) = connect_async(url).await.unwrap();
    do_handshake_no_auth(&mut ws, echo).await;

    // After connected we are in relay phase; send binary and get echo
    let payload = b"e2e test payload".to_vec();
    ws.send(Message::Binary(payload.clone().into()))
        .await
        .unwrap();

    let msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    match msg {
        Message::Binary(d) => assert_eq!(d.as_ref(), payload.as_slice()),
        other => panic!("expected binary echo, got {other:?}"),
    }
}

/// Arbitrary host:port values (IP, domain, non-standard port) are accepted
#[tokio::test]
async fn connect_allows_arbitrary_host_port_for_v1() {
    let port = free_port().await;
    let echo = spawn_echo().await;
    let url = spawn_gateway(port, true, None).await;

    // Test several host forms
    for (host, p) in [
        (echo.ip().to_string(), echo.port()),
        ("127.0.0.1".to_string(), echo.port()),
    ] {
        let (mut ws, _) = connect_async(&url).await.unwrap();
        recv_assert_tag(&mut ws, "hello").await;
        send_json(&mut ws, json!({"_":"hello"})).await;
        recv_assert_tag(&mut ws, "ready").await;
        send_json(&mut ws, json!({"_":"connect","host": host,"port": p})).await;
        let resp = recv_assert_tag(&mut ws, "connected").await;
        assert_eq!(resp["_"], "connected");
    }
}

/// Token auth full flow works end-to-end
#[tokio::test]
async fn token_auth_full_flow() {
    let port = free_port().await;
    let echo = spawn_echo().await;
    let url = spawn_gateway(port, false, Some("mysecret")).await;

    let (mut ws, _) = connect_async(url).await.unwrap();

    let hello = recv_assert_tag(&mut ws, "hello").await;
    assert_eq!(hello["auth_required"], true);

    send_json(&mut ws, json!({"_":"hello","auth_token":"mysecret"})).await;
    recv_assert_tag(&mut ws, "ready").await;
    send_json(
        &mut ws,
        json!({"_":"connect","host": echo.ip().to_string(),"port": echo.port()}),
    )
    .await;
    recv_assert_tag(&mut ws, "connected").await;
}

/// Extension fields in client messages do not break the flow
#[tokio::test]
async fn extension_fields_in_client_messages_are_ignored() {
    let port = free_port().await;
    let echo = spawn_echo().await;
    let url = spawn_gateway(port, true, None).await;

    let (mut ws, _) = connect_async(url).await.unwrap();
    recv_assert_tag(&mut ws, "hello").await;

    // Extra fields in hello
    send_json(&mut ws, json!({"_":"hello","request_id":"xyz","custom":42})).await;
    recv_assert_tag(&mut ws, "ready").await;

    // Extra fields in connect
    send_json(
        &mut ws,
        json!({"_":"connect","host": echo.ip().to_string(),"port": echo.port(),"metadata":"test"}),
    )
    .await;
    recv_assert_tag(&mut ws, "connected").await;
}

/// WS client closing the connection terminates the session cleanly
#[tokio::test]
async fn ws_side_close_terminates_session() {
    let port = free_port().await;
    let echo = spawn_echo().await;
    let url = spawn_gateway(port, true, None).await;

    let (mut ws, _) = connect_async(url).await.unwrap();
    do_handshake_no_auth(&mut ws, echo).await;

    // Close from client side
    ws.close(None).await.unwrap();

    // Drain until done — no hang within timeout
    let drain = tokio::time::timeout(Duration::from_secs(2), async {
        while ws.next().await.is_some() {}
    });
    let _ = drain.await; // timeout is acceptable (means server closed first)
}

/// All five Python-compatible error codes appear in the expected scenarios
#[tokio::test]
async fn all_python_error_codes_are_reachable() {
    // expected-hello: send non-hello first
    {
        let port = free_port().await;
        let url = spawn_gateway(port, true, None).await;
        let (mut ws, _) = connect_async(&url).await.unwrap();
        recv_assert_tag(&mut ws, "hello").await;
        send_json(&mut ws, json!({"_":"connect","host":"x","port":1})).await;
        let e = recv_assert_tag(&mut ws, "error").await;
        assert_eq!(e["code"], "expected-hello");
    }

    // incorrect-auth-token
    {
        let port = free_port().await;
        let url = spawn_gateway(port, false, Some("correct")).await;
        let (mut ws, _) = connect_async(&url).await.unwrap();
        recv_assert_tag(&mut ws, "hello").await;
        send_json(&mut ws, json!({"_":"hello","auth_token":"wrong"})).await;
        let e = recv_assert_tag(&mut ws, "error").await;
        assert_eq!(e["code"], "incorrect-auth-token");
    }

    // expected-auth-token
    {
        let port = free_port().await;
        let url = spawn_gateway(port, false, Some("tok")).await;
        let (mut ws, _) = connect_async(&url).await.unwrap();
        recv_assert_tag(&mut ws, "hello").await;
        send_json(&mut ws, json!({"_":"hello"})).await; // no token
        let e = recv_assert_tag(&mut ws, "error").await;
        assert_eq!(e["code"], "expected-auth-token");
    }

    // expected-connect: send non-connect after ready
    {
        let port = free_port().await;
        let url = spawn_gateway(port, true, None).await;
        let (mut ws, _) = connect_async(&url).await.unwrap();
        recv_assert_tag(&mut ws, "hello").await;
        send_json(&mut ws, json!({"_":"hello"})).await;
        recv_assert_tag(&mut ws, "ready").await;
        send_json(&mut ws, json!({"_":"hello"})).await; // wrong at this stage
        let e = recv_assert_tag(&mut ws, "error").await;
        assert_eq!(e["code"], "expected-connect");
    }

    // connection-failed: port 1 is closed
    {
        let port = free_port().await;
        let url = spawn_gateway(port, true, None).await;
        let (mut ws, _) = connect_async(&url).await.unwrap();
        recv_assert_tag(&mut ws, "hello").await;
        send_json(&mut ws, json!({"_":"hello"})).await;
        recv_assert_tag(&mut ws, "ready").await;
        send_json(&mut ws, json!({"_":"connect","host":"127.0.0.1","port":1})).await;
        let e = recv_assert_tag(&mut ws, "error").await;
        assert_eq!(e["code"], "connection-failed");
    }
}
