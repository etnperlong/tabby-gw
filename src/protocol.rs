//! Control message types for the Tabby WebSocket↔TCP gateway protocol.
//!
//! All message types use `{"_": "<type>"}` as a discriminant tag, matching the
//! Python reference implementation. Extension fields are captured in `extra`.

use std::collections::HashMap;

use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

// ---------------------------------------------------------------------------
// Python-compatible error codes (must never be renamed)
// ---------------------------------------------------------------------------

pub const ERR_EXPECTED_HELLO: &str = "expected-hello";
pub const ERR_EXPECTED_AUTH_TOKEN: &str = "expected-auth-token";
pub const ERR_INCORRECT_AUTH_TOKEN: &str = "incorrect-auth-token";
pub const ERR_EXPECTED_CONNECT: &str = "expected-connect";
pub const ERR_CONNECTION_FAILED: &str = "connection-failed";

// ---------------------------------------------------------------------------
// Server → Client messages
// ---------------------------------------------------------------------------

/// Sent by the server immediately after WS upgrade.
///
/// ```json
/// {"_":"hello","version":1,"auth_required":true}
/// ```
#[derive(Debug, Clone, Deserialize)]
pub struct ServerHello {
    pub version: u32,
    pub auth_required: bool,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Serialize for ServerHello {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("_", "hello")?;
        map.serialize_entry("version", &self.version)?;
        map.serialize_entry("auth_required", &self.auth_required)?;
        for (k, v) in &self.extra {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

/// Sent by the server after successful auth (no additional fields).
///
/// ```json
/// {"_":"ready"}
/// ```
#[derive(Debug, Clone)]
pub struct ReadyMessage;

impl Serialize for ReadyMessage {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(1))?;
        map.serialize_entry("_", "ready")?;
        map.end()
    }
}

/// Sent by the server after successful TCP connection.
///
/// ```json
/// {"_":"connected"}
/// ```
#[derive(Debug, Clone)]
pub struct ConnectedMessage;

impl Serialize for ConnectedMessage {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(1))?;
        map.serialize_entry("_", "connected")?;
        map.end()
    }
}

/// Error message sent by the server; connection is closed after sending.
///
/// ```json
/// {"_":"error","code":"connection-failed","message":"…"}
/// ```
#[derive(Debug, Clone, Deserialize)]
pub struct ErrorMessage {
    pub code: String,
    pub message: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Serialize for ErrorMessage {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("_", "error")?;
        map.serialize_entry("code", &self.code)?;
        if let Some(ref msg) = self.message {
            map.serialize_entry("message", msg)?;
        }
        for (k, v) in &self.extra {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

// ---------------------------------------------------------------------------
// Client → Server messages
// ---------------------------------------------------------------------------

/// Sent by the client in response to `ServerHello`.
///
/// ```json
/// {"_":"hello","auth_token":"…"}
/// ```
/// The `_` discriminant falls into `extra` (harmless; state machine drives parsing).
#[derive(Debug, Clone, Deserialize)]
pub struct ClientHello {
    pub auth_token: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

/// Sent by the client to request a TCP connection.
///
/// ```json
/// {"_":"connect","host":"example.com","port":22}
/// ```
/// Arbitrary `host` and `port` values are accepted (no whitelist in v1).
#[derive(Debug, Clone, Deserialize)]
pub struct ConnectRequest {
    pub host: String,
    pub port: u16,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}
