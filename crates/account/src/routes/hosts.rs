//! Hosts (desktops), pairing codes, redeeming a code on a phone, and the short tickets for Signal.
use crate::*;
use axum::{Json, extract::State, http::{HeaderMap, StatusCode}};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)] pub(crate) struct RegHost { host_pub: String }
pub(crate) async fn register_host(State(a): State<App>, h: HeaderMap, Json(b): Json<RegHost>) -> Res<Json<Value>> {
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
    db.execute("INSERT INTO hosts(id,account_id,pub,fp) VALUES(?1,?2,?3,?4)", params![id, acct, b.host_pub, fp]).map_err(ierr)?;
    Ok(Json(json!({"host_id": id, "host_fp": fp})))
}

#[derive(Deserialize)] pub(crate) struct PairReq { host_id: String }
pub(crate) async fn pair_code(State(a): State<App>, h: HeaderMap, Json(b): Json<PairReq>) -> Res<Json<Value>> {
    let s = owner_session(&a, &h)?;
    s.may_use(&b.host_id)?;
    let acct = s.account;
    let db = a.db.lock().map_err(ierr)?;
    let fp = db.query_row("SELECT fp FROM hosts WHERE id=?1 AND account_id=?2", params![b.host_id, acct], |r| r.get::<_, String>(0)).optional().map_err(ierr)?;
    let Some(fp) = fp else { return fail(StatusCode::NOT_FOUND, "no such host") };
    db.execute("DELETE FROM pair_codes WHERE exp<?1", [clock()]).map_err(ierr)?;
    let code = token(32);
    db.execute("INSERT INTO pair_codes VALUES(?1,?2,?3)", params![digest(&code), b.host_id, clock() + PAIR_TTL]).map_err(ierr)?;
    Ok(Json(json!({"code": code, "host_id": b.host_id, "host_fp": fp, "expires_in": PAIR_TTL})))
}

#[derive(Deserialize)] pub(crate) struct Redeem { code: String, device_pub: String, device_name: String }
pub(crate) async fn pair_redeem(State(a): State<App>, Client(ip): Client, Json(b): Json<Redeem>) -> Res<Json<Value>> {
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

pub(crate) async fn ticket(State(a): State<App>, h: HeaderMap, Json(b): Json<PairReq>) -> Res<Json<Value>> {
    let s = session(&a, &h)?;
    s.may_use(&b.host_id)?;
    a.limit(&format!("ticket:{}", s.device.as_deref().unwrap_or(&s.account)), 120, 60)?;
    let db = a.db.lock().map_err(ierr)?;
    let host_fp = db.query_row("SELECT fp, hosted FROM hosts WHERE id=?1 AND account_id=?2", params![b.host_id, s.account], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0))).optional().map_err(ierr)?;
    let Some((host_fp, hosted)) = host_fp else { return fail(StatusCode::NOT_FOUND, "no such host") };
    let iat = now_u64();
    let claims = match s.device {
        None => TicketClaims { sub: b.host_id.clone(), host: b.host_id, role: "host".into(), epoch: 0, dev: host_fp, iat, exp: iat + TICKET_LIFETIME_SECS },
        Some(d) => {
            let row = db.query_row("SELECT fp, epoch, revoked FROM devices WHERE id=?1", [&d], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))).map_err(ierr)?;
            if row.2 != 0 { return fail(StatusCode::UNAUTHORIZED, "revoked"); }
            if hosted { hosting::wake(&a, &b.host_id); }
            TicketClaims { sub: d, host: b.host_id, role: "full".into(), epoch: row.1 as u64, dev: row.0, iat, exp: iat + TICKET_LIFETIME_SECS }
        }
    };
    Ok(Json(json!({"ticket": a.signer.sign(&claims), "expires_in": TICKET_LIFETIME_SECS})))
}
