//! Bidirectional relay between an axum WebSocket and a TCP stream.
//!
//! Only binary WebSocket frames are forwarded during the relay phase.
//! Text frames (used during the control handshake) are not expected here
//! and are silently discarded.
//!
//! Shutdown semantics: when either side closes (EOF, error, or WS close
//! frame), the relay task signals the other direction to stop and both
//! halves are cleaned up.

use axum::extract::ws::{Message, WebSocket};
use futures_util::{
    SinkExt, StreamExt,
    future::{Either, select},
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// Result of a completed relay session.
#[derive(Debug)]
pub enum RelayResult {
    /// The WebSocket client closed the connection.
    WsClosed,
    /// The TCP target closed the connection.
    TcpClosed,
}

/// Relay binary data bidirectionally between `ws` and `tcp`.
///
/// Spawns two sub-tasks:
/// - A: drains binary WS frames → TCP write
/// - B: reads TCP bytes → WS binary frames
///
/// When either side terminates the other is cancelled via a oneshot channel.
const PEER_SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(50);

pub async fn relay_bidirectional(ws: WebSocket, tcp: TcpStream) -> RelayResult {
    let (mut ws_tx, mut ws_rx) = ws.split();
    let (mut tcp_rx, mut tcp_tx) = tcp.into_split();

    // Each direction gets a cancel token notified when the other side ends.
    let (ws_done_tx, ws_done_rx) = oneshot::channel::<()>();
    let (tcp_done_tx, tcp_done_rx) = oneshot::channel::<()>();

    // Task A: WS → TCP
    let task_a = tokio::spawn(async move {
        tokio::pin!(tcp_done_rx);
        loop {
            tokio::select! {
                biased;
                _ = &mut tcp_done_rx => break,
                msg = ws_rx.next() => {
                    match msg {
                        Some(Ok(Message::Binary(data))) => {
                            if tcp_tx.write_all(&data).await.is_err() {
                                break;
                            }
                        }
                        // Close frame or end of stream
                        None | Some(Ok(Message::Close(_))) => break,
                        // Skip text/ping/pong frames in relay phase
                        Some(Ok(_)) => {}
                        Some(Err(_)) => break,
                    }
                }
            }
        }
        let _ = ws_done_tx.send(());
    });

    // Task B: TCP → WS
    let task_b = tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        tokio::pin!(ws_done_rx);
        loop {
            tokio::select! {
                biased;
                _ = &mut ws_done_rx => break,
                result = tcp_rx.read(&mut buf) => {
                    match result {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let data = buf[..n].to_vec();
                            if ws_tx
                                .send(Message::Binary(data.into()))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            }
        }
        let _ = tcp_done_tx.send(());
    });

    let (result, peer) = match select(task_a, task_b).await {
        Either::Left((_, pending_b)) => (RelayResult::WsClosed, pending_b),
        Either::Right((_, pending_a)) => (RelayResult::TcpClosed, pending_a),
    };

    wait_for_peer(peer).await;
    result
}

async fn wait_for_peer(peer: JoinHandle<()>) {
    if !peer.is_finished() {
        tokio::time::sleep(PEER_SHUTDOWN_TIMEOUT).await;
    }

    if !peer.is_finished() {
        peer.abort();
    }

    let _ = peer.await;
}
