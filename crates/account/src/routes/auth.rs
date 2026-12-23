//! Sign-in by a one-time email code. The answer is the same whether or not the address has an account.
use crate::*;
use axum::{Json, extract::State, http::StatusCode};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)] pub(crate) struct Start { email: String }
pub(crate) async fn email_start(State(a): State<App>, Client(ip): Client, Json(b): Json<Start>) -> Res<StatusCode> {
    let email = b.email.trim().to_lowercase();
    if !email.contains('@') || email.len() > 254 { return fail(StatusCode::BAD_REQUEST, "bad email"); }
    a.limit(&format!("start-ip:{ip}"), 20, 3600)?;
    a.limit(&format!("start-email:{email}"), 3, 600)?; // also stops mail bombing one address
    let code = format!("{:06}", rand::rngs::OsRng.next_u32() % 1_000_000);
    a.db.lock().map_err(ierr)?.execute("INSERT OR REPLACE INTO email_codes VALUES(?1,?2,?3,0)", params![email, digest(&code), clock() + CODE_TTL]).map_err(ierr)?;
    a.mailer.send_code(&email, &code); // same answer whether or not the account exists
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)] pub(crate) struct Verify { email: String, code: String }
pub(crate) async fn email_verify(State(a): State<App>, Client(ip): Client, Json(b): Json<Verify>) -> Res<Json<Value>> {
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
