//! Account service. Data never flows through it: it only knows who owns which host, which
//! phones are paired, and signs short tickets. Tokens and codes are stored only as hashes.
use axum::{Router, extract::{ConnectInfo, FromRequestParts}, http::{HeaderMap, StatusCode, request::Parts}, routing::{delete, get, post}};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_remote::ticket::{EpochSource, Jwks, TICKET_LIFETIME_SECS, TicketClaims, TicketSigner, now as now_u64};
mod limits;
mod routes;
use routes::*;
pub mod mail;
pub mod push;
pub use limits::RateLimiter;
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

const CODE_TTL: i64 = 600;
const PAIR_TTL: i64 = 120;
const SESSION_TTL: i64 = 30 * 24 * 3600;
const MAX_TRIES: i64 = 5;

pub trait Mailer: Send + Sync { fn send_code(&self, email: &str, code: &str); }

/// Deployment settings. Defaults suit tests and a single machine.
#[derive(Default, Clone)]
pub struct Options {
    /// Shared secret for the internal endpoints and for telling Signal about revocations (at least 32 characters).
    pub internal_token: Option<String>,
    /// Where Signal listens for `/internal/revoke`, e.g. `http://signal:8789` (https unless loopback).
    pub signal_url: Option<String>,
    /// Read the client address from the last `X-Forwarded-For` entry. Only behind a proxy you control.
    pub trust_proxy: bool,
    /// Sends push notifications to phones. Without one, `/v1/push` answers 404 and hosts stop asking for a while.
    pub pusher: Option<Arc<dyn push::Pusher>>,
    /// Shared secret of the hosting service (crates/hosting), separate from `internal_token`. Without it the
    /// `/internal/hosting` routes answer 404.
    pub hosting_token: Option<String>,
    /// Where the hosting service listens for `/internal/wake`.
    pub hosting_url: Option<String>,
    /// The one web origin that may sign people in from a browser: the hosting page, e.g. `https://cloud.example.com`.
    pub web_origin: Option<String>,
}

pub struct Account { db: Mutex<Connection>, signer: TicketSigner, mailer: Arc<dyn Mailer>, opts: Options, limits: RateLimiter, http: reqwest::Client }
pub type App = Arc<Account>;
type Res<T> = Result<T, (StatusCode, String)>;

fn clock() -> i64 { now_u64() as i64 }
/// Who is calling, for rate limits. Behind a trusted proxy that is the last `X-Forwarded-For` entry
/// (the one the proxy itself added); otherwise the socket address.
struct Client(String);
impl FromRequestParts<App> for Client {
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(parts: &mut Parts, a: &App) -> Result<Self, Self::Rejection> {
        let fwd = a.opts.trust_proxy.then(|| parts.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit(',').next()).map(|s| s.trim().to_string())).flatten();
        Ok(Client(fwd.or_else(|| parts.extensions.get::<ConnectInfo<std::net::SocketAddr>>().map(|c| c.0.ip().to_string())).unwrap_or_else(|| "unknown".into())))
    }
}

impl Account {
    fn limit(&self, key: &str, max: usize, secs: u64) -> Res<()> {
        self.limits.hit(key, max, std::time::Duration::from_secs(secs)).map_err(|wait| (StatusCode::TOO_MANY_REQUESTS, format!("Too many attempts. Try again in {wait} seconds.")))
    }
    fn internal_ok(&self, h: &HeaderMap) -> Res<()> { Self::secret_ok(self.opts.internal_token.as_deref(), h) }
    fn hosting_ok(&self, h: &HeaderMap) -> Res<()> { Self::secret_ok(self.opts.hosting_token.as_deref(), h) }
    fn secret_ok(want: Option<&str>, h: &HeaderMap) -> Res<()> {
        let Some(want) = want else { return fail(StatusCode::NOT_FOUND, "not found") };
        let got = h.get("authorization").and_then(|v| v.to_str().ok());
        if kochukunj_remote::secret::bearer_matches(got, want) { Ok(()) } else { fail(StatusCode::UNAUTHORIZED, "unauthorized") }
    }
}

/// Tell Signal to drop a revoked phone now. Retried a few times; Signal also pulls the full list
/// periodically, so a missed push is corrected within a minute.
fn notify_revoked(a: &App, sub: &str) {
    let (Some(url), Some(token)) = (a.opts.signal_url.clone(), a.opts.internal_token.clone()) else { return };
    let (http, sub) = (a.http.clone(), sub.to_string());
    tokio::spawn(async move {
        for wait in [0u64, 1, 3, 10] {
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            let ok = http.post(format!("{}/internal/revoke", url.trim_end_matches('/'))).bearer_auth(&token).json(&json!({"sub": sub})).send().await.is_ok_and(|r| r.status().is_success());
            if ok { return; }
        }
        eprintln!("account: could not tell Signal about a revoked phone; it will learn on its next sync");
    });
}

fn fail<T>(c: StatusCode, m: &str) -> Res<T> { Err((c, m.into())) }
fn ierr(e: impl std::fmt::Display) -> (StatusCode, String) { (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()) }
fn digest(s: &str) -> String { B64.encode(Sha256::digest(s.as_bytes())) }
fn token(n: usize) -> String { let mut b = vec![0u8; n]; rand::rngs::OsRng.fill_bytes(&mut b); B64.encode(b) }

impl Account {
    pub fn open(path: &str, mailer: Arc<dyn Mailer>) -> rusqlite::Result<App> { Self::open_with(path, mailer, Options::default()) }

    pub fn open_with(path: &str, mailer: Arc<dyn Mailer>, opts: Options) -> rusqlite::Result<App> {
        let db = if path == ":memory:" { Connection::open_in_memory()? } else { Connection::open(path)? };
        db.execute_batch("
          CREATE TABLE IF NOT EXISTS accounts(id TEXT PRIMARY KEY, email TEXT UNIQUE NOT NULL);
          CREATE TABLE IF NOT EXISTS email_codes(email TEXT PRIMARY KEY, code_hash TEXT NOT NULL, exp INTEGER NOT NULL, tries INTEGER NOT NULL);
          CREATE TABLE IF NOT EXISTS sessions(hash TEXT PRIMARY KEY, account_id TEXT NOT NULL, device_id TEXT, exp INTEGER NOT NULL);
          CREATE TABLE IF NOT EXISTS hosts(id TEXT PRIMARY KEY, account_id TEXT NOT NULL, pub TEXT NOT NULL, fp TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS pair_codes(hash TEXT PRIMARY KEY, host_id TEXT NOT NULL, exp INTEGER NOT NULL);
          CREATE TABLE IF NOT EXISTS devices(id TEXT PRIMARY KEY, account_id TEXT NOT NULL, host_id TEXT NOT NULL, name TEXT NOT NULL,
            pub TEXT NOT NULL, fp TEXT NOT NULL, epoch INTEGER NOT NULL DEFAULT 0, revoked INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL);
          CREATE TABLE IF NOT EXISTS kv(key TEXT PRIMARY KEY, value TEXT NOT NULL);
        ")?;
        // Added later: databases from before push notifications get the column on first start.
        if db.prepare("SELECT push_token FROM devices LIMIT 0").is_err() { db.execute_batch("ALTER TABLE devices ADD COLUMN push_token TEXT")?; }
        // Added later: hosted servers. Their sessions name the one host they may act for.
        if db.prepare("SELECT host_id FROM sessions LIMIT 0").is_err() { db.execute_batch("ALTER TABLE sessions ADD COLUMN host_id TEXT")?; }
        if db.prepare("SELECT hosted FROM hosts LIMIT 0").is_err() { db.execute_batch("ALTER TABLE hosts ADD COLUMN hosted INTEGER NOT NULL DEFAULT 0")?; }
        db.execute_batch("CREATE TABLE IF NOT EXISTS host_claims(hash TEXT PRIMARY KEY, host_id TEXT NOT NULL, account_id TEXT NOT NULL, exp INTEGER NOT NULL, used_fp TEXT)")?;
        // The signing key is created once and kept, so a restart does not invalidate every ticket.
        let saved = db.query_row("SELECT value FROM kv WHERE key='ticket_signing_key'", [], |r| r.get::<_, String>(0)).optional()?
            .and_then(|v| B64.decode(v).ok()).and_then(|b| TicketSigner::from_secret(&b).ok());
        let signer = match saved {
            Some(s) => s,
            None => {
                let mut secret = [0u8; 32];
                loop { rand::rngs::OsRng.fill_bytes(&mut secret); if let Ok(s) = TicketSigner::from_secret(&secret) { db.execute("INSERT OR REPLACE INTO kv VALUES('ticket_signing_key', ?1)", [B64.encode(secret)])?; break s; } }
            }
        };
        let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build().unwrap_or_default();
        Ok(Arc::new(Account { db: Mutex::new(db), signer, mailer, opts, limits: RateLimiter::default(), http }))
    }
    pub fn jwks(&self) -> Jwks { self.signer.jwks() }
}

/// Signal and hosts ask this whether a ticket's subject is still allowed.
impl EpochSource for Account {
    fn min_epoch(&self, sub: &str) -> Option<u64> {
        let db = self.db.lock().ok()?;
        if let Some((e, r)) = db.query_row("SELECT epoch, revoked FROM devices WHERE id=?1", [sub], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).optional().ok()? {
            return if r == 0 { Some(e as u64) } else { None };
        }
        db.query_row("SELECT 1 FROM hosts WHERE id=?1", [sub], |_| Ok(())).optional().ok()?.map(|_| 0)
    }
}

struct Sess { account: String, device: Option<String>, host: Option<String> }
impl Sess {
    /// A hosted server's session reaches its own host only, not the owner's other computers.
    fn may_use(&self, host_id: &str) -> Res<()> {
        if self.host.as_deref().is_some_and(|h| h != host_id) { return fail(StatusCode::NOT_FOUND, "no such host"); }
        Ok(())
    }
}
fn session(a: &Account, h: &HeaderMap) -> Res<Sess> {
    let t = h.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).ok_or((StatusCode::UNAUTHORIZED, "sign in".to_string()))?;
    session_of(a, t)
}
fn session_of(a: &Account, t: &str) -> Res<Sess> {
    let db = a.db.lock().map_err(ierr)?;
    let r = db.query_row("SELECT account_id, device_id, exp, host_id FROM sessions WHERE hash=?1", [digest(t)], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<String>>(3)?))).optional().map_err(ierr)?;
    match r { Some((account, device, exp, host)) if exp > clock() => Ok(Sess { account, device, host }), _ => fail(StatusCode::UNAUTHORIZED, "sign in") }
}
/// The signed-in owner, or a hosted server acting for its own host (check it with `may_use`).
fn owner_session(a: &Account, h: &HeaderMap) -> Res<Sess> {
    let s = session(a, h)?;
    if s.device.is_some() { return fail(StatusCode::FORBIDDEN, "a paired phone cannot do this"); }
    Ok(s)
}
fn user_session(a: &Account, h: &HeaderMap) -> Res<String> {
    let s = session(a, h)?;
    if s.device.is_some() { return fail(StatusCode::FORBIDDEN, "a paired phone cannot do this"); }
    if s.host.is_some() { return fail(StatusCode::FORBIDDEN, "a hosted server cannot do this"); }
    Ok(s.account)
}
fn new_session(db: &Connection, account: &str, device: Option<&str>) -> Res<String> {
    let t = token(32);
    db.execute("INSERT INTO sessions(hash,account_id,device_id,exp) VALUES(?1,?2,?3,?4)", params![digest(&t), account, device, clock() + SESSION_TTL]).map_err(ierr)?;
    Ok(t)
}

/// Lets the hosting page, and no other site, call the sign-in routes from a browser. Nothing here uses cookies.
async fn cors(axum::extract::State(a): axum::extract::State<App>, req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    use axum::{http::{HeaderValue, Method, header}, response::IntoResponse};
    let ok = req.uri().path().starts_with("/v1/auth/") && a.opts.web_origin.is_some() && req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) == a.opts.web_origin.as_deref();
    if !ok { return next.run(req).await; }
    let mut res = if req.method() == Method::OPTIONS { StatusCode::NO_CONTENT.into_response() } else { next.run(req).await };
    let h = res.headers_mut();
    if let Some(v) = a.opts.web_origin.as_deref().and_then(|o| HeaderValue::from_str(o).ok()) { h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v); }
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("POST"));
    h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("content-type"));
    h.insert(header::VARY, HeaderValue::from_static("origin"));
    res
}

pub fn router(a: App) -> Router {
    Router::new()
        .route("/v1/auth/email/start", post(auth::email_start))
        .route("/v1/auth/email/verify", post(auth::email_verify))
        .route("/v1/hosts", post(hosts::register_host))
        .route("/v1/pair/code", post(hosts::pair_code))
        .route("/v1/pair/redeem", post(hosts::pair_redeem))
        .route("/v1/ticket", post(hosts::ticket))
        .route("/v1/devices", get(devices::list_devices))
        .route("/v1/devices/{id}", delete(devices::revoke_device))
        .route("/v1/push/token", axum::routing::put(notify::push_token))
        .route("/v1/push", post(notify::push_send))
        .route("/.well-known/jwks.json", get(internal::jwks))
        .route("/v1/hosts/claim", post(hosting::redeem_claim))
        .route("/internal/hosting/whoami", post(hosting::whoami))
        .route("/internal/hosting/claim", post(hosting::new_claim))
        .route("/internal/hosting/remove", post(hosting::remove_host))
        .route("/internal/revoked", get(internal::internal_revoked))
        .route("/healthz", get(|| async { "ok" }))
        .layer(axum::middleware::from_fn_with_state(a.clone(), cors))
        .with_state(a)
}
