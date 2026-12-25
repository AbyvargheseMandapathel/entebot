//! The few Stripe calls we need, over plain HTTPS. Webhooks are only a hint that something changed: the subscription is
//! always read back from Stripe, so late, repeated or out-of-order events cannot leave a wrong state.
use anyhow::{Context, Result, bail};
use hmac::{Hmac, Mac};
use serde_json::Value;

/// Answers keep this shape whatever the account's default version is.
const VERSION: &str = "2024-06-20";
/// Marks our subscriptions, so others in the same Stripe account are left alone.
pub const APP: &str = "kochukunj-hosting";

pub struct Stripe { http: reqwest::Client, base: String, key: String, webhook_secret: String }

#[derive(Debug, Clone)]
pub struct Subscription { pub id: String, pub status: String, pub customer: String, pub price: String, pub server_id: String, pub ends_at: i64 }

pub enum Checkout { Open, Paid(String), Over }

fn enc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }
/// Ids from a webhook become part of a URL.
fn id_ok(id: &str) -> Result<&str> { if !id.is_empty() && id.len() <= 255 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { Ok(id) } else { bail!("bad Stripe id") } }
fn text(v: &Value) -> String { v.as_str().or_else(|| v["id"].as_str()).unwrap_or_default().to_string() }

impl Stripe {
    pub fn new(key: &str, webhook_secret: &str) -> Self { Self::with_base("https://api.stripe.com", key, webhook_secret) }
    pub fn with_base(base: &str, key: &str, webhook_secret: &str) -> Self {
        let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().unwrap_or_default();
        Stripe { http, base: base.into(), key: key.into(), webhook_secret: webhook_secret.into() }
    }
    /// No payments yet: the page says so, and the operator hands out servers (`kochukunj-hosting grant`).
    pub fn off() -> Self { Self::new("", "") }
    pub fn on(&self) -> bool { !self.key.is_empty() && !self.webhook_secret.is_empty() }
    /// `Ok(None)`: Stripe has no such object.
    async fn call(&self, method: reqwest::Method, path: &str, form: &[(&str, &str)]) -> Result<Option<Value>> {
        let mut r = self.http.request(method, format!("{}{path}", self.base)).bearer_auth(&self.key).header("stripe-version", VERSION);
        if !form.is_empty() { r = r.header("content-type", "application/x-www-form-urlencoded").body(form.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")); }
        let r = r.send().await.context("cannot reach Stripe")?;
        let st = r.status();
        let v: Value = r.json().await.unwrap_or(Value::Null);
        if st.as_u16() == 404 { return Ok(None); }
        if !st.is_success() { bail!("Stripe: {st} {}", v["error"]["message"].as_str().unwrap_or_default()); }
        Ok(Some(v))
    }

    /// A payment page for one server. Returns its id and address. It closes by itself after an hour.
    pub async fn checkout(&self, server_id: &str, price: &str, customer: &str, email: &str, back: &str) -> Result<(String, String)> {
        let (ok, cancel, exp) = (format!("{back}/?paid=1"), format!("{back}/"), (crate::now() + 3600).to_string());
        let who = if customer.is_empty() { ("customer_email", email) } else { ("customer", customer) };
        let v = self.call(reqwest::Method::POST, "/v1/checkout/sessions", &[("mode", "subscription"), who, ("line_items[0][price]", price), ("line_items[0][quantity]", "1"),
            ("client_reference_id", server_id), ("subscription_data[metadata][app]", APP), ("subscription_data[metadata][server_id]", server_id),
            ("success_url", &ok), ("cancel_url", &cancel), ("expires_at", &exp)]).await?.context("Stripe: no such object")?;
        Ok((v["id"].as_str().context("no checkout id")?.into(), v["url"].as_str().context("no checkout address")?.into()))
    }
    pub async fn checkout_state(&self, id: &str) -> Result<Checkout> {
        let Some(v) = self.call(reqwest::Method::GET, &format!("/v1/checkout/sessions/{}", id_ok(id)?), &[]).await? else { return Ok(Checkout::Over) };
        Ok(match v["status"].as_str() { Some("open") => Checkout::Open, Some("complete") => Checkout::Paid(text(&v["subscription"])), _ => Checkout::Over })
    }
    /// Closes an unpaid page, so it cannot be paid later. `Some(subscription)`: too late, it was paid.
    pub async fn close_checkout(&self, id: &str) -> Result<Option<String>> {
        Ok(match self.checkout_state(id).await? {
            Checkout::Over => None,
            Checkout::Paid(s) => Some(s),
            // Fails when it is paid at this very moment; the caller tries again and sees it as paid.
            Checkout::Open => { self.call(reqwest::Method::POST, &format!("/v1/checkout/sessions/{}/expire", id_ok(id)?), &[]).await?; None }
        })
    }
    pub async fn subscription(&self, id: &str) -> Result<Option<Subscription>> {
        let Some(v) = self.call(reqwest::Method::GET, &format!("/v1/subscriptions/{}", id_ok(id)?), &[]).await? else { return Ok(None) };
        let ends = if v["cancel_at_period_end"] == true { &v["current_period_end"] } else { &v["cancel_at"] };
        Ok(Some(Subscription { id: text(&v["id"]), status: text(&v["status"]), customer: text(&v["customer"]), price: text(&v["items"]["data"][0]["price"]["id"]),
            server_id: if v["metadata"]["app"] == APP { text(&v["metadata"]["server_id"]) } else { String::new() }, ends_at: ends.as_i64().unwrap_or(0) }))
    }
    /// End a subscription now. One that is already over is fine.
    pub async fn cancel(&self, id: &str) -> Result<()> {
        match self.subscription(id).await? {
            Some(s) if !over(&s.status) => { self.call(reqwest::Method::DELETE, &format!("/v1/subscriptions/{}", id_ok(id)?), &[]).await?; }
            _ => {}
        }
        Ok(())
    }
    /// Stripe's own page for cards, invoices, changing the plan and cancelling.
    pub async fn portal(&self, customer: &str, back: &str) -> Result<String> {
        let v = self.call(reqwest::Method::POST, "/v1/billing_portal/sessions", &[("customer", customer), ("return_url", back)]).await?.context("Stripe: no such customer")?;
        Ok(v["url"].as_str().context("no portal address")?.into())
    }

    /// The `Stripe-Signature` header: made with our secret, over exactly this body, within five minutes.
    pub fn signed(&self, header: &str, body: &[u8], now: i64) -> bool {
        if !self.on() { return false; } // anyone could sign with an empty secret
        let part = |k: &'static str| header.split(',').filter_map(move |p| p.trim().split_once('=')).filter(move |(n, _)| *n == k).map(|(_, v)| v);
        let Some(t) = part("t").next() else { return false };
        if !t.parse::<i64>().is_ok_and(|t| (now - t).abs() <= 300) { return false; }
        part("v1").filter_map(unhex).any(|sig| {
            let mut m = Hmac::<sha2::Sha256>::new_from_slice(self.webhook_secret.as_bytes()).expect("any key length");
            m.update(t.as_bytes()); m.update(b"."); m.update(body);
            m.verify_slice(&sig).is_ok()
        })
    }
}

/// A subscription in one of these can never be paid again; the customer needs a new one.
pub fn over(status: &str) -> bool { matches!(status, "canceled" | "incomplete_expired") }

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.is_ascii() { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}
pub fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }

/// For tests and local tools: what Stripe would send for this body.
pub fn sign(secret: &str, body: &[u8], t: i64) -> String {
    let mut m = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).expect("any key length");
    m.update(format!("{t}.").as_bytes()); m.update(body);
    format!("t={t},v1={}", hex(&m.finalize().into_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn with_payments_off_no_webhook_is_genuine() { assert!(!Stripe::off().signed(&sign("", b"{}", 1000), b"{}", 1000)); }
    #[test]
    fn webhook_signatures() {
        let s = Stripe::new("k", "whsec_x");
        let good = sign("whsec_x", b"{}", 1000);
        assert!(s.signed(&good, b"{}", 1000) && s.signed(&good, b"{}", 1299));
        assert!(s.signed(&format!("{good},v1=00ff"), b"{}", 1000), "one of several signatures is enough (secret rotation)");
        assert!(!s.signed(&good, b"{ }", 1000), "changed body");
        assert!(!s.signed(&good, b"{}", 1301), "replayed later");
        assert!(!s.signed(&sign("other", b"{}", 1000), b"{}", 1000));
        for bad in ["", "t=1000", "v1=aa", "t=1000,v1=zz", "t=1000,v1=é1"] { assert!(!s.signed(bad, b"{}", 1000), "{bad}"); }
    }
}
