//! Public keys, and what only Signal may read (with the shared secret).
use crate::*;
use axum::{Json, extract::State, http::HeaderMap};
use serde_json::{Value, json};

pub(crate) async fn jwks(State(a): State<App>) -> Json<Jwks> { Json(a.jwks()) }

/// For Signal only: every revoked phone, so a restarted Signal does not forget them.
pub(crate) async fn internal_revoked(State(a): State<App>, h: HeaderMap) -> Res<Json<Value>> {
    a.internal_ok(&h)?;
    let db = a.db.lock().map_err(ierr)?;
    let mut st = db.prepare("SELECT id FROM devices WHERE revoked=1").map_err(ierr)?;
    let ids: Vec<String> = st.query_map([], |r| r.get(0)).map_err(ierr)?.filter_map(|r| r.ok()).collect();
    Ok(Json(json!({"revoked": ids})))
}
