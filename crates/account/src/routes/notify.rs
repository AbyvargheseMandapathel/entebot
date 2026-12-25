//! Push notifications: phones register a token; the desktop asks for a notification of a given kind.
use crate::*;
use axum::{Json, extract::State, http::{HeaderMap, StatusCode}};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)] pub(crate) struct PushToken { token: Option<String> }
/// A paired phone tells us where to send its notifications (or, with no token, to stop).
pub(crate) async fn push_token(State(a): State<App>, h: HeaderMap, Json(b): Json<PushToken>) -> Res<StatusCode> {
    let s = session(&a, &h)?;
    let Some(dev) = s.device else { return fail(StatusCode::FORBIDDEN, "only a paired phone can do this") };
    let t = b.token.filter(|t| !t.is_empty());
    if t.as_ref().is_some_and(|t| t.len() > 4096) { return fail(StatusCode::BAD_REQUEST, "bad token"); }
    a.limit(&format!("push-token:{dev}"), 20, 3600)?;
    a.db.lock().map_err(ierr)?.execute("UPDATE devices SET push_token=?1 WHERE id=?2 AND revoked=0", params![t, dev]).map_err(ierr)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)] pub(crate) struct PushReq { host_id: String, kind: String }
/// The signed-in desktop asks for its phones to be notified. The request says only what kind of thing happened.
pub(crate) async fn push_send(State(a): State<App>, h: HeaderMap, Json(b): Json<PushReq>) -> Res<Json<Value>> {
    let s = owner_session(&a, &h)?;
    s.may_use(&b.host_id)?;
    let acct = s.account;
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
