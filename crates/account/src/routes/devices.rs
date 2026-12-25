//! The phones paired with a host: listing and revoking.
use crate::*;
use axum::{Json, extract::{Path, Query, State}, http::{HeaderMap, StatusCode}};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)] pub(crate) struct DevQ { host_id: String }
pub(crate) async fn list_devices(State(a): State<App>, h: HeaderMap, Query(q): Query<DevQ>) -> Res<Json<Value>> {
    let s = owner_session(&a, &h)?;
    s.may_use(&q.host_id)?;
    let acct = s.account;
    let db = a.db.lock().map_err(ierr)?;
    let mut st = db.prepare("SELECT id, name, created FROM devices WHERE account_id=?1 AND host_id=?2 AND revoked=0 ORDER BY created").map_err(ierr)?;
    let rows = st.query_map(params![acct, q.host_id], |r| Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "created": r.get::<_, i64>(2)?}))).map_err(ierr)?;
    Ok(Json(Value::Array(rows.filter_map(|r| r.ok()).collect())))
}

pub(crate) async fn revoke_device(State(a): State<App>, h: HeaderMap, Path(id): Path<String>) -> Res<StatusCode> {
    let s = owner_session(&a, &h)?;
    let db = a.db.lock().map_err(ierr)?;
    let n = db.execute("UPDATE devices SET revoked=1, epoch=epoch+1 WHERE id=?1 AND account_id=?2 AND (?3 IS NULL OR host_id=?3)", params![id, s.account, s.host]).map_err(ierr)?;
    if n == 0 { return fail(StatusCode::NOT_FOUND, "no such device"); }
    db.execute("UPDATE devices SET push_token=NULL WHERE id=?1", [&id]).map_err(ierr)?;
    db.execute("DELETE FROM sessions WHERE device_id=?1", [&id]).map_err(ierr)?;
    drop(db);
    notify_revoked(&a, &id);
    Ok(StatusCode::NO_CONTENT)
}
