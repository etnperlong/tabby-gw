use serde_json::json;
use tabby_gw::protocol::{
    ClientHello, ConnectRequest, ERR_CONNECTION_FAILED, ERR_EXPECTED_AUTH_TOKEN,
    ERR_EXPECTED_CONNECT, ERR_EXPECTED_HELLO, ERR_INCORRECT_AUTH_TOKEN, ErrorMessage, ServerHello,
};

/// Python-compatible error code strings must remain unchanged
#[test]
fn keeps_python_error_codes() {
    assert_eq!(ERR_EXPECTED_HELLO, "expected-hello");
    assert_eq!(ERR_EXPECTED_AUTH_TOKEN, "expected-auth-token");
    assert_eq!(ERR_INCORRECT_AUTH_TOKEN, "incorrect-auth-token");
    assert_eq!(ERR_EXPECTED_CONNECT, "expected-connect");
    assert_eq!(ERR_CONNECTION_FAILED, "connection-failed");
}

/// ServerHello serialises with "_":"hello"
#[test]
fn server_hello_serialises_correctly() {
    let msg = ServerHello {
        version: 1,
        auth_required: true,
        extra: Default::default(),
    };
    let v = serde_json::to_value(&msg).unwrap();
    assert_eq!(v["_"], "hello");
    assert_eq!(v["version"], 1);
    assert_eq!(v["auth_required"], true);
}

/// ClientHello round-trips with optional auth_token
#[test]
fn client_hello_round_trips() {
    let raw = json!({"_": "hello", "auth_token": "secret123"});
    let msg: ClientHello = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(msg.auth_token.as_deref(), Some("secret123"));

    let no_token = json!({"_": "hello"});
    let msg2: ClientHello = serde_json::from_value(no_token).unwrap();
    assert!(msg2.auth_token.is_none());
}

/// ConnectRequest parses host and port
#[test]
fn parse_connect_message() {
    let raw = json!({"_": "connect", "host": "example.com", "port": 22});
    let msg: ConnectRequest = serde_json::from_value(raw).unwrap();
    assert_eq!(msg.host, "example.com");
    assert_eq!(msg.port, 22u16);
}

/// ConnectRequest allows arbitrary host values (no whitelist)
#[test]
fn connect_allows_arbitrary_host_port() {
    let raw = json!({"_": "connect", "host": "10.0.0.1", "port": 2222});
    let msg: ConnectRequest = serde_json::from_value(raw).unwrap();
    assert_eq!(msg.host, "10.0.0.1");
    assert_eq!(msg.port, 2222u16);
}

/// Extension fields are preserved (not rejected)
#[test]
fn extension_fields_are_preserved() {
    let raw = json!({"_": "hello", "auth_token": "t", "request_id": "abc", "custom": 42});
    let msg: ClientHello = serde_json::from_value(raw).unwrap();
    assert_eq!(
        msg.extra
            .get("request_id")
            .and_then(|v: &serde_json::Value| v.as_str()),
        Some("abc")
    );
}

/// ErrorMessage serialises correctly
#[test]
fn error_message_serialises_with_code() {
    let msg = ErrorMessage {
        code: ERR_CONNECTION_FAILED.to_string(),
        message: Some("dial timeout".to_string()),
        extra: Default::default(),
    };
    let v = serde_json::to_value(&msg).unwrap();
    assert_eq!(v["_"], "error");
    assert_eq!(v["code"], "connection-failed");
    assert_eq!(v["message"], "dial timeout");
}
