use std::sync::{Mutex, OnceLock};

use clap::Parser;
use tabby_gw::config::{CliArgs, load_config};

/// Global mutex to serialise tests that mutate process environment variables.
/// Rust 2024 marks `set_var`/`remove_var` as unsafe because they are UB when
/// called concurrently from multiple threads.
fn env_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/config/basic.toml"
);

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// CLI token takes precedence over ENV and file token
#[test]
fn cli_overrides_env_and_file_for_token() {
    let _guard = env_lock().lock().unwrap();
    // SAFETY: serialised by env_lock(); no concurrent env access in this binary
    unsafe { std::env::set_var("TABBY_GW_TOKEN", "env_token") };

    let cli =
        CliArgs::try_parse_from(["tabby-gw", "--config", FIXTURE, "--token", "cli_token"]).unwrap();
    let cfg = load_config(cli).unwrap();
    assert_eq!(cfg.auth.token.as_deref(), Some("cli_token"));

    unsafe { std::env::remove_var("TABBY_GW_TOKEN") };
}

/// ENV token takes precedence over file token
#[test]
fn env_overrides_file_for_token() {
    let _guard = env_lock().lock().unwrap();
    unsafe { std::env::set_var("TABBY_GW_TOKEN", "env_token") };

    let cli = CliArgs::try_parse_from(["tabby-gw", "--config", FIXTURE]).unwrap();
    let cfg = load_config(cli).unwrap();
    assert_eq!(cfg.auth.token.as_deref(), Some("env_token"));

    unsafe { std::env::remove_var("TABBY_GW_TOKEN") };
}

/// File token is used when neither CLI nor ENV set
#[test]
fn file_token_is_baseline() {
    let _guard = env_lock().lock().unwrap();
    unsafe { std::env::remove_var("TABBY_GW_TOKEN") };

    let cli = CliArgs::try_parse_from(["tabby-gw", "--config", FIXTURE]).unwrap();
    let cfg = load_config(cli).unwrap();
    assert_eq!(cfg.auth.token.as_deref(), Some("file_token"));
}

/// ws_path is normalised: must start with /
#[test]
fn ws_path_normalised_to_slash_prefix() {
    let _guard = env_lock().lock().unwrap();
    unsafe { std::env::remove_var("TABBY_GW_TOKEN") };

    let cli = CliArgs::try_parse_from([
        "tabby-gw",
        "--config",
        FIXTURE,
        "--ws-path",
        "no-leading-slash",
    ])
    .unwrap();
    let cfg = load_config(cli).unwrap();
    assert!(cfg.server.ws_path.starts_with('/'));
}

/// Missing token without no_auth is a startup error
#[test]
fn missing_token_without_no_auth_is_error() {
    let _guard = env_lock().lock().unwrap();
    unsafe { std::env::remove_var("TABBY_GW_TOKEN") };

    let cli = CliArgs::try_parse_from(["tabby-gw"]).unwrap();
    let result = load_config(cli);
    assert!(
        result.is_err(),
        "expected startup error when no token and no-auth not set"
    );
}

/// --no-auth flag bypasses token requirement
#[test]
fn no_auth_flag_bypasses_token_check() {
    let _guard = env_lock().lock().unwrap();
    unsafe { std::env::remove_var("TABBY_GW_TOKEN") };

    let cli = CliArgs::try_parse_from(["tabby-gw", "--no-auth"]).unwrap();
    let cfg = load_config(cli).unwrap();
    assert!(cfg.auth.no_auth);
    assert!(cfg.auth.token.is_none());
}
