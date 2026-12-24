//! Push notifications to paired phones through Firebase Cloud Messaging (HTTP v1).
//! A push carries no chat content: only what kind of thing happened ("an agent needs approval",
//! "an agent replied"). The phone opens the encrypted link to read the details.
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::Deserialize;
use serde_json::json;
use std::{future::Future, pin::Pin, time::{Duration, Instant}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Permission, Reply }
impl Kind {
    pub fn parse(s: &str) -> Option<Kind> { match s { "permission" => Some(Kind::Permission), "reply" => Some(Kind::Reply), _ => None } }
    pub fn as_str(self) -> &'static str { match self { Kind::Permission => "permission", Kind::Reply => "reply" } }
    fn text(self) -> (&'static str, &'static str) {
        match self {
            Kind::Permission => ("Approval needed", "An agent is waiting for your approval."),
            Kind::Reply => ("New reply", "An agent replied."),
        }
    }
}

/// What happened to one push.
#[derive(Debug, PartialEq, Eq)]
pub enum Sent { Ok, /// the token no longer belongs to an installed app: forget it
    Gone, Failed }

pub type Fut = Pin<Box<dyn Future<Output = Sent> + Send>>;
pub trait Pusher: Send + Sync { fn send(&self, token: String, kind: Kind) -> Fut; }

#[derive(Deserialize)]
struct ServiceAccount { project_id: String, client_email: String, private_key: String, token_uri: String }

struct Inner { http: reqwest::Client, fcm_base: String, project: String, email: String, key: EncodingKey, token_uri: String,
    cached: tokio::sync::Mutex<Option<(String, Instant)>> }

/// Sends through FCM with a Google service account (the JSON file from the Firebase console).
#[derive(Clone)]
pub struct Fcm(std::sync::Arc<Inner>);

impl Fcm {
    pub fn from_service_account(json: &str) -> Result<Fcm, String> { Self::with_base(json, "https://fcm.googleapis.com") }
    /// `fcm_base` is for tests; the token address comes from the service account file.
    pub fn with_base(json: &str, fcm_base: &str) -> Result<Fcm, String> {
        let sa: ServiceAccount = serde_json::from_str(json).map_err(|e| format!("not a service account file: {e}"))?;
        let key = EncodingKey::from_rsa_pem(sa.private_key.as_bytes()).map_err(|e| format!("bad private key: {e}"))?;
        let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).build().unwrap_or_default();
        Ok(Fcm(std::sync::Arc::new(Inner { http, fcm_base: fcm_base.trim_end_matches('/').into(), project: sa.project_id, email: sa.client_email, key, token_uri: sa.token_uri, cached: Default::default() })))
    }
}

impl Inner {
    /// A Google access token, reused until five minutes before it runs out.
    async fn access_token(&self) -> Result<String, String> {
        let mut c = self.cached.lock().await;
        if let Some((t, until)) = c.as_ref() && *until > Instant::now() { return Ok(t.clone()); }
        let iat = kochukunj_remote::ticket::now();
        let claims = json!({"iss": self.email, "scope": "https://www.googleapis.com/auth/firebase.messaging", "aud": self.token_uri, "iat": iat, "exp": iat + 3600});
        let jwt = jsonwebtoken::encode(&Header::new(Algorithm::RS256), &claims, &self.key).map_err(|e| e.to_string())?;
        let body = format!("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={jwt}"); // a JWT needs no escaping
        let r = self.http.post(&self.token_uri).header("content-type", "application/x-www-form-urlencoded").body(body).send().await.map_err(|e| e.to_string())?;
        if !r.status().is_success() { return Err(format!("token request refused: HTTP {}", r.status())); }
        let v: serde_json::Value = r.json().await.map_err(|e| e.to_string())?;
        let t = v["access_token"].as_str().ok_or("no access_token")?.to_string();
        let life = v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(300).max(60);
        *c = Some((t.clone(), Instant::now() + Duration::from_secs(life)));
        Ok(t)
    }

    async fn send(&self, token: String, kind: Kind) -> Sent {
        let access = match self.access_token().await { Ok(t) => t, Err(e) => { eprintln!("push: {e}"); return Sent::Failed; } };
        let (title, body) = kind.text();
        let msg = json!({"message": {
            "token": token,
            "data": {"kind": kind.as_str()},
            // one notification per kind: a newer one replaces the older instead of piling up
            "android": {"priority": "high", "notification": {"title": title, "body": body, "tag": kind.as_str(), "channel_id": "kochukunj_alerts"}},
        }});
        let url = format!("{}/v1/projects/{}/messages:send", self.fcm_base, self.project);
        match self.http.post(url).bearer_auth(access).json(&msg).send().await {
            Ok(r) if r.status().is_success() => Sent::Ok,
            Ok(r) => {
                let status = r.status().as_u16();
                let text = r.text().await.unwrap_or_default();
                // UNREGISTERED (404) or a malformed token: the app was removed or the token replaced
                if status == 404 || text.contains("UNREGISTERED") || (status == 400 && text.contains("registration token")) { Sent::Gone }
                else { eprintln!("push: FCM refused: HTTP {status}"); Sent::Failed }
            }
            Err(e) => { eprintln!("push: {e}"); Sent::Failed }
        }
    }
}

impl Pusher for Fcm {
    fn send(&self, token: String, kind: Kind) -> Fut { let me = self.0.clone(); Box::pin(async move { me.send(token, kind).await }) }
}
