//! Authentication modes for the Tabby gateway.
//!
//! Supports two modes:
//! - `NoAuth`: authentication is disabled (insecure; warn on startup)
//! - `Token(String)`: static token checked with constant-time comparison
//!   to prevent timing side-channel attacks.

use subtle::ConstantTimeEq;

/// Authentication mode configured at startup.
#[derive(Debug, Clone)]
pub enum AuthMode {
    /// Authentication is disabled. Any connection is allowed.
    NoAuth,
    /// Static token authentication. Token is compared in constant time.
    Token(String),
}

/// Verify a provided token against the configured authentication mode.
///
/// Returns `true` if the connection should be allowed.
///
/// - `NoAuth`: always returns `true`.
/// - `Token(expected)`: returns `true` only when `provided == Some(expected)`,
///   using constant-time comparison to prevent timing attacks.
pub fn verify(mode: &AuthMode, provided: Option<&str>) -> bool {
    match mode {
        AuthMode::NoAuth => true,
        AuthMode::Token(expected) => {
            match provided {
                None => false,
                Some(token) => {
                    // Constant-time byte comparison via `subtle` crate.
                    // Both sides are compared as byte slices; this avoids
                    // early-exit short-circuit evaluation.
                    token.as_bytes().ct_eq(expected.as_bytes()).into()
                }
            }
        }
    }
}
