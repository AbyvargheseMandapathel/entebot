//! Calls to the account service: sign-in, enrolling this computer as a host, pairing codes and phones.
use crate::{rtc, tls};
use anyhow::{Context, Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_remote::identity::Identity;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) fn http_client() -> reqwest::Client { tls::http_client() }

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub account_url: String,
    pub signal_url: String,
    pub host_id: String,
    /// account session of the signed-in desktop
    pub session: String,
    /// base64url Ed25519 secret. TODO: move to the OS credential store.
    pub identity_secret: String,
    /// direct path settings; the environment fills them in at enrolment
    #[serde(default)]
    pub rtc: rtc::RtcConfig,
}

impl Config {
    pub fn identity(&self) -> Result<Identity> {
        Identity::from_secret(&B64.decode(&self.identity_secret)?).map_err(|e| anyhow!("{e}"))
    }
    pub fn load(path: &std::path::Path) -> Result<Self> { Ok(serde_json::from_slice(&std::fs::read(path)?)?) }
    pub fn save(&self, path: &std::path::Path) -> Result<()> { Ok(std::fs::write(path, serde_json::to_vec_pretty(self)?)?) }
}

pub async fn email_start(account_url: &str, email: &str) -> Result<()> {
    tls::check_secure(account_url, "http")?;
    http_client().post(format!("{account_url}/v1/auth/email/start")).json(&json!({"email": email})).send().await?.error_for_status()?;
    Ok(())
}

/// Returns the account session on success.
pub async fn email_verify(account_url: &str, email: &str, code: &str) -> Result<String> {
    tls::check_secure(account_url, "http")?;
    let r = http_client().post(format!("{account_url}/v1/auth/email/verify")).json(&json!({"email": email, "code": code})).send().await?;
    if r.status() == 401 { bail!("That code is wrong or has expired."); }
    let v: Value = r.error_for_status()?.json().await?;
    Ok(v["session"].as_str().context("no session")?.into())
}

pub async fn devices(cfg: &Config) -> Result<Value> {
    Ok(http_client().get(format!("{}/v1/devices?host_id={}", cfg.account_url, enc(&cfg.host_id))).bearer_auth(&cfg.session).send().await?.error_for_status()?.json().await?)
}

pub async fn revoke_device(cfg: &Config, id: &str) -> Result<()> {
    http_client().delete(format!("{}/v1/devices/{}", cfg.account_url, enc(id))).bearer_auth(&cfg.session).send().await?.error_for_status()?;
    Ok(())
}

/// First run: create the host key and register it with the account service.
pub async fn enroll(account_url: &str, signal_url: &str, session: &str) -> Result<Config> {
    enroll_as(account_url, signal_url, session, Identity::generate()).await
}

/// Same, keeping an existing host key (signing in again keeps the same host and its paired phones).
pub async fn enroll_as(account_url: &str, signal_url: &str, session: &str, id: Identity) -> Result<Config> {
    tls::check_secure(account_url, "http")?;
    tls::check_secure(signal_url, "ws")?;
    let r: Value = http_client().post(format!("{account_url}/v1/hosts")).bearer_auth(session)
        .json(&json!({"host_pub": B64.encode(id.public_bytes())})).send().await?.error_for_status()?.json().await?;
    Ok(Config { account_url: account_url.into(), signal_url: signal_url.into(), session: session.into(),
        host_id: r["host_id"].as_str().context("no host_id")?.into(), identity_secret: B64.encode(id.secret_bytes()), rtc: rtc::RtcConfig::from_env() })
}

/// A hosted server's first start: trade the one-use claim for a session that reaches only this host.
/// Returns the settings and the owner's email. `None` means the claim is not (or no longer) valid.
pub async fn redeem_claim(account_url: &str, signal_url: &str, claim: &str, id: &Identity) -> Result<Option<(Config, String)>> {
    tls::check_secure(account_url, "http")?;
    tls::check_secure(signal_url, "ws")?;
    let r = http_client().post(format!("{account_url}/v1/hosts/claim")).json(&json!({"claim": claim, "host_pub": B64.encode(id.public_bytes())})).send().await?;
    if matches!(r.status().as_u16(), 401 | 409) { return Ok(None); }
    let r: Value = r.error_for_status()?.json().await?;
    let cfg = Config { account_url: account_url.into(), signal_url: signal_url.into(), session: r["session"].as_str().context("no session")?.into(),
        host_id: r["host_id"].as_str().context("no host_id")?.into(), identity_secret: B64.encode(id.secret_bytes()), rtc: rtc::RtcConfig::from_env() };
    Ok(Some((cfg, r["email"].as_str().unwrap_or_default().into())))
}

/// Percent-encodes everything but unreserved characters, for query values and path segments.
fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The text of the QR code the desktop shows. The code is one-use and lasts two minutes.
pub async fn pairing_url(cfg: &Config) -> Result<String> { pairing_url_as(cfg, &cfg.account_url, &cfg.signal_url).await }

/// Same, when the phone reaches the services at different addresses than the desktop does
/// (development: the emulator sees this PC as 10.0.2.2).
pub async fn pairing_url_as(cfg: &Config, phone_account_url: &str, phone_signal_url: &str) -> Result<String> {
    let r: Value = http_client().post(format!("{}/v1/pair/code", cfg.account_url)).bearer_auth(&cfg.session)
        .json(&json!({"host_id": cfg.host_id})).send().await?.error_for_status()?.json().await?;
    Ok(format!("kochukunj://pair?a={}&s={}&c={}&h={}&f={}", enc(phone_account_url), enc(phone_signal_url),
        enc(r["code"].as_str().context("no code")?), enc(&cfg.host_id), enc(r["host_fp"].as_str().context("no fp")?)))
}
