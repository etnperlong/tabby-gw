use tabby_gw::dialer::{DialError, connect_target};

/// Successful connection to a real listener returns a TcpStream
#[tokio::test]
async fn connect_success_returns_stream() {
    use tokio::net::TcpListener;

    // Bind a local echo server on a random port
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    // Accept in the background (just accept, don't read)
    tokio::spawn(async move {
        let _ = listener.accept().await;
    });

    let stream = connect_target(&addr.ip().to_string(), addr.port(), 1000, None)
        .await
        .expect("connection should succeed");

    // Verify we got a valid stream (peer address matches)
    assert_eq!(stream.peer_addr().unwrap(), addr);
}

/// Connection to a port with no listener times out and returns DialError
#[tokio::test]
async fn connect_to_closed_port_returns_error() {
    // Port 1 is typically closed; use a dedicated unreachable address to get
    // a refused-or-timeout error rather than depending on port 1 behaviour.
    // We use a timeout of 50 ms to keep tests fast.
    let result = connect_target("127.0.0.1", 1, 50, None).await;
    assert!(result.is_err(), "expected error connecting to closed port");
}

/// DialError displays a human-readable message
#[test]
fn dial_error_is_displayable() {
    let e = DialError::Timeout;
    let s = e.to_string();
    assert!(!s.is_empty());

    let e2 = DialError::Io(std::io::Error::other("boom"));
    assert!(!e2.to_string().is_empty());
}
