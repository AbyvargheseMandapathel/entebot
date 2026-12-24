//! Transport security for everything the desktop sends to the account service and Signal.
//!
//! The account session is a 30-day bearer token and tickets are bearer tokens too, so they must
//! never cross a network in the clear. Only loopback may use plain `http`/`ws`, plus anything
//! when `KOCHUKUNJ_ALLOW_INSECURE_REMOTE=1` is set on purpose (a lab on a trusted network).
//! Certificates are checked against the system trust store. `KOCHUKUNJ_EXTRA_CA` names a PEM file with
//! one more certificate authority to trust, for a private deployment.
use anyhow::{Context, Result, bail};
use rustls::{ClientConfig, RootCertStore, crypto::aws_lc_rs};
use rustls_pki_types::{CertificateDer, pem::PemObject};
use std::{path::Path, sync::Arc};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config};

pub fn extra_ca_path() -> Option<std::path::PathBuf> { std::env::var_os("KOCHUKUNJ_EXTRA_CA").filter(|p| !p.is_empty()).map(Into::into) }

pub use kochukunj_remote::transport::check_secure;

fn extra_certs(path: Option<&Path>) -> Result<Vec<CertificateDer<'static>>> {
    match path {
        None => Ok(vec![]),
        Some(p) => {
            let certs = CertificateDer::pem_file_iter(p).with_context(|| format!("cannot read {}", p.display()))?
                .collect::<Result<Vec<_>, _>>().with_context(|| format!("{} is not a valid PEM certificate file", p.display()))?;
            if certs.is_empty() { bail!("{} holds no certificate", p.display()); }
            Ok(certs)
        }
    }
}

fn client_config(extra: Option<&Path>) -> Result<ClientConfig> {
    let mut roots = RootCertStore::empty();
    let native = rustls_native_certs::load_native_certs();
    roots.add_parsable_certificates(native.certs);
    for c in extra_certs(extra)? { roots.add(c).context("the extra certificate authority was refused")?; }
    if roots.is_empty() { bail!("no trusted certificate authorities were found on this computer"); }
    Ok(ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

pub type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

pub async fn connect(url: &str) -> Result<Ws> { connect_with(url, extra_ca_path().as_deref()).await }

pub async fn connect_with(url: &str, extra_ca: Option<&Path>) -> Result<Ws> {
    check_secure(url, "ws")?;
    let connector = if url.starts_with("wss://") { Some(Connector::Rustls(Arc::new(client_config(extra_ca)?))) } else { None };
    let (ws, _) = connect_async_tls_with_config(url, None, false, connector).await.map_err(|e| anyhow::anyhow!("could not connect to {url}: {e}"))?;
    Ok(ws)
}

pub fn http_client() -> reqwest::Client { http_client_with(extra_ca_path().as_deref()).unwrap_or_default() }

pub fn http_client_with(extra_ca: Option<&Path>) -> Result<reqwest::Client> {
    let mut b = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).https_only(false);
    for c in extra_certs(extra_ca)? { b = b.add_root_certificate(reqwest::Certificate::from_der(&c)?); }
    Ok(b.build()?)
}

