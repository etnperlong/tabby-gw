//! Tests for proxy URL parsing and proxy-assisted dialing.

use tabby_gw::proxy::{ProxyConfig, parse_proxy_url};

// ── parse_proxy_url ──────────────────────────────────────────────────────────

#[test]
fn parse_socks5_no_auth() {
    let cfg = parse_proxy_url("socks5://127.0.0.1:1080").unwrap();
    match cfg {
        ProxyConfig::Socks5 {
            host,
            port,
            credentials,
        } => {
            assert_eq!(host, "127.0.0.1");
            assert_eq!(port, 1080);
            assert!(credentials.is_none());
        }
        _ => panic!("expected Socks5"),
    }
}

#[test]
fn parse_socks5_with_auth() {
    let cfg = parse_proxy_url("socks5://alice:secret@proxy.local:1080").unwrap();
    match cfg {
        ProxyConfig::Socks5 {
            host,
            port,
            credentials,
        } => {
            assert_eq!(host, "proxy.local");
            assert_eq!(port, 1080);
            assert_eq!(credentials, Some(("alice".into(), "secret".into())));
        }
        _ => panic!("expected Socks5"),
    }
}

#[test]
fn parse_http_no_auth() {
    let cfg = parse_proxy_url("http://proxy.corp.com:3128").unwrap();
    match cfg {
        ProxyConfig::HttpConnect {
            host,
            port,
            credentials,
        } => {
            assert_eq!(host, "proxy.corp.com");
            assert_eq!(port, 3128);
            assert!(credentials.is_none());
        }
        _ => panic!("expected HttpConnect"),
    }
}

#[test]
fn parse_http_with_auth() {
    let cfg = parse_proxy_url("http://bob:pass@10.0.0.1:8080").unwrap();
    match cfg {
        ProxyConfig::HttpConnect {
            host,
            port,
            credentials,
        } => {
            assert_eq!(host, "10.0.0.1");
            assert_eq!(port, 8080);
            assert_eq!(credentials, Some(("bob".into(), "pass".into())));
        }
        _ => panic!("expected HttpConnect"),
    }
}

#[test]
fn parse_unknown_scheme_fails() {
    assert!(parse_proxy_url("ftp://proxy:21").is_err());
}

#[test]
fn parse_missing_port_fails() {
    assert!(parse_proxy_url("socks5://proxy.local").is_err());
}

#[test]
fn parse_non_numeric_port_fails() {
    assert!(parse_proxy_url("socks5://proxy.local:abc").is_err());
}

// ── SOCKS5 integration ───────────────────────────────────────────────────────

use std::net::SocketAddr;

use tabby_gw::proxy::connect_via_proxy;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Spawn a minimal echo TCP server, return its address.
async fn spawn_echo_server() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = vec![0u8; 1024];
            loop {
                match sock.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if sock.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
    });
    addr
}

/// Spawn a SOCKS5 server (no-auth) that connects to a real TCP target.
/// Returns the proxy's listening address.
async fn spawn_socks5_no_auth_proxy() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut header = [0u8; 2];
                sock.read_exact(&mut header).await.ok()?;
                let nmethods = header[1] as usize;
                let mut methods = vec![0u8; nmethods];
                sock.read_exact(&mut methods).await.ok()?;
                sock.write_all(&[0x05, 0x00]).await.ok()?;

                let mut req = [0u8; 4];
                sock.read_exact(&mut req).await.ok()?;

                let (target_host, target_port) = match req[3] {
                    0x01 => {
                        let mut ip = [0u8; 4];
                        sock.read_exact(&mut ip).await.ok()?;
                        let mut port = [0u8; 2];
                        sock.read_exact(&mut port).await.ok()?;
                        (
                            format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]),
                            u16::from_be_bytes(port),
                        )
                    }
                    0x03 => {
                        let mut len = [0u8; 1];
                        sock.read_exact(&mut len).await.ok()?;
                        let mut domain = vec![0u8; len[0] as usize];
                        sock.read_exact(&mut domain).await.ok()?;
                        let mut port = [0u8; 2];
                        sock.read_exact(&mut port).await.ok()?;
                        (String::from_utf8(domain).ok()?, u16::from_be_bytes(port))
                    }
                    _ => return None,
                };

                use tokio::net::TcpStream;

                let mut target = TcpStream::connect(format!("{target_host}:{target_port}"))
                    .await
                    .ok()?;

                sock.write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                    .await
                    .ok()?;

                tokio::io::copy_bidirectional(&mut sock, &mut target)
                    .await
                    .ok()?;
                Some(())
            });
        }
    });
    addr
}

#[tokio::test]
async fn socks5_no_auth_connect_and_echo() {
    let echo_addr = spawn_echo_server().await;
    let proxy_addr = spawn_socks5_no_auth_proxy().await;

    let proxy_cfg = ProxyConfig::Socks5 {
        host: proxy_addr.ip().to_string(),
        port: proxy_addr.port(),
        credentials: None,
    };

    let mut stream = connect_via_proxy(
        &proxy_cfg,
        &echo_addr.ip().to_string(),
        echo_addr.port(),
        3000,
    )
    .await
    .expect("SOCKS5 connect failed");

    stream.write_all(b"hello").await.unwrap();
    let mut buf = [0u8; 5];
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"hello");
}

// ── HTTP CONNECT integration ─────────────────────────────────────────────────

/// Spawn a minimal HTTP CONNECT proxy server (no auth).
async fn spawn_http_connect_proxy() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut reader = BufReader::new(&mut sock);

                let mut request_line = String::new();
                reader.read_line(&mut request_line).await.ok()?;

                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).await.ok()?;
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                }

                let parts: Vec<&str> = request_line.split_whitespace().collect();
                if parts.len() < 2 || parts[0] != "CONNECT" {
                    return None;
                }

                let target_addr = parts[1];
                let mut target = tokio::net::TcpStream::connect(target_addr).await.ok()?;
                drop(reader);

                sock.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .await
                    .ok()?;
                tokio::io::copy_bidirectional(&mut sock, &mut target)
                    .await
                    .ok()?;
                Some(())
            });
        }
    });
    addr
}

#[tokio::test]
async fn http_connect_no_auth_connect_and_echo() {
    let echo_addr = spawn_echo_server().await;
    let proxy_addr = spawn_http_connect_proxy().await;

    let proxy_cfg = ProxyConfig::HttpConnect {
        host: proxy_addr.ip().to_string(),
        port: proxy_addr.port(),
        credentials: None,
    };

    let mut stream = connect_via_proxy(
        &proxy_cfg,
        &echo_addr.ip().to_string(),
        echo_addr.port(),
        3000,
    )
    .await
    .expect("HTTP CONNECT failed");

    stream.write_all(b"world").await.unwrap();
    let mut buf = [0u8; 5];
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"world");
}
