use tabby_gw::auth::{AuthMode, verify};

/// NoAuth mode always allows, regardless of what token is provided
#[test]
fn no_auth_allows_missing_token() {
    assert!(verify(&AuthMode::NoAuth, None));
}

#[test]
fn no_auth_allows_any_token() {
    assert!(verify(&AuthMode::NoAuth, Some("whatever")));
}

/// Token mode: correct token is accepted
#[test]
fn token_mode_accepts_correct_token() {
    let mode = AuthMode::Token("secret".to_string());
    assert!(verify(&mode, Some("secret")));
}

/// Token mode: wrong token is rejected
#[test]
fn token_mode_rejects_wrong_token() {
    let mode = AuthMode::Token("secret".to_string());
    assert!(!verify(&mode, Some("wrong")));
}

/// Token mode: missing token (None) is rejected
#[test]
fn token_mode_rejects_missing_token() {
    let mode = AuthMode::Token("secret".to_string());
    assert!(!verify(&mode, None));
}

/// Token mode: empty-string token is rejected when the configured token is non-empty
#[test]
fn token_mode_rejects_empty_string() {
    let mode = AuthMode::Token("secret".to_string());
    assert!(!verify(&mode, Some("")));
}

/// Empty configured token with empty provided token: edge case – should pass
/// (both sides of the comparison are equal)
#[test]
fn token_mode_empty_vs_empty_is_accepted() {
    let mode = AuthMode::Token(String::new());
    assert!(verify(&mode, Some("")));
}
