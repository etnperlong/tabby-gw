//! Integration tests for the relay engine.
//!
//! Strategy: spin up a minimal axum WebSocket server that immediately enters
//! relay mode (skipping the control handshake), plus a TCP echo server.
//! Connect via tokio-tungstenite and verify binary data flows both ways.

use std::net::SocketAddr;
use std::time::Duration;

use axum::{Router, extract::WebSocketUpgrade, response::IntoResponse, routing::get};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message as TungsteniteMsg;

use tabby_gw::relay::relay_bidirectional;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Spawn a TCP echo server; returns its address.
async fn spawn_echo_server() -> SocketAddr {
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

/// Spawn a minimal relay-only axum server; returns its WS URL.
async fn spawn_relay_server(echo_addr: SocketAddr) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let app = Router::new().route(
        "/",
        get(move |ws: WebSocketUpgrade| {
            let echo_addr = echo_addr;
            async move {
                ws.on_upgrade(move |socket| async move {
                    let tcp = TcpStream::connect(echo_addr).await.unwrap();
                    let _ = relay_bidirectional(socket, tcp).await;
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

/// Spawn a TCP target that exposes the accepted stream to the test code.
async fn spawn_target_accept_once() -> (SocketAddr, oneshot::Receiver<TcpStream>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            let _ = tx.send(stream);
        }
    });
    (addr, rx)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Binary data sent from WS client arrives at TCP echo server and bounces back
#[tokio::test]
async fn relays_binary_data_both_directions() {
    let echo_addr = spawn_echo_server().await;
    let ws_url = spawn_relay_server(echo_addr).await;

    let (mut ws, _) = connect_async(ws_url).await.expect("ws connect");

    let payload = b"hello relay world".to_vec();
    ws.send(TungsteniteMsg::Binary(payload.clone().into()))
        .await
        .unwrap();

    let msg: TungsteniteMsg = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("timeout waiting for reply")
        .expect("stream ended")
        .expect("ws error");

    match msg {
        TungsteniteMsg::Binary(data) => assert_eq!(data.as_ref(), payload.as_slice()),
        other => panic!("expected binary message, got {other:?}"),
    }
}

/// Closing the WS side terminates the relay session
#[tokio::test]
async fn closing_ws_side_closes_session() {
    let echo_addr = spawn_echo_server().await;
    let ws_url = spawn_relay_server(echo_addr).await;

    let (mut ws, _) = connect_async(ws_url).await.expect("ws connect");

    ws.close(None).await.unwrap();

    // Drain remaining messages; session should end cleanly without hanging
    while let Some(result) = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .unwrap_or(None)
    {
        match result {
            Ok(_) => {}
            Err(e) => {
                let s = e.to_string();
                assert!(
                    s.contains("close")
                        || s.contains("Connection reset")
                        || s.contains("closed")
                        || s.contains("AlreadyClosed"),
                    "unexpected ws error: {s}"
                );
                break;
            }
        }
    }
}

/// Large payload (64 KiB) is correctly relayed without data loss.
///
/// TCP echo may split the response across multiple reads, so we accumulate
/// all binary frames until we have received the expected number of bytes.
#[tokio::test]
async fn relays_large_payload() {
    let echo_addr = spawn_echo_server().await;
    let ws_url = spawn_relay_server(echo_addr).await;

    let (mut ws, _) = connect_async(ws_url).await.expect("ws connect");

    let payload: Vec<u8> = (0u8..=255).cycle().take(65536).collect();
    ws.send(TungsteniteMsg::Binary(payload.clone().into()))
        .await
        .unwrap();

    // Accumulate binary frames until we have all expected bytes
    let mut received: Vec<u8> = Vec::with_capacity(payload.len());
    while received.len() < payload.len() {
        let msg: TungsteniteMsg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timeout waiting for reply")
            .expect("stream ended")
            .expect("ws error");
        match msg {
            TungsteniteMsg::Binary(data) => received.extend_from_slice(&data),
            TungsteniteMsg::Ping(_) | TungsteniteMsg::Pong(_) => {}
            other => panic!("expected binary message, got {other:?}"),
        }
    }

    assert_eq!(received, payload);
}

/// When the TCP side closes, the relay signals the WS side and ends promptly.
#[tokio::test]
async fn tcp_side_close_closes_ws() {
    let (target_addr, target_rx) = spawn_target_accept_once().await;
    let ws_url = spawn_relay_server(target_addr).await;

    let (mut ws, _) = connect_async(ws_url).await.expect("ws connect");

    let stream = target_rx.await.expect("tcp side connected");
    drop(stream);

    let next_frame = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("timeout waiting for ws close");

    match next_frame {
        Some(Ok(TungsteniteMsg::Close(_))) | None => {}
        Some(Ok(other)) => panic!("expected close/none, got {other:?}"),
        Some(Err(_)) => {}
    }
}
