//! Proxy support for outbound TCP connections.
//!
//! Supports SOCKS5 and HTTP CONNECT proxies with optional authentication.
//! Proxy failures are mapped to [`crate::dialer::DialError`] so the session
//! layer continues to emit the protocol-level `connection-failed` error code.

use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_socks::tcp::Socks5Stream;

use crate::dialer::DialError;

/// Parsed proxy configuration.
#[derive(Debug, Clone)]
pub enum ProxyConfig {
    Socks5 {
        host: String,
        port: u16,
        credentials: Option<(String, String)>,
    },
    HttpConnect {
        host: String,
        port: u16,
        credentials: Option<(String, String)>,
    },
}

/// Parse a proxy URL of the form `scheme://[user:pass@]host:port`.
///
/// Supported schemes: `socks5`, `http`.
/// Returns an error if the scheme is unknown, the host is missing, or the
/// port is missing or non-numeric.
pub fn parse_proxy_url(url: &str) -> anyhow::Result<ProxyConfig> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| anyhow::anyhow!("proxy URL must contain '://'"))?;

    let (credentials, hostport) = if let Some((userinfo, hp)) = rest.split_once('@') {
        let (user, pass) = userinfo
            .split_once(':')
            .ok_or_else(|| anyhow::anyhow!("proxy credentials must be 'user:pass'"))?;
        (Some((user.to_string(), pass.to_string())), hp)
    } else {
        (None, rest)
    };

    let (host, port_str) = hostport
        .rsplit_once(':')
        .ok_or_else(|| anyhow::anyhow!("proxy URL must include a port (host:port)"))?;

    if host.is_empty() {
        anyhow::bail!("proxy URL missing host");
    }

    let port: u16 = port_str
        .parse()
        .map_err(|_| anyhow::anyhow!("proxy port is not a valid number: {port_str}"))?;

    match scheme {
        "socks5" => Ok(ProxyConfig::Socks5 {
            host: host.to_string(),
            port,
            credentials,
        }),
        "http" => Ok(ProxyConfig::HttpConnect {
            host: host.to_string(),
            port,
            credentials,
        }),
        other => anyhow::bail!("unsupported proxy scheme '{other}'; use 'socks5' or 'http'"),
    }
}

/// Connect to `target_host:target_port` through the given proxy.
///
/// The `timeout_ms` budget covers the TCP connection to the proxy server
/// *and* the proxy handshake. Returns a [`TcpStream`] whose handshake
/// with the proxy is already complete; the caller can immediately write
/// application data.
pub async fn connect_via_proxy(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
    timeout_ms: u64,
) -> Result<TcpStream, DialError> {
    let deadline = Duration::from_millis(timeout_ms);

    match proxy {
        ProxyConfig::Socks5 {
            host,
            port,
            credentials,
        } => {
            let proxy_addr = format!("{host}:{port}");
            let target = (target_host, target_port);

            match credentials {
                None => match timeout(deadline, Socks5Stream::connect(proxy_addr.as_str(), target))
                    .await
                {
                    Ok(Ok(stream)) => Ok(stream.into_inner()),
                    Ok(Err(e)) => Err(DialError::Io(std::io::Error::other(e.to_string()))),
                    Err(_) => Err(DialError::Timeout),
                },
                Some((user, pass)) => {
                    match timeout(
                        deadline,
                        Socks5Stream::connect_with_password(
                            proxy_addr.as_str(),
                            target,
                            user.as_str(),
                            pass.as_str(),
                        ),
                    )
                    .await
                    {
                        Ok(Ok(stream)) => Ok(stream.into_inner()),
                        Ok(Err(e)) => Err(DialError::Io(std::io::Error::other(e.to_string()))),
                        Err(_) => Err(DialError::Timeout),
                    }
                }
            }
        }
        ProxyConfig::HttpConnect {
            host,
            port,
            credentials,
        } => {
            let proxy_addr = format!("{host}:{port}");
            let connect_fut = TcpStream::connect(proxy_addr.as_str());
            let mut stream = match timeout(deadline, connect_fut).await {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => return Err(DialError::Io(e)),
                Err(_) => return Err(DialError::Timeout),
            };

            let auth_header = match credentials {
                Some((user, pass)) => {
                    let encoded = base64_encode(format!("{user}:{pass}").as_bytes());
                    format!("Proxy-Authorization: Basic {encoded}\r\n")
                }
                None => String::new(),
            };

            let request = format!(
                "CONNECT {target_host}:{target_port} HTTP/1.1\r\nHost: {target_host}:{target_port}\r\n{auth_header}\r\n"
            );

            let handshake = async {
                stream.write_all(request.as_bytes()).await?;

                let mut reader = BufReader::new(&mut stream);
                let mut status_line = String::new();
                reader.read_line(&mut status_line).await?;
                if !status_line.contains("200") {
                    return Err(std::io::Error::other(format!(
                        "HTTP CONNECT rejected: {status_line}"
                    )));
                }

                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).await?;
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                }

                Ok::<(), std::io::Error>(())
            };

            match timeout(deadline, handshake).await {
                Ok(Ok(())) => Ok(stream),
                Ok(Err(e)) => Err(DialError::Io(e)),
                Err(_) => Err(DialError::Timeout),
            }
        }
    }
}

/// Minimal base64 encoder (RFC 4648) for Proxy-Authorization headers.
/// Only used for HTTP CONNECT credential encoding, so no external crate needed.
fn base64_encode(input: &[u8]) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();

    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        let n = (b0 << 16) | (b1 << 8) | b2;

        out.push(CHARS[(n >> 18) & 63] as char);
        out.push(CHARS[(n >> 12) & 63] as char);
        out.push(if chunk.len() > 1 {
            CHARS[(n >> 6) & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            CHARS[n & 63] as char
        } else {
            '='
        });
    }

    out
}
