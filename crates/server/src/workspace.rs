//! The workspace beyond one chat: group chats, pages, memory, usage and this computer's load, and the
//! browser take-over. Routes for the desktop UI (and, where the phone allowlist says so, phones).
use crate::{err, App, Res};
use axum::{extract::{Path, State}, http::StatusCode, response::IntoResponse, routing::get, Json, Router};
use serde::Deserialize;

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/api/usage", get(usage))
        .route("/api/machine", get(machine))
        .route("/api/agents/{id}/memory", get(list_memory).post(add_memory).delete(clear_memory))
        .route("/api/memory/{mid}", axum::routing::patch(edit_memory).delete(delete_memory))
        .route("/api/browser/control", get(browser_control_state).post(browser_control))
        .route("/api/teams", get(list_teams).post(create_team))
        .route("/api/teams/{id}", axum::routing::patch(edit_team).delete(delete_team))
        .route("/api/pages", get(list_pages))
        .route("/api/pages/{id}", get(get_page).delete(delete_page))
}

// ---- usage ----
#[derive(Deserialize)]
struct UsageQuery { days: Option<i64>, tz: Option<i64>, agent: Option<String> }
/// Usage over the last `days` (default 30), in the caller's `tz` (minutes east of UTC).
async fn usage(State(rt): State<App>, axum::extract::Query(q): axum::extract::Query<UsageQuery>) -> impl IntoResponse {
    Json(kochukunj_core::usage::summary(&rt.store, q.days.unwrap_or(30), q.tz.unwrap_or(0), q.agent.as_deref().filter(|a| !a.is_empty())))
}
/// This computer's CPU, memory and disk (the disk that holds KochuKunj's data), for the Usage screen's meter.
async fn machine(State(rt): State<App>) -> impl IntoResponse {
    let dir = rt.workspaces.clone();
    let v = tokio::task::spawn_blocking(move || {
        use sysinfo::{Disks, System};
        let Ok(mut sys) = System::new() else { return serde_json::json!({"error": "machine metrics are not available here"}) };
        sys.refresh_memory();
        sys.refresh_cpu_usage();
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        sys.refresh_cpu_usage();
        let disks = Disks::new_with_refreshed_list().ok();
        let here = std::path::absolute(&dir).unwrap_or(dir);
        // The disk whose mount point is the longest prefix of the data folder.
        let disk = disks.as_ref().into_iter().flat_map(|d| d.iter()).filter(|d| here.starts_with(d.mount_point())).max_by_key(|d| d.mount_point().as_os_str().len());
        serde_json::json!({
            "cpu_percent": sys.global_cpu_usage(),
            "memory_total": sys.total_memory(), "memory_available": sys.available_memory(),
            "disk_total": disk.map(|d| d.total_space()), "disk_free": disk.map(|d| d.available_space()),
            "checked_ms": kochukunj_core::store::now_ms(),
        })
    }).await.unwrap_or_default();
    Json(v)
}

// ---- memory ----
async fn list_memory(State(rt): State<App>, Path(id): Path<String>) -> impl IntoResponse { Json(rt.store.memories(&id)) }
#[derive(Deserialize)]
struct MemoryBody { text: String }
async fn add_memory(State(rt): State<App>, Path(id): Path<String>, Json(b): Json<MemoryBody>) -> Res<impl IntoResponse> {
    rt.store.agent(&id).map_err(err)?.ok_or((StatusCode::NOT_FOUND, "agent not found".to_string()))?;
    let m = kochukunj_core::memory::add(&rt, &id, &b.text, false).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok((StatusCode::CREATED, Json(m)))
}
async fn edit_memory(State(rt): State<App>, Path(mid): Path<String>, Json(b): Json<MemoryBody>) -> Res<impl IntoResponse> {
    let mut m = rt.store.memory(&mid).ok_or((StatusCode::NOT_FOUND, "memory not found".to_string()))?;
    let text = b.text.trim();
    if text.is_empty() || text.chars().count() > kochukunj_core::memory::MAX_CHARS { return Err((StatusCode::BAD_REQUEST, format!("A memory is 1 to {} characters.", kochukunj_core::memory::MAX_CHARS))); }
    if kochukunj_core::memory::looks_secret(text) { return Err((StatusCode::BAD_REQUEST, "That looks like a secret. Memories are not the place for secrets.".into())); }
    m.text = text.into(); m.updated = kochukunj_core::store::now_ms();
    rt.store.save_memory(&m).map_err(err)?;
    Ok(Json(m))
}
async fn delete_memory(State(rt): State<App>, Path(mid): Path<String>) -> Res<StatusCode> { rt.store.delete_memory(&mid).map_err(err)?; Ok(StatusCode::NO_CONTENT) }
async fn clear_memory(State(rt): State<App>, Path(id): Path<String>) -> Res<StatusCode> { rt.store.clear_memories(&id).map_err(err)?; Ok(StatusCode::NO_CONTENT) }

// ---- browser take-over ----
#[derive(Deserialize)]
struct ControlQuery { agent: String }
async fn browser_control_state(State(rt): State<App>, axum::extract::Query(q): axum::extract::Query<ControlQuery>) -> impl IntoResponse {
    Json(serde_json::json!({"taken": rt.browser_taken(&q.agent), "request": rt.browser_request(&q.agent)}))
}
#[derive(Deserialize)]
struct ControlBody { agent: String, action: String }
async fn browser_control(State(rt): State<App>, Json(b): Json<ControlBody>) -> Res<StatusCode> {
    rt.browser_control(&b.agent, &b.action).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- group chats ----
#[derive(Deserialize)]
struct TeamBody { name: Option<String>, members: Option<Vec<String>>, lead: Option<String> }
async fn list_teams(State(rt): State<App>) -> Res<impl IntoResponse> {
    let mut out = vec![];
    for t in rt.store.teams() {
        let last = rt.store.last_preview(&t.id);
        let mut v = serde_json::to_value(&t).map_err(err)?;
        v["last_text"] = serde_json::json!(last.as_ref().map(|m| m.text.chars().take(120).collect::<String>()));
        v["last_ts"] = serde_json::json!(last.map(|m| m.ts));
        out.push(v);
    }
    Ok(Json(out))
}
async fn create_team(State(rt): State<App>, Json(b): Json<TeamBody>) -> Res<impl IntoResponse> {
    let t = kochukunj_core::teams::create(&rt, b.name.as_deref().unwrap_or(""), &b.members.unwrap_or_default(), b.lead.as_deref()).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok((StatusCode::CREATED, Json(t)))
}
async fn edit_team(State(rt): State<App>, Path(id): Path<String>, Json(b): Json<TeamBody>) -> Res<impl IntoResponse> {
    let mut t = rt.store.team(&id).ok_or((StatusCode::NOT_FOUND, "group chat not found".to_string()))?;
    let (name, members, lead) = kochukunj_core::teams::validate(&rt, b.name.as_deref().unwrap_or(&t.name), &b.members.unwrap_or(t.members.clone()), b.lead.as_deref().or(Some(&t.lead)))
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    t.name = name; t.members = members; t.lead = lead;
    rt.store.save_team(&t).map_err(err)?;
    Ok(Json(t))
}
async fn delete_team(State(rt): State<App>, Path(id): Path<String>) -> Res<StatusCode> {
    kochukunj_core::teams::cancel(&rt, &id).await;
    rt.store.delete_team(&id).map_err(err)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- pages ----
#[derive(Deserialize)]
struct PagesQuery { agent: Option<String> }
async fn list_pages(State(rt): State<App>, axum::extract::Query(q): axum::extract::Query<PagesQuery>) -> impl IntoResponse {
    let names: std::collections::HashMap<String, String> = rt.store.agents().unwrap_or_default().into_iter().map(|a| (a.id, a.name)).collect();
    Json(rt.store.pages(q.agent.as_deref()).into_iter().map(|p| serde_json::json!({
        "id": p.id, "agent_id": p.agent_id, "agent": names.get(&p.agent_id).cloned().unwrap_or_else(|| "(deleted agent)".into()),
        "title": p.title, "kind": p.kind, "created": p.created, "updated": p.updated,
    })).collect::<Vec<_>>())
}
async fn get_page(State(rt): State<App>, Path(id): Path<String>) -> Res<impl IntoResponse> {
    let p = rt.store.page(&id).ok_or((StatusCode::NOT_FOUND, "page not found".to_string()))?;
    let agent = rt.store.agent(&p.agent_id).ok().flatten().map(|a| a.name).unwrap_or_default();
    let mut v = serde_json::to_value(&p).map_err(err)?;
    v["agent"] = serde_json::json!(agent);
    Ok(Json(v))
}
async fn delete_page(State(rt): State<App>, Path(id): Path<String>) -> Res<StatusCode> {
    rt.store.delete_page(&id).map_err(err)?;
    Ok(StatusCode::NO_CONTENT)
}

