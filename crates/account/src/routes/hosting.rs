//! What the hosting service (one container per customer, see crates/hosting) needs from accounts: who a session
//! belongs to, a one-use claim that signs a new container in, and forgetting a deleted server. The `/internal`
//! routes need the hosting secret; with none configured they do not exist.
use crate::*;
use axum::{Json, extract::State, http::{HeaderMap, StatusCode}};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

const CLAIM_TTL: i64 = 3600;
/// A used claim answers the same host key for this long, so a lost reply does not strand a new container.
const CLAIM_RETRY: i64 = 600;
/// A hosted server may sleep for months while it is paid for. Its session ends when the server is deleted.
const HOSTED_SESSION_TTL: i64 = 10 * 365 * 24 * 3600;

#[derive(Deserialize)] pub(crate) struct Who { session: String }
/// Only a person's own session counts: not a phone's and not a hosted server's.
pub(crate) async fn whoami(State(a): State<App>, h: HeaderMap, Json(b): Json<Who>) -> Res<Json<Value>> {
    a.hosting_ok(&h)?;
    // 403, so that 401 can only mean the hosting secret is wrong
    let s = session_of(&a, &b.session).map_err(|(c, m)| (if c == StatusCode::UNAUTHORIZED { StatusCode::FORBIDDEN } else { c }, m))?;
    if s.device.is_some() || s.host.is_some() { return fail(StatusCode::FORBIDDEN, "sign in with your email"); }
    let email: String = a.db.lock().map_err(ierr)?.query_row("SELECT email FROM accounts WHERE id=?1", [&s.account], |r| r.get(0)).map_err(ierr)?;
    Ok(Json(json!({"account_id": s.account, "email": email})))
}

#[derive(Deserialize)] pub(crate) struct NewClaim { account_id: String, host_id: Option<String> }
/// A claim for a new server, or a fresh one for a server that never managed to sign in (same `host_id`).
pub(crate) async fn new_claim(State(a): State<App>, h: HeaderMap, Json(b): Json<NewClaim>) -> Res<Json<Value>> {
    a.hosting_ok(&h)?;
    let db = a.db.lock().map_err(ierr)?;
    if db.query_row("SELECT 1 FROM accounts WHERE id=?1", [&b.account_id], |_| Ok(())).optional().map_err(ierr)?.is_none() { return fail(StatusCode::NOT_FOUND, "no such account"); }
    let host_id = b.host_id.filter(|i| !i.is_empty()).unwrap_or_else(|| token(16));
    if db.query_row("SELECT 1 FROM hosts WHERE id=?1", [&host_id], |_| Ok(())).optional().map_err(ierr)?.is_some() { return fail(StatusCode::CONFLICT, "already signed in"); }
    db.execute("DELETE FROM host_claims WHERE exp<?1 OR host_id=?2", params![clock(), host_id]).map_err(ierr)?;
    let claim = token(32);
    db.execute("INSERT INTO host_claims(hash,host_id,account_id,exp) VALUES(?1,?2,?3,?4)", params![digest(&claim), host_id, b.account_id, clock() + CLAIM_TTL]).map_err(ierr)?;
    Ok(Json(json!({"claim": claim, "host_id": host_id})))
}

#[derive(Deserialize)] pub(crate) struct Redeem { claim: String, host_pub: String }
/// Called by the new container: registers its key and answers with a session that reaches only this host.
pub(crate) async fn redeem_claim(State(a): State<App>, Client(ip): Client, Json(b): Json<Redeem>) -> Res<Json<Value>> {
    a.limit(&format!("claim-ip:{ip}"), 60, 600)?;
    let pubkey = B64.decode(&b.host_pub).map_err(|_| (StatusCode::BAD_REQUEST, "bad key".into()))?;
    if pubkey.len() != 32 { return fail(StatusCode::BAD_REQUEST, "bad key"); }
    let fp = B64.encode(Sha256::digest(&pubkey));
    let hash = digest(&b.claim);
    let mut db = a.db.lock().map_err(ierr)?;
    let tx = db.transaction().map_err(ierr)?;
    let row = tx.query_row("SELECT host_id, account_id, used_fp FROM host_claims WHERE hash=?1 AND exp>?2", params![hash, clock()],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?))).optional().map_err(ierr)?;
    let Some((host_id, account, used)) = row else { return fail(StatusCode::UNAUTHORIZED, "invalid or used claim") };
    match used {
        Some(f) if f != fp => return fail(StatusCode::UNAUTHORIZED, "invalid or used claim"),
        Some(_) => {}
        None => {
            if tx.query_row("SELECT 1 FROM hosts WHERE fp=?1 OR id=?2", params![fp, host_id], |_| Ok(())).optional().map_err(ierr)?.is_some() { return fail(StatusCode::CONFLICT, "key already registered"); }
            tx.execute("INSERT INTO hosts(id,account_id,pub,fp,hosted) VALUES(?1,?2,?3,?4,1)", params![host_id, account, b.host_pub, fp]).map_err(ierr)?;
            tx.execute("UPDATE host_claims SET used_fp=?1, exp=?2 WHERE hash=?3", params![fp, clock() + CLAIM_RETRY, hash]).map_err(ierr)?;
        }
    }
    tx.execute("DELETE FROM sessions WHERE host_id=?1", [&host_id]).map_err(ierr)?;
    let session = token(32);
    tx.execute("INSERT INTO sessions(hash,account_id,exp,host_id) VALUES(?1,?2,?3,?4)", params![digest(&session), account, clock() + HOSTED_SESSION_TTL, host_id]).map_err(ierr)?;
    let email: String = tx.query_row("SELECT email FROM accounts WHERE id=?1", [&account], |r| r.get(0)).map_err(ierr)?;
    tx.commit().map_err(ierr)?;
    Ok(Json(json!({"session": session, "host_id": host_id, "email": email})))
}

#[derive(Deserialize)] pub(crate) struct Gone { host_id: String }
/// The server was deleted: its phones, sessions and registration go with it. Only for hosted servers, so the
/// hosting secret can never remove somebody's own computer. Repeating it is harmless.
pub(crate) async fn remove_host(State(a): State<App>, h: HeaderMap, Json(b): Json<Gone>) -> Res<StatusCode> {
    a.hosting_ok(&h)?;
    let mut db = a.db.lock().map_err(ierr)?;
    let tx = db.transaction().map_err(ierr)?;
    tx.execute("DELETE FROM host_claims WHERE host_id=?1", [&b.host_id]).map_err(ierr)?;
    let hosted = tx.query_row("SELECT hosted FROM hosts WHERE id=?1", [&b.host_id], |r| r.get::<_, i64>(0)).optional().map_err(ierr)?;
    let mut phones: Vec<String> = vec![];
    match hosted {
        None => {}
        Some(0) => return fail(StatusCode::FORBIDDEN, "not a hosted server"),
        Some(_) => {
            {
                let mut st = tx.prepare("SELECT id FROM devices WHERE host_id=?1 AND revoked=0").map_err(ierr)?;
                phones.extend(st.query_map([&b.host_id], |r| r.get(0)).map_err(ierr)?.filter_map(|r| r.ok()));
            }
            for sql in ["DELETE FROM sessions WHERE host_id=?1 OR device_id IN (SELECT id FROM devices WHERE host_id=?1)",
                "UPDATE devices SET revoked=1, epoch=epoch+1, push_token=NULL WHERE host_id=?1 AND revoked=0",
                "DELETE FROM pair_codes WHERE host_id=?1", "DELETE FROM hosts WHERE id=?1"] {
                tx.execute(sql, [&b.host_id]).map_err(ierr)?;
            }
        }
    }
    tx.commit().map_err(ierr)?;
    drop(db);
    for p in &phones { notify_revoked(&a, p); }
    Ok(StatusCode::NO_CONTENT)
}

/// A phone wants to reach a hosted server: ask the hosting service to start it if it is asleep. The phone keeps
/// retrying, so a lost request is corrected by the next one.
pub(crate) fn wake(a: &App, host_id: &str) {
    let (Some(url), Some(token)) = (a.opts.hosting_url.clone(), a.opts.hosting_token.clone()) else { return };
    let (http, id) = (a.http.clone(), host_id.to_string());
    tokio::spawn(async move {
        let r = http.post(format!("{}/internal/wake", url.trim_end_matches('/'))).bearer_auth(&token).json(&json!({"host_id": id})).send().await;
        if !r.as_ref().is_ok_and(|r| r.status().is_success()) { eprintln!("account: the hosting service did not take a wake-up ({})", r.map(|r| r.status().to_string()).unwrap_or_else(|e| e.to_string())); }
    });
}
