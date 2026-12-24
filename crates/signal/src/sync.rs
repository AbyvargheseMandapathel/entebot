//! Keeping a standalone Signal in step with the account service: the signing keys, and the list of
//! revoked phones (so a restart does not forget them, and a missed push is corrected).
use crate::Signal;
use anyhow::{Context, Result};
use kochukunj_remote::ticket::Jwks;
use std::{sync::Arc, time::Duration};

pub async fn sync_once(s: &Signal, http: &reqwest::Client, account_url: &str, token: &str) -> Result<()> {
    let base = account_url.trim_end_matches('/');
    let jwks: Jwks = http.get(format!("{base}/.well-known/jwks.json")).send().await?.error_for_status().context("could not fetch the signing keys")?.json().await?;
    s.set_keys(&jwks).map_err(|e| anyhow::anyhow!("the account service sent unusable keys: {e}"))?;
    let v: serde_json::Value = http.get(format!("{base}/internal/revoked")).bearer_auth(token).send().await?.error_for_status().context("could not fetch the revoked list (is the shared secret the same on both services?)")?.json().await?;
    let ids = v["revoked"].as_array().context("bad revoked list")?.iter().filter_map(|x| x.as_str().map(String::from));
    s.revoke_all(ids);
    Ok(())
}

/// Sync now and then every `every`. Failures are logged and retried; Signal keeps working with what it has.
pub fn spawn_sync(s: Arc<Signal>, http: reqwest::Client, account_url: String, token: String, every: Duration) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match sync_once(&s, &http, &account_url, &token).await {
                Ok(()) => tokio::time::sleep(every).await,
                Err(e) => { eprintln!("signal: sync with the account service failed: {e:#}"); tokio::time::sleep(Duration::from_secs(5).min(every)).await; }
            }
        }
    })
}
