//! TCP dialer with configurable connection timeout.
//!
//! Errors are mapped to [`DialError`] which the session layer can translate
//! into the protocol-level `connection-failed` error code.

use std::net::ToSocketAddrs;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::proxy::{ProxyConfig, connect_via_proxy};

/// Errors that can occur when dialling a target.
#[derive(Debug)]
pub enum DialError {
    /// Connection attempt exceeded the configured timeout.
    Timeout,
    /// An OS-level I/O error occurred (e.g. connection refused).
    Io(std::io::Error),
    /// The provided host/port could not be resolved to a socket address.
    Resolve(String),
}

impl std::fmt::Display for DialError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DialError::Timeout => write!(f, "connection timed out"),
            DialError::Io(e) => write!(f, "I/O error: {e}"),
            DialError::Resolve(msg) => write!(f, "address resolution failed: {msg}"),
        }
    }
}

impl std::error::Error for DialError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DialError::Io(e) => Some(e),
            _ => None,
        }
    }
}

/// Connect to `host:port` with a `timeout_ms` millisecond deadline.
///
/// On success returns a connected [`TcpStream`].
/// On failure returns a [`DialError`] that maps to the protocol-level
/// `connection-failed` error code.
pub async fn connect_target(
    host: &str,
    port: u16,
    timeout_ms: u64,
    proxy: Option<&ProxyConfig>,
) -> Result<TcpStream, DialError> {
    if let Some(proxy_cfg) = proxy {
        return connect_via_proxy(proxy_cfg, host, port, timeout_ms).await;
    }

    // Resolve synchronously on the calling thread (acceptable for v1; the
    // lookup is fast for IPs and single-name hosts).
    let addr_str = format!("{host}:{port}");
    let addr = addr_str
        .to_socket_addrs()
        .map_err(|e| DialError::Resolve(e.to_string()))?
        .next()
        .ok_or_else(|| DialError::Resolve(format!("no addresses for {addr_str}")))?;

    let connect_fut = TcpStream::connect(addr);
    match timeout(Duration::from_millis(timeout_ms), connect_fut).await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(e)) => Err(DialError::Io(e)),
        Err(_elapsed) => Err(DialError::Timeout),
    }
}
