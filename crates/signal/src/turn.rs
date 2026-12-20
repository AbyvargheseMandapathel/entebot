//! TURN credentials for the phone and the host, in the form coturn's `use-auth-secret` mode expects: the user
//! name is `<expiry unix time>:<random>` and the password is base64(HMAC-SHA1(shared secret, user name)).
//! Nothing is stored. coturn checks the expiry and the HMAC itself, so a credential stops working when its time is up.
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha1::Sha1;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub struct Turn { secret: Vec<u8>, urls: Vec<String>, ttl: Duration }

impl Turn {
    /// `urls` such as `turn:turn.example.com:3478?transport=udp`, `turns:turn.example.com:5349?transport=tcp`.
    pub fn new(secret: &str, urls: Vec<String>) -> Self { Turn { secret: secret.as_bytes().to_vec(), urls, ttl: Duration::from_secs(3600) } }
    pub fn with_ttl(mut self, ttl: Duration) -> Self { self.ttl = ttl; self }
    pub fn ttl(&self) -> Duration { self.ttl }

    pub fn credentials_at(&self, now_unix: u64, nonce: &str) -> Value {
        let username = format!("{}:{nonce}", now_unix + self.ttl.as_secs());
        let mut mac = Hmac::<Sha1>::new_from_slice(&self.secret).expect("HMAC takes any key length");
        mac.update(username.as_bytes());
        json!({"urls": self.urls, "username": username, "credential": B64.encode(mac.finalize().into_bytes()), "ttl": self.ttl.as_secs()})
    }

    /// Fresh credentials for one peer.
    pub fn issue(&self) -> Value {
        use rand::RngCore;
        let mut r = [0u8; 8];
        rand::rngs::OsRng.fill_bytes(&mut r);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        self.credentials_at(now, &r.iter().map(|b| format!("{b:02x}")).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_the_coturn_scheme() {
        let t = Turn::new("secret", vec!["turn:t.example:3478".into()]);
        let c = t.credentials_at(1000, "abc");
        assert_eq!(c["username"], "4600:abc");
        // HMAC-SHA1("secret", "4600:abc"), base64
        let mut mac = Hmac::<Sha1>::new_from_slice(b"secret").unwrap();
        mac.update(b"4600:abc");
        assert_eq!(c["credential"], B64.encode(mac.finalize().into_bytes()));
        assert_eq!(c["ttl"], 3600);
    }
    #[test]
    fn each_issue_is_different() { let t = Turn::new("s", vec![]); assert_ne!(t.issue()["username"], t.issue()["username"]); }
}
