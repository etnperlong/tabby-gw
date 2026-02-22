//! TLS configuration builder using rustls.
//!
//! Behaviour:
//! - No cert/key → returns `None` (plain HTTP mode)
//! - cert + key → returns `Some(RustlsConfig)` (server-side TLS)
//! - cert + key + CA → returns `Some(RustlsConfig)` with mutual-TLS client
//!   certificate verification enabled
//! - cert without key, or key without cert → returns `Err` (startup failure)

use std::io::BufReader;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use axum_server::tls_rustls::RustlsConfig;
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls_pemfile::{certs, private_key};

use crate::config::TlsConfig;

/// Build a [`RustlsConfig`] from the TLS section of [`RuntimeConfig`].
///
/// Returns:
/// - `Ok(None)` – no TLS, plain mode
/// - `Ok(Some(cfg))` – TLS (or mTLS) enabled
/// - `Err(...)` – invalid configuration (e.g. cert without key)
pub async fn build_rustls_config(tls: &TlsConfig) -> Result<Option<RustlsConfig>> {
    match (&tls.certificate, &tls.private_key) {
        (None, None) => Ok(None),
        (Some(_), None) | (None, Some(_)) => {
            bail!(
                "TLS requires both certificate and private_key \
                 (or neither for plain mode)"
            );
        }
        (Some(cert_path), Some(key_path)) => {
            // Load certificate chain
            let cert_pem = std::fs::read(cert_path)
                .with_context(|| format!("reading TLS certificate {}", cert_path.display()))?;
            let key_pem = std::fs::read(key_path)
                .with_context(|| format!("reading TLS private key {}", key_path.display()))?;

            let cert_chain: Vec<CertificateDer<'static>> =
                certs(&mut BufReader::new(cert_pem.as_slice()))
                    .collect::<Result<_, _>>()
                    .context("parsing TLS certificate PEM")?;

            let private_key: PrivateKeyDer<'static> =
                private_key(&mut BufReader::new(key_pem.as_slice()))
                    .context("parsing TLS private key PEM")?
                    .context("no private key found in PEM file")?;

            let server_config = if let Some(ca_path) = &tls.ca {
                // mTLS: require and verify client certificate
                build_mtls_config(cert_chain, private_key, ca_path)?
            } else {
                // Server-only TLS
                ServerConfig::builder()
                    .with_no_client_auth()
                    .with_single_cert(cert_chain, private_key)
                    .context("building rustls ServerConfig")?
            };

            let rustls_cfg = RustlsConfig::from_config(Arc::new(server_config));
            Ok(Some(rustls_cfg))
        }
    }
}

/// Build a rustls [`ServerConfig`] that requires and verifies client
/// certificates signed by the given CA.
fn build_mtls_config(
    cert_chain: Vec<CertificateDer<'static>>,
    private_key: PrivateKeyDer<'static>,
    ca_path: &std::path::Path,
) -> Result<ServerConfig> {
    use rustls::RootCertStore;
    use rustls::server::WebPkiClientVerifier;

    let ca_pem = std::fs::read(ca_path)
        .with_context(|| format!("reading CA certificate {}", ca_path.display()))?;

    let mut root_store = RootCertStore::empty();
    for cert in certs(&mut BufReader::new(ca_pem.as_slice())) {
        let cert = cert.context("parsing CA certificate PEM")?;
        root_store
            .add(cert)
            .context("adding CA certificate to root store")?;
    }

    let verifier = WebPkiClientVerifier::builder(Arc::new(root_store))
        .build()
        .context("building client certificate verifier")?;

    ServerConfig::builder()
        .with_client_cert_verifier(verifier)
        .with_single_cert(cert_chain, private_key)
        .context("building mTLS rustls ServerConfig")
}
