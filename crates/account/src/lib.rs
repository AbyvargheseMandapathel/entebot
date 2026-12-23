//! Account service. Data never flows through it: it only knows who owns which host, which
//! phones are paired, and signs short tickets. Tokens and codes are stored only as hashes.
use axum::{Json, Router, extract::{ConnectInfo, FromRequestParts, Path, Query, State}, http::{HeaderMap, StatusCode, request::Parts}, routing::{delete, get, post}};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ente_remote::ticket::{EpochSource, Jwks, TICKET_LIFETIME_SECS, TicketClaims, TicketSigner, now as now_u64};
mod limits;
pub mod mail;
pub mod push;
pub use limits::RateLimiter;
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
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
    fn internal_ok(&self, h: &HeaderMap) -> Res<()> {
        let Some(want) = self.opts.internal_token.as_deref() else { return fail(StatusCode::NOT_FOUND, "not found") };
        let got = h.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
        // compare hashes so the comparison does not depend on where the strings differ
        if Sha256::digest(got.as_bytes()) == Sha256::digest(want.as_bytes()) { Ok(()) } else { fail(StatusCode::UNAUTHORIZED, "unauthorized") }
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

struct Sess { account: String, device: Option<String> }
fn session(a: &Account, h: &HeaderMap) -> Res<Sess> {
    let t = h.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).ok_or((StatusCode::UNAUTHORIZED, "sign in".to_string()))?;
    let db = a.db.lock().map_err(ierr)?;
    let r = db.query_row("SELECT account_id, device_id, exp FROM sessions WHERE hash=?1", [digest(t)], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?))).optional().map_err(ierr)?;
    match r { Some((account, device, exp)) if exp > clock() => Ok(Sess { account, device }), _ => fail(StatusCode::UNAUTHORIZED, "sign in") }
}
fn user_session(a: &Account, h: &HeaderMap) -> Res<String> {
    let s = session(a, h)?;
    if s.device.is_some() { return fail(StatusCode::FORBIDDEN, "a paired phone cannot do this"); }
    Ok(s.account)
}
fn new_session(db: &Connection, account: &str, device: Option<&str>) -> Res<String> {
    let t = token(32);
    db.execute("INSERT INTO sessions VALUES(?1,?2,?3,?4)", params![digest(&t), account, device, clock() + SESSION_TTL]).map_err(ierr)?;
    Ok(t)
}

#[derive(Deserialize)] struct Start { email: String }
async fn email_start(State(a): State<App>, Client(ip): Client, Json(b): Json<Start>) -> Res<StatusCode> {
    let email = b.email.trim().to_lowercase();
    if !email.contains('@') || email.len() > 254 { return fail(StatusCode::BAD_REQUEST, "bad email"); }
    a.limit(&format!("start-ip:{ip}"), 20, 3600)?;
    a.limit(&format!("start-email:{email}"), 3, 600)?; // also stops mail bombing one address
    let code = format!("{:06}", rand::rngs::OsRng.next_u32() % 1_000_000);
    a.db.lock().map_err(ierr)?.execute("INSERT OR REPLACE INTO email_codes VALUES(?1,?2,?3,0)", params![email, digest(&code), clock() + CODE_TTL]).map_err(ierr)?;
    a.mailer.send_code(&email, &code); // same answer whether or not the account exists
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)] struct Verify { email: String, code: String }
async fn email_verify(State(a): State<App>, Client(ip): Client, Json(b): Json<Verify>) -> Res<Json<Value>> {
    a.limit(&format!("verify-ip:{ip}"), 60, 600)?;
    let email = b.email.trim().to_lowercase();
    let db = a.db.lock().map_err(ierr)?;
    let row = db.query_row("SELECT code_hash, exp, tries FROM email_codes WHERE email=?1", [&email], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))).optional().map_err(ierr)?;
    let Some((hash, exp, tries)) = row else { return fail(StatusCode::UNAUTHORIZED, "wrong code") };
    if exp <= clock() || tries >= MAX_TRIES { db.execute("DELETE FROM email_codes WHERE email=?1", [&email]).map_err(ierr)?; return fail(StatusCode::UNAUTHORIZED, "wrong code"); }
    if hash != digest(b.code.trim()) { db.execute("UPDATE email_codes SET tries=tries+1 WHERE email=?1", [&email]).map_err(ierr)?; return fail(StatusCode::UNAUTHORIZED, "wrong code"); }
    db.execute("DELETE FROM email_codes WHERE email=?1", [&email]).map_err(ierr)?;
    let id = db.query_row("SELECT id FROM accounts WHERE email=?1", [&email], |r| r.get::<_, String>(0)).optional().map_err(ierr)?;
    let id = match id { Some(i) => i, None => { let i = token(12); db.execute("INSERT INTO accounts VALUES(?1,?2)", params![i, email]).map_err(ierr)?; i } };
    Ok(Json(json!({"session": new_session(&db, &id, None)?})))
}

#[derive(Deserialize)] struct RegHost { host_pub: String }
async fn register_host(State(a): State<App>, h: HeaderMap, Json(b): Json<RegHost>) -> Res<Json<Value>> {
    let acct = user_session(&a, &h)?;
    let pubkey = B64.decode(&b.host_pub).map_err(|_| (StatusCode::BAD_REQUEST, "bad key".into()))?;
    if pubkey.len() != 32 { return fail(StatusCode::BAD_REQUEST, "bad key"); }
    let fp = B64.encode(Sha256::digest(&pubkey));
    let db = a.db.lock().map_err(ierr)?;
    if let Some((id, owner)) = db.query_row("SELECT id, account_id FROM hosts WHERE fp=?1", [&fp], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).optional().map_err(ierr)? {
        if owner != acct { return fail(StatusCode::CONFLICT, "key already registered"); }
        return Ok(Json(json!({"host_id": id, "host_fp": fp})));
    }
    let id = token(16);
    db.execute("INSERT INTO hosts VALUES(?1,?2,?3,?4)", params![id, acct, b.host_pub, fp]).map_err(ierr)?;
    Ok(Json(json!({"host_id": id, "host_fp": fp})))
}

#[derive(Deserialize)] struct PairReq { host_id: String }
async fn pair_code(State(a): State<App>, h: HeaderMap, Json(b): Json<PairReq>) -> Res<Json<Value>> {
    let acct = user_session(&a, &h)?;
    let db = a.db.lock().map_err(ierr)?;
    let fp = db.query_row("SELECT fp FROM hosts WHERE id=?1 AND account_id=?2", params![b.host_id, acct], |r| r.get::<_, String>(0)).optional().map_err(ierr)?;
    let Some(fp) = fp else { return fail(StatusCode::NOT_FOUND, "no such host") };
    db.execute("DELETE FROM pair_codes WHERE exp<?1", [clock()]).map_err(ierr)?;
    let code = token(32);
    db.execute("INSERT INTO pair_codes VALUES(?1,?2,?3)", params![digest(&code), b.host_id, clock() + PAIR_TTL]).map_err(ierr)?;
    Ok(Json(json!({"code": code, "host_id": b.host_id, "host_fp": fp, "expires_in": PAIR_TTL})))
}

#[derive(Deserialize)] struct Redeem { code: String, device_pub: String, device_name: String }
async fn pair_redeem(State(a): State<App>, Client(ip): Client, Json(b): Json<Redeem>) -> Res<Json<Value>> {
    a.limit(&format!("redeem-ip:{ip}"), 30, 600)?;
    let dev = B64.decode(&b.device_pub).map_err(|_| (StatusCode::BAD_REQUEST, "bad key".into()))?;
    if dev.len() != 32 || b.device_name.len() > 80 { return fail(StatusCode::BAD_REQUEST, "bad request"); }
    let mut db = a.db.lock().map_err(ierr)?;
    let tx = db.transaction().map_err(ierr)?;
    // one use: the row is deleted in the same transaction that consumes it
    let row = tx.query_row("SELECT host_id, exp FROM pair_codes WHERE hash=?1", [digest(&b.code)], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).optional().map_err(ierr)?;
    let Some((host_id, exp)) = row else { return fail(StatusCode::UNAUTHORIZED, "invalid or used code") };
    tx.execute("DELETE FROM pair_codes WHERE hash=?1", [digest(&b.code)]).map_err(ierr)?;
    if exp <= clock() { tx.commit().map_err(ierr)?; return fail(StatusCode::UNAUTHORIZED, "invalid or used code"); }
    let (acct, hpub, hfp) = tx.query_row("SELECT account_id, pub, fp FROM hosts WHERE id=?1", [&host_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).map_err(ierr)?;
    let id = token(12);
    tx.execute("INSERT INTO devices(id,account_id,host_id,name,pub,fp,created) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![id, acct, host_id, b.device_name, b.device_pub, B64.encode(Sha256::digest(&dev)), clock()]).map_err(ierr)?;
    let session = new_session(&tx, &acct, Some(&id))?;
    tx.commit().map_err(ierr)?;
    Ok(Json(json!({"session": session, "device_id": id, "host": {"host_id": host_id, "host_pub": hpub, "host_fp": hfp}})))
}

async fn ticket(State(a): State<App>, h: HeaderMap, Json(b): Json<PairReq>) -> Res<Json<Value>> {
    let s = session(&a, &h)?;
    a.limit(&format!("ticket:{}", s.device.as_deref().unwrap_or(&s.account)), 120, 60)?;
    let db = a.db.lock().map_err(ierr)?;
    let host_fp = db.query_row("SELECT fp FROM hosts WHERE id=?1 AND account_id=?2", params![b.host_id, s.account], |r| r.get::<_, String>(0)).optional().map_err(ierr)?;
    let Some(host_fp) = host_fp else { return fail(StatusCode::NOT_FOUND, "no such host") };
    let iat = now_u64();
    let claims = match s.device {
        None => TicketClaims { sub: b.host_id.clone(), host: b.host_id, role: "host".into(), epoch: 0, dev: host_fp, iat, exp: iat + TICKET_LIFETIME_SECS },
        Some(d) => {
            let row = db.query_row("SELECT fp, epoch, revoked FROM devices WHERE id=?1", [&d], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))).map_err(ierr)?;
            if row.2 != 0 { return fail(StatusCode::UNAUTHORIZED, "revoked"); }
            TicketClaims { sub: d, host: b.host_id, role: "full".into(), epoch: row.1 as u64, dev: row.0, iat, exp: iat + TICKET_LIFETIME_SECS }
        }
    };
    Ok(Json(json!({"ticket": a.signer.sign(&claims), "expires_in": TICKET_LIFETIME_SECS})))
}

#[derive(Deserialize)] struct DevQ { host_id: String }
async fn list_devices(State(a): State<App>, h: HeaderMap, Query(q): Query<DevQ>) -> Res<Json<Value>> {
    let acct = user_session(&a, &h)?;
    let db = a.db.lock().map_err(ierr)?;
    let mut st = db.prepare("SELECT id, name, created FROM devices WHERE account_id=?1 AND host_id=?2 AND revoked=0 ORDER BY created").map_err(ierr)?;
    let rows = st.query_map(params![acct, q.host_id], |r| Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "created": r.get::<_, i64>(2)?}))).map_err(ierr)?;
    Ok(Json(Value::Array(rows.filter_map(|r| r.ok()).collect())))
}

async fn revoke_device(State(a): State<App>, h: HeaderMap, Path(id): Path<String>) -> Res<StatusCode> {
    let acct = user_session(&a, &h)?;
    let db = a.db.lock().map_err(ierr)?;
    let n = db.execute("UPDATE devices SET revoked=1, epoch=epoch+1 WHERE id=?1 AND account_id=?2", params![id, acct]).map_err(ierr)?;
    if n == 0 { return fail(StatusCode::NOT_FOUND, "no such device"); }
    db.execute("UPDATE devices SET push_token=NULL WHERE id=?1", [&id]).map_err(ierr)?;
    db.execute("DELETE FROM sessions WHERE device_id=?1", [&id]).map_err(ierr)?;
    drop(db);
    notify_revoked(&a, &id);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)] struct PushToken { token: Option<String> }
/// A paired phone tells us where to send its notifications (or, with no token, to stop).
async fn push_token(State(a): State<App>, h: HeaderMap, Json(b): Json<PushToken>) -> Res<StatusCode> {
    let s = session(&a, &h)?;
    let Some(dev) = s.device else { return fail(StatusCode::FORBIDDEN, "only a paired phone can do this") };
    let t = b.token.filter(|t| !t.is_empty());
    if t.as_ref().is_some_and(|t| t.len() > 4096) { return fail(StatusCode::BAD_REQUEST, "bad token"); }
    a.limit(&format!("push-token:{dev}"), 20, 3600)?;
    a.db.lock().map_err(ierr)?.execute("UPDATE devices SET push_token=?1 WHERE id=?2 AND revoked=0", params![t, dev]).map_err(ierr)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)] struct PushReq { host_id: String, kind: String }
/// The signed-in desktop asks for its phones to be notified. The request says only what kind of thing happened.
async fn push_send(State(a): State<App>, h: HeaderMap, Json(b): Json<PushReq>) -> Res<Json<Value>> {
    let acct = user_session(&a, &h)?;
    let Some(pusher) = a.opts.pusher.clone() else { return fail(StatusCode::NOT_FOUND, "push is not set up on this server") };
    let kind = push::Kind::parse(&b.kind).ok_or((StatusCode::BAD_REQUEST, "bad kind".to_string()))?;
    a.limit(&format!("push:{}", b.host_id), 60, 600)?;
    let targets: Vec<(String, String)> = {
        let db = a.db.lock().map_err(ierr)?;
        if db.query_row("SELECT 1 FROM hosts WHERE id=?1 AND account_id=?2", params![b.host_id, acct], |_| Ok(())).optional().map_err(ierr)?.is_none() {
            return fail(StatusCode::NOT_FOUND, "no such host");
        }
        let mut st = db.prepare("SELECT id, push_token FROM devices WHERE host_id=?1 AND account_id=?2 AND revoked=0 AND push_token IS NOT NULL").map_err(ierr)?;
        st.query_map(params![b.host_id, acct], |r| Ok((r.get(0)?, r.get(1)?))).map_err(ierr)?.filter_map(|r| r.ok()).collect()
    };
    let n = targets.len();
    for (dev, token) in targets {
        let (a, pusher) = (a.clone(), pusher.clone());
        tokio::spawn(async move {
            if pusher.send(token.clone(), kind).await == push::Sent::Gone && let Ok(db) = a.db.lock() {
                let _ = db.execute("UPDATE devices SET push_token=NULL WHERE id=?1 AND push_token=?2", params![dev, token]);
            }
        });
    }
    Ok(Json(json!({"phones": n})))
}

async fn jwks(State(a): State<App>) -> Json<Jwks> { Json(a.jwks()) }

/// For Signal only: every revoked phone, so a restarted Signal does not forget them.
async fn internal_revoked(State(a): State<App>, h: HeaderMap) -> Res<Json<Value>> {
    a.internal_ok(&h)?;
    let db = a.db.lock().map_err(ierr)?;
    let mut st = db.prepare("SELECT id FROM devices WHERE revoked=1").map_err(ierr)?;
    let ids: Vec<String> = st.query_map([], |r| r.get(0)).map_err(ierr)?.filter_map(|r| r.ok()).collect();
    Ok(Json(json!({"revoked": ids})))
}

pub fn router(a: App) -> Router {
    Router::new()
        .route("/v1/auth/email/start", post(email_start))
        .route("/v1/auth/email/verify", post(email_verify))
        .route("/v1/hosts", post(register_host))
        .route("/v1/pair/code", post(pair_code))
        .route("/v1/pair/redeem", post(pair_redeem))
        .route("/v1/ticket", post(ticket))
        .route("/v1/devices", get(list_devices))
        .route("/v1/devices/{id}", delete(revoke_device))
        .route("/v1/push/token", axum::routing::put(push_token))
        .route("/v1/push", post(push_send))
        .route("/.well-known/jwks.json", get(jwks))
        .route("/internal/revoked", get(internal_revoked))
        .route("/healthz", get(|| async { "ok" }))
        .with_state(a)
}
