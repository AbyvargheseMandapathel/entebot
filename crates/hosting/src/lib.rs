//! KochuKunj hosting: rents people a KochuKunj server that is always reachable. Each server is one container on this
//! machine with its own data, limits and network rules. It runs while it is used and sleeps when it is not.
//!
//! - `docker`: the containers; `stripe`: payments; `store`: the servers table
//! - `manager`: brings each server from the state it is in to the one it should be in
//! - `backup`: nightly copies away from this machine, and putting them back
//! - `api`: the customer's page and its routes, Stripe's webhook, and the account service's wake-up call
pub mod api;
pub mod backup;
pub mod docker;
pub mod manager;
pub mod store;
pub mod stripe;

pub use api::router;
pub use manager::Hosting;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

pub fn now() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

pub(crate) fn new_id() -> String { use rand::RngCore; let mut b = [0u8; 8]; rand::rngs::OsRng.fill_bytes(&mut b); stripe::hex(&b) }

/// What can be bought. Read from a JSON file (deploy/hosting/plans.example.json).
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub id: String, pub name: String,
    /// The Stripe price (`price_...`), and how to show it. Stripe's page shows the exact amount before payment.
    pub price: String, pub price_label: String,
    pub cpus: f64, pub memory_mb: u64, pub disk_gb: u64,
    #[serde(default = "pids")] pub pids: u64,
}
fn pids() -> u64 { 1024 }

pub fn plans(json: &str) -> Result<Vec<Plan>> {
    let p: Vec<Plan> = serde_json::from_str(json).context("cannot read the plans")?;
    if p.is_empty() { bail!("there are no plans"); }
    for (i, a) in p.iter().enumerate() {
        if a.id.is_empty() || a.price.is_empty() || p[..i].iter().any(|b| b.id == a.id || b.price == a.price) { bail!("plan `{}`: every plan needs its own id and Stripe price", a.id); }
        if !(0.1..=256.0).contains(&a.cpus) || a.memory_mb < 256 || a.disk_gb == 0 || a.pids < 64 { bail!("plan `{}`: limits are missing or too small", a.id); }
    }
    Ok(p)
}

/// An email address or an https page, as a link.
pub fn contact_link(s: &str) -> Result<String> {
    let s = s.trim();
    if s.starts_with("https://") && !s.contains(char::is_whitespace) { return Ok(s.into()); }
    if s.contains('@') && s.chars().all(|c| c.is_ascii_alphanumeric() || "@.-_+".contains(c)) { return Ok(format!("mailto:{s}")); }
    bail!("the contact must be an email address or an https:// page")
}

pub struct Config {
    pub plans: Vec<Plan>,
    /// This service's own address, for links back from Stripe.
    pub public_url: String,
    /// Addresses phones and containers use.
    pub account_url: String, pub signal_url: String,
    /// Where this service itself reaches the account service (may be inside a private network).
    pub account_internal_url: String,
    pub token: String,
    /// Memory this machine has for servers. Sales stop when the plans sold would need more.
    pub capacity_mb: u64,
    /// Where customers write while payments are off: a `mailto:` or `https:` link.
    pub contact: Option<String>,
    pub max_per_account: usize,
    /// Sleep after this long without use.
    pub idle: i64,
    /// Keep the data of an unpaid or cancelled server this long.
    pub keep: i64,
    /// The hour (UTC) of the nightly backup.
    pub backup_hour: i64,
}

/// The account service's routes for us (crates/account/src/routes/hosting.rs).
pub struct AccountApi { http: reqwest::Client, base: String, token: String }
pub struct Person { pub id: String, pub email: String }

impl AccountApi {
    pub fn new(base: &str, token: &str) -> Self {
        AccountApi { http: reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build().unwrap_or_default(), base: base.trim_end_matches('/').into(), token: token.into() }
    }
    async fn post(&self, path: &str, bearer: &str, body: Value) -> Result<(u16, Value)> {
        let r = self.http.post(format!("{}{path}", self.base)).bearer_auth(bearer).json(&body).send().await.context("cannot reach the account service")?;
        Ok((r.status().as_u16(), r.json().await.unwrap_or(Value::Null)))
    }
    /// Who this session belongs to; `None` when it is not a valid personal session.
    pub async fn whoami(&self, session: &str) -> Result<Option<Person>> {
        match self.post("/internal/hosting/whoami", &self.token, json!({"session": session})).await? {
            (200, v) => Ok(Some(Person { id: v["account_id"].as_str().context("no account")?.into(), email: v["email"].as_str().context("no email")?.into() })),
            (403, _) => Ok(None),
            (s, _) => bail!("the account service answered {s} (is KOCHUKUNJ_HOSTING_TOKEN there the same as here?)"),
        }
    }
    /// A one-use claim and the server's host id. `None`: this host has already signed in.
    pub async fn claim(&self, account: &str, host: &str) -> Result<Option<(String, String)>> {
        match self.post("/internal/hosting/claim", &self.token, json!({"account_id": account, "host_id": host})).await? {
            (200, v) => Ok(Some((v["claim"].as_str().context("no claim")?.into(), v["host_id"].as_str().context("no host id")?.into()))),
            (409, _) => Ok(None),
            (s, _) => bail!("the account service refused a claim ({s})"),
        }
    }
    pub async fn remove_host(&self, host: &str) -> Result<()> {
        match self.post("/internal/hosting/remove", &self.token, json!({"host_id": host})).await? { (204, _) => Ok(()), (s, _) => bail!("the account service did not remove the server ({s})") }
    }
    /// A pairing code, asked for as the signed-in customer. `None`: the server has not signed in yet.
    pub async fn pair(&self, session: &str, host: &str) -> Result<Option<Value>> {
        match self.post("/v1/pair/code", session, json!({"host_id": host})).await? { (200, v) => Ok(Some(v)), (404, _) => Ok(None), (s, _) => bail!("the account service refused a pairing code ({s})") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contact_is_an_email_or_a_page() {
        assert_eq!(contact_link("hi@example.com").unwrap(), "mailto:hi@example.com");
        assert_eq!(contact_link("https://example.com/contact").unwrap(), "https://example.com/contact");
        for bad in ["", "javascript:alert(1)//@x", "http://example.com", "a b@example.com"] { assert!(contact_link(bad).is_err(), "{bad}"); }
    }
    #[test]
    fn plans_are_checked() {
        let one = r#"{"id":"s","name":"S","price":"price_1","price_label":"x","cpus":1,"memory_mb":1024,"disk_gb":10}"#;
        assert_eq!(plans(&format!("[{one}]")).unwrap()[0].pids, 1024);
        assert!(plans(&format!("[{one},{one}]")).is_err(), "same id");
        assert!(plans("[]").is_err());
        assert!(plans(&format!("[{}]", one.replace("1024", "0"))).is_err());
        plans(include_str!("../../../deploy/hosting/plans.example.json")).unwrap();
    }
}
