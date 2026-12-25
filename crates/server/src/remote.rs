//! Phone access: sign in to the account service, show a pairing QR, list and revoke phones, and
//! keep the bridge to Signal running. These routes are for the desktop UI only; none of them is on
//! the phone allowlist, so a paired phone cannot pair more phones or revoke others.
use crate::App;
use axum::{Json, Router, extract::{Path, State}, http::StatusCode, routing::{delete, get, post}};
use base64::Engine as _; // for decoding the stored host key
use kochukunj_remote::identity::Identity;
use kochukunj_remote_host::{Config, LinkStatus, Status};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

type Res<T> = Result<T, (StatusCode, String)>;
fn bad<T>(m: &str) -> Res<T> { Err((StatusCode::BAD_REQUEST, m.into())) }
fn ierr(e: impl std::fmt::Display) -> (StatusCode, String) { (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()) }

pub struct Remote { rt: App, api: Router, task: Mutex<Option<tokio::task::JoinHandle<()>>>, status: Status }

impl Remote {
    /// `api` is the local API without these routes: it is what phones are served from.
    pub fn new(rt: App, api: Router) -> Arc<Self> {
        Arc::new(Remote { rt, api, task: Mutex::new(None), status: kochukunj_remote_host::new_status() })
    }

    /// Start the bridge if this computer is signed in. Call from inside the async runtime.
    /// A hosted server's first start has a one-use claim in `KOCHUKUNJ_CLAIM` instead of a person to sign it in.
    pub fn start(self: &Arc<Self>) {
        if let Some(cfg) = self.config() { self.spawn(cfg); return; }
        let Some(claim) = std::env::var("KOCHUKUNJ_CLAIM").ok().filter(|c| !c.is_empty()) else { return };
        let r = self.clone();
        tokio::spawn(async move { r.claim(&claim).await });
    }

    /// Redeem the claim, retrying while the account service cannot be reached.
    pub async fn claim(&self, claim: &str) {
        let (account, signal) = self.urls();
        // Saved before it is used: if the answer gets lost, the retry (or a restart) presents the same key.
        let id = self.identity();
        if let Err(e) = self.rt.store.put_internal("remote.identity", &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(id.secret_bytes())) { eprintln!("remote: cannot store the host key: {e}"); return; }
        let mut wait = 1;
        loop {
            match kochukunj_remote_host::redeem_claim(&account, &signal, claim, &id).await {
                Ok(Some((cfg, email))) => {
                    if let Err((_, e)) = self.save(&cfg, &email) { eprintln!("remote: could not save the sign-in: {e}"); return; }
                    self.spawn(cfg);
                    return;
                }
                Ok(None) => { eprintln!("remote: this server's claim is not valid any more"); return; }
                Err(e) => eprintln!("remote: could not claim this server: {e:#}"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            wait = (wait * 2).min(30);
        }
    }

    /// The stored host key, or a new one. Signing in again keeps the key, so already paired phones keep working.
    fn identity(&self) -> Identity {
        self.rt.store.get_internal("remote.identity").and_then(|s| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s).ok())
            .and_then(|b| Identity::from_secret(&b).ok()).unwrap_or_else(Identity::generate)
    }

    fn save(&self, cfg: &Config, email: &str) -> Res<()> {
        let st = &self.rt.store;
        // secrets only go into the encrypted vault; if there is none, nothing is saved at all
        st.put_internal("remote.session", &cfg.session).map_err(|e| (StatusCode::CONFLICT, e.to_string()))?;
        st.put_internal("remote.identity", &cfg.identity_secret).map_err(|e| (StatusCode::CONFLICT, e.to_string()))?;
        st.set_setting("remote.host_id", &cfg.host_id).map_err(ierr)?;
        st.set_setting("remote.email", email).map_err(ierr)?;
        self.rt.broker.audit_note("remote_signin", json!({"email": email}));
        Ok(())
    }

    fn spawn(&self, cfg: Config) {
        self.stop();
        let (rt, api, status) = (self.rt.clone(), self.api.clone(), self.status.clone());
        *self.task.lock().unwrap() = Some(tokio::spawn(kochukunj_remote_host::run(cfg, rt, api, status)));
    }
    fn stop(&self) {
        if let Some(t) = self.task.lock().unwrap().take() { t.abort(); }
        *self.status.lock().unwrap() = LinkStatus::Offline { error: String::new() };
    }

    fn urls(&self) -> (String, String) {
        let get = |k: &str, env: &str| self.rt.store.setting(k).or_else(|| std::env::var(env).ok()).unwrap_or_default();
        (get("remote.account_url", "KOCHUKUNJ_ACCOUNT_URL"), get("remote.signal_url", "KOCHUKUNJ_SIGNAL_URL"))
    }

    fn config(&self) -> Option<Config> {
        let st = &self.rt.store;
        let (account_url, signal_url) = self.urls();
        Some(Config {
            account_url, signal_url,
            host_id: st.setting("remote.host_id")?,
            session: st.get_internal("remote.session")?,
            identity_secret: st.get_internal("remote.identity")?,
            rtc: kochukunj_remote_host::rtc::RtcConfig::from_env(),
        })
    }

    fn forget(&self) {
        self.stop();
        let st = &self.rt.store;
        let _ = st.delete_internal("remote.session");
        let _ = st.delete_internal("remote.identity");
        for k in ["remote.host_id", "remote.email"] { let _ = st.delete_setting(k); }
    }

    pub fn routes(self: Arc<Self>) -> Router {
        Router::new()
            .route("/api/remote/status", get(status))
            .route("/api/remote/activity", get(activity))
            .route("/api/remote/signin/start", post(signin_start))
            .route("/api/remote/signin/verify", post(signin_verify))
            .route("/api/remote/pair", post(pair))
            .route("/api/remote/devices", get(devices))
            .route("/api/remote/devices/{id}", delete(revoke))
            .route("/api/remote/signout", post(signout))
            .with_state(self)
    }
}

type R = State<Arc<Remote>>;

async fn status(State(r): R) -> Json<Value> {
    let (account_url, signal_url) = r.urls();
    let cfg = r.config();
    let link = serde_json::to_value(&*r.status.lock().unwrap()).unwrap_or(Value::Null);
    Json(json!({
        "configured": !account_url.is_empty() && !signal_url.is_empty(),
        "account_url": account_url, "signal_url": signal_url,
        "signed_in": cfg.is_some(), "email": r.rt.store.setting("remote.email"),
        "can_store": r.rt.store.encrypted(),
        "link": link,
    }))
}

/// What the hosting service asks before it puts a server to sleep.
async fn activity(State(r): R) -> Json<Value> {
    Json(json!({"signed_in": r.config().is_some(), "busy": r.rt.active(), "phones": kochukunj_remote_host::phones_connected(), "next_run": r.rt.next_task()}))
}

#[derive(Deserialize)] struct Start { email: String, account_url: Option<String>, signal_url: Option<String> }
/// https/wss only, except for this computer itself (see `kochukunj_remote_host::tls`).
fn url_ok(u: &str, kind: &str) -> Result<(), (StatusCode, String)> {
    if u.contains(char::is_whitespace) { return Err((StatusCode::BAD_REQUEST, "The address cannot contain spaces.".into())); }
    kochukunj_remote_host::tls::check_secure(u, kind).map_err(|e| (StatusCode::BAD_REQUEST, format!("{}: {e}", if kind == "ws" { "Relay address" } else { "Account server address" })))
}

async fn signin_start(State(r): R, Json(b): Json<Start>) -> Res<StatusCode> {
    if let Some(u) = b.account_url.as_deref().filter(|u| !u.is_empty()) {
        url_ok(u, "http")?;
        r.rt.store.set_setting("remote.account_url", u.trim_end_matches('/')).map_err(ierr)?;
    }
    if let Some(u) = b.signal_url.as_deref().filter(|u| !u.is_empty()) {
        url_ok(u, "ws")?;
        r.rt.store.set_setting("remote.signal_url", u).map_err(ierr)?;
    }
    let (account, signal) = r.urls();
    if account.is_empty() || signal.is_empty() { return bad("Enter the account server and relay addresses first."); }
    if !b.email.contains('@') { return bad("Enter a valid email address."); }
    kochukunj_remote_host::email_start(&account, b.email.trim()).await.map_err(|e| (StatusCode::BAD_GATEWAY, format!("Could not reach the account server: {e}")))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)] struct Verify { email: String, code: String }
async fn signin_verify(State(r): R, Json(b): Json<Verify>) -> Res<StatusCode> {
    let (account, signal) = r.urls();
    if account.is_empty() || signal.is_empty() { return bad("Enter the account server and relay addresses first."); }
    let session = kochukunj_remote_host::email_verify(&account, b.email.trim(), b.code.trim()).await.map_err(|e| (StatusCode::UNAUTHORIZED, e.to_string()))?;
    let cfg = kochukunj_remote_host::enroll_as(&account, &signal, &session, r.identity()).await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    r.save(&cfg, b.email.trim())?;
    r.spawn(cfg);
    Ok(StatusCode::NO_CONTENT)
}

async fn pair(State(r): R) -> Res<Json<Value>> {
    let Some(cfg) = r.config() else { return Err((StatusCode::CONFLICT, "Sign in first.".into())) };
    let url = kochukunj_remote_host::pairing_url(&cfg).await.map_err(|e| (StatusCode::BAD_GATEWAY, format!("Could not get a pairing code: {e}")))?;
    let svg = qrcode::QrCode::new(url.as_bytes()).map_err(ierr)?.render::<qrcode::render::svg::Color>().min_dimensions(240, 240).quiet_zone(true).build();
    r.rt.broker.audit_note("phone_pairing_started", json!({}));
    Ok(Json(json!({"url": url, "svg": svg, "expires_in": 120})))
}

async fn devices(State(r): R) -> Res<Json<Value>> {
    let Some(cfg) = r.config() else { return Ok(Json(json!([]))) };
    Ok(Json(kochukunj_remote_host::devices(&cfg).await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?))
}

async fn revoke(State(r): R, Path(id): Path<String>) -> Res<StatusCode> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') { return bad("bad device id"); }
    let Some(cfg) = r.config() else { return Err((StatusCode::CONFLICT, "Sign in first.".into())) };
    kochukunj_remote_host::revoke_device(&cfg, &id).await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    r.rt.broker.audit_note("phone_revoked", json!({"device": id}));
    Ok(StatusCode::NO_CONTENT)
}

async fn signout(State(r): R) -> StatusCode {
    r.forget();
    r.rt.broker.audit_note("remote_signout", json!({}));
    StatusCode::NO_CONTENT
}
