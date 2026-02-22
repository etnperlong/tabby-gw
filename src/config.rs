use anyhow::{Context, Result, bail};
use clap::Parser;
use serde::Deserialize;
use std::path::PathBuf;

use crate::proxy::ProxyConfig;

/// CLI arguments (also reads from env via clap's `env` attribute)
#[derive(Debug, Parser)]
#[command(name = "tabby-gw", about = "Tabby WebSocket↔TCP gateway")]
pub struct CliArgs {
    /// Path to TOML config file
    #[arg(long, env = "TABBY_GW_CONFIG")]
    pub config: Option<PathBuf>,

    /// Server listen host
    #[arg(long, env = "TABBY_GW_HOST")]
    pub host: Option<String>,

    /// Server listen port
    #[arg(long, env = "TABBY_GW_PORT")]
    pub port: Option<u16>,

    /// WebSocket path (default: /)
    #[arg(long, env = "TABBY_GW_WS_PATH")]
    pub ws_path: Option<String>,

    /// Static auth token
    #[arg(long, env = "TABBY_GW_TOKEN")]
    pub token: Option<String>,

    /// Disable authentication (insecure, only for trusted networks)
    #[arg(long, env = "TABBY_GW_NO_AUTH", default_value_t = false)]
    pub no_auth: bool,

    /// TLS certificate file (PEM)
    #[arg(long, env = "TABBY_GW_TLS_CERT")]
    pub tls_cert: Option<PathBuf>,

    /// TLS private key file (PEM)
    #[arg(long, env = "TABBY_GW_TLS_KEY")]
    pub tls_key: Option<PathBuf>,

    /// TLS CA certificate file for client cert verification (PEM)
    #[arg(long, env = "TABBY_GW_TLS_CA")]
    pub tls_ca: Option<PathBuf>,

    /// Proxy server URL (e.g. socks5://host:port or http://user:pass@host:port)
    #[arg(long, env = "TABBY_GW_PROXY")]
    pub proxy: Option<String>,
}

// ---------------------------------------------------------------------------
// File-based config (toml)
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
struct FileServerConfig {
    host: Option<String>,
    port: Option<u16>,
    ws_path: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct FileAuthConfig {
    no_auth: Option<bool>,
    token: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct FileTlsConfig {
    certificate: Option<PathBuf>,
    private_key: Option<PathBuf>,
    ca: Option<PathBuf>,
}

#[derive(Debug, Default, Deserialize)]
struct FileProxyConfig {
    url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct FileConfig {
    #[serde(default)]
    server: FileServerConfig,
    #[serde(default)]
    auth: FileAuthConfig,
    #[serde(default)]
    tls: FileTlsConfig,
    #[serde(default)]
    proxy: FileProxyConfig,
}

fn load_file_config(path: &PathBuf) -> Result<FileConfig> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("reading config file {}", path.display()))?;
    toml::from_str(&content).with_context(|| format!("parsing config file {}", path.display()))
}

// ---------------------------------------------------------------------------
// Runtime config (merged)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    /// Always starts with `/`
    pub ws_path: String,
}

#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub no_auth: bool,
    pub token: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TlsConfig {
    pub certificate: Option<PathBuf>,
    pub private_key: Option<PathBuf>,
    pub ca: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    pub server: ServerConfig,
    pub auth: AuthConfig,
    pub tls: TlsConfig,
    pub proxy: Option<ProxyConfig>,
}

/// Normalise a ws_path so it always starts with `/`.
fn normalise_ws_path(raw: String) -> String {
    if raw.starts_with('/') {
        raw
    } else {
        format!("/{raw}")
    }
}

/// Merge file/env/CLI into `RuntimeConfig`.
///
/// Priority: CLI > ENV > FILE > defaults
pub fn load_config(cli: CliArgs) -> Result<RuntimeConfig> {
    // Load file config if provided
    let file = if let Some(ref path) = cli.config {
        load_file_config(path)?
    } else {
        FileConfig::default()
    };

    // Merge: CLI wins, then ENV is already embedded in cli via clap `env`, then file
    let host = cli
        .host
        .or(file.server.host)
        .unwrap_or_else(|| "127.0.0.1".to_string());

    let port = cli.port.or(file.server.port).unwrap_or(9000);

    let ws_path_raw = cli
        .ws_path
        .or(file.server.ws_path)
        .unwrap_or_else(|| "/".to_string());

    let ws_path = normalise_ws_path(ws_path_raw);

    // Auth: no_auth from CLI beats file; token CLI wins over file
    let no_auth = cli.no_auth || file.auth.no_auth.unwrap_or(false);
    let token = cli.token.or(file.auth.token);

    if !no_auth && token.is_none() {
        bail!(
            "auth token is required (set --token / TABBY_GW_TOKEN / auth.token in config), \
             or use --no-auth to disable authentication"
        );
    }

    // TLS: CLI wins over file
    let tls_cert = cli.tls_cert.or(file.tls.certificate);
    let tls_key = cli.tls_key.or(file.tls.private_key);
    let tls_ca = cli.tls_ca.or(file.tls.ca);

    // Validate TLS: must provide both cert AND key, or neither
    match (&tls_cert, &tls_key) {
        (Some(_), None) | (None, Some(_)) => {
            bail!("TLS requires both --tls-cert and --tls-key (or neither for plain mode)");
        }
        _ => {}
    }

    let proxy_url = cli.proxy.or(file.proxy.url);
    let proxy = proxy_url
        .map(|url| crate::proxy::parse_proxy_url(&url))
        .transpose()?;

    Ok(RuntimeConfig {
        server: ServerConfig {
            host,
            port,
            ws_path,
        },
        auth: AuthConfig { no_auth, token },
        tls: TlsConfig {
            certificate: tls_cert,
            private_key: tls_key,
            ca: tls_ca,
        },
        proxy,
    })
}
