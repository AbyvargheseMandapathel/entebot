pub use axum::Router as AxumRouter;
pub mod remote;
pub mod extensions;
mod workspace;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{sse::{Event as Sse, KeepAlive}, IntoResponse},
    routing::get,
    Json, Router,
};
use ente_core::backends::BACKENDS;
use ente_core::{provider::Provider, runtime::Runtime, store::Store};
use serde::Deserialize;
use std::{convert::Infallible, sync::Arc};
use tokio_stream::{wrappers::BroadcastStream, StreamExt};

pub type App = Arc<Runtime>;
pub(crate) type Res<T> = Result<T, (StatusCode, String)>;
pub(crate) fn err<E: std::fmt::Display>(e: E) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

#[derive(Deserialize)]
struct NewAgent { name: String, instructions: Option<String>, backend: Option<String>, command: Option<String>, workspace: Option<String>, model: Option<String>, access: Option<String>, avatar: Option<String>, browser: Option<bool>, fallbacks: Option<Vec<ente_core::Fallback>>, fallback_ask: Option<bool>, connectors: Option<Vec<String>>, skills: Option<Vec<String>> }
#[derive(Deserialize)]
struct EditAgent { name: Option<String>, instructions: Option<String>, backend: Option<String>, command: Option<String>, workspace: Option<String>, model: Option<String>, access: Option<String>, avatar: Option<String>, browser: Option<bool>, fallbacks: Option<Vec<ente_core::Fallback>>, fallback_ask: Option<bool>, connectors: Option<Vec<String>>, skills: Option<Vec<String>> }
#[derive(Deserialize)]
struct Decision { option_id: Option<String> }

/// The avatar is a small JSON object of plain strings; the UI validates the values against its own lists.
fn valid_avatar(a: &str) -> Res<()> {
    let ok = a.is_empty() || (a.len() <= 200 && serde_json::from_str::<std::collections::HashMap<String, String>>(a).is_ok());
    if ok { Ok(()) } else { Err((StatusCode::BAD_REQUEST, "avatar must be a small JSON object of strings".into())) }
}

/// Only connectors and skills that exist.
fn valid_connectors(rt: &App, v: &[String]) -> Res<Vec<String>> {
    let have = rt.store.connectors();
    if let Some(x) = v.iter().find(|x| !have.iter().any(|k| &k.id == *x)) { return Err((StatusCode::BAD_REQUEST, format!("unknown connector `{x}`"))); }
    let mut out = v.to_vec(); out.dedup(); Ok(out)
}
fn valid_skills(rt: &App, v: &[String]) -> Res<Vec<String>> {
    let have = ente_core::skills::list(&rt.skills_dir());
    if let Some(x) = v.iter().find(|x| !have.iter().any(|s| &s.slug == *x)) { return Err((StatusCode::BAD_REQUEST, format!("unknown skill `{x}`"))); }
    let mut out = v.to_vec(); out.dedup(); Ok(out)
}

/// At most 15 fallbacks, each on a real backend.
fn valid_fallbacks(v: &[ente_core::Fallback]) -> Res<()> {
    if v.len() > ente_core::MAX_FALLBACKS { return Err((StatusCode::BAD_REQUEST, format!("at most {} fallback models", ente_core::MAX_FALLBACKS))); }
    if let Some(f) = v.iter().find(|f| f.backend != "default" && !BACKENDS.iter().any(|x| x.id == f.backend)) {
        return Err((StatusCode::BAD_REQUEST, format!("unknown backend `{}` in a fallback", f.backend)));
    }
    Ok(())
}

fn valid_access(a: &str) -> Res<()> {
    if a == "full" || a == "ask" { Ok(()) } else { Err((StatusCode::BAD_REQUEST, format!("unknown access level `{a}`"))) }
}
#[derive(Deserialize)]
struct NewMessage { text: String }

/// Each agent plus its latest message, for the sidebar preview.
async fn list_agents(State(rt): State<App>) -> Res<impl IntoResponse> {
    let mut out = vec![];
    for a in rt.store.agents().map_err(err)? {
        let last = rt.store.last_preview(&a.id);
        let mut v = serde_json::to_value(&a).map_err(err)?;
        v["last_text"] = serde_json::json!(last.as_ref().map(|m| m.text.chars().take(120).collect::<String>()));
        v["last_ts"] = serde_json::json!(last.map(|m| m.ts));
        out.push(v);
    }
    Ok(Json(out))
}
async fn create_agent(State(rt): State<App>, Json(b): Json<NewAgent>) -> Res<impl IntoResponse> {
    let backend = b.backend.unwrap_or_else(|| "default".into());
    if backend != "default" && !BACKENDS.iter().any(|x| x.id == backend) {
        return Err((StatusCode::BAD_REQUEST, format!("unknown backend `{backend}`")));
    }
    let id_dir = rt.workspaces.join(b.name.chars().filter(|c| c.is_alphanumeric() || *c == '-').collect::<String>().to_lowercase()
        + "-" + &uuid_suffix());
    let workspace = match b.workspace.filter(|w| !w.trim().is_empty()) {
        Some(w) => std::path::PathBuf::from(w.trim()),
        None => id_dir,
    };
    let workspace = std::path::absolute(&workspace).map_err(err)?;
    std::fs::create_dir_all(&workspace).map_err(err)?;
    let ws = workspace.to_string_lossy().to_string();
    let mut a = rt.store.create_agent(&b.name, &b.instructions.unwrap_or_default(), &backend, &b.command.unwrap_or_default(), &ws).map_err(err)?;
    let mut changed = false;
    if let Some(m) = b.model.filter(|m| !m.trim().is_empty()) { a.model = m.trim().to_string(); changed = true; }
    if let Some(x) = b.access { valid_access(&x)?; a.access = x; changed = true; }
    if let Some(x) = b.avatar { valid_avatar(&x)?; a.avatar = x; changed = true; }
    if let Some(x) = b.browser { a.browser = x; changed = true; }
    if let Some(x) = b.fallbacks { valid_fallbacks(&x)?; a.fallbacks = x; changed = true; }
    if let Some(x) = b.fallback_ask { a.fallback_ask = x; changed = true; }
    if let Some(x) = b.connectors { a.connectors = valid_connectors(&rt, &x)?; changed = true; }
    if let Some(x) = b.skills { a.skills = valid_skills(&rt, &x)?; changed = true; }
    if changed { rt.store.update_agent(&a).map_err(err)?; }
    Ok(Json(a))
}
async fn edit_agent(State(rt): State<App>, Path(id): Path<String>, Json(b): Json<EditAgent>) -> Res<impl IntoResponse> {
    let mut a = rt.store.agent(&id).map_err(err)?.ok_or((StatusCode::NOT_FOUND, "agent not found".to_string()))?;
    let before = (a.backend.clone(), a.command.clone(), a.model.clone(), a.workspace.clone(), a.instructions.clone(), a.browser);
    if let Some(v) = b.name.filter(|v| !v.trim().is_empty()) { a.name = v.trim().to_string(); }
    if let Some(v) = b.instructions { a.instructions = v; }
    if let Some(v) = b.backend {
        if v != "default" && !BACKENDS.iter().any(|x| x.id == v) {
            return Err((StatusCode::BAD_REQUEST, format!("unknown backend `{v}`")));
        }
        a.backend = v;
    }
    if let Some(v) = b.command { a.command = v.trim().to_string(); }
    if let Some(v) = b.model { a.model = v.trim().to_string(); }
    if let Some(v) = b.avatar { valid_avatar(&v)?; a.avatar = v; }
    if let Some(v) = b.fallbacks { valid_fallbacks(&v)?; a.fallbacks = v; } // read per turn: no new session needed
    if let Some(v) = b.fallback_ask { a.fallback_ask = v; }
    if let Some(v) = b.browser { a.browser = v; } // MCP servers are fixed at session start: reset below
    if let Some(v) = b.access { valid_access(&v)?; a.access = v; } // read per turn: no new session needed
    // Connectors and skills keep the session: the driver restarts (tools are listed at start) and the
    // next turn tells the agent what changed.
    let setup_before = (a.connectors.clone(), a.skills.clone());
    if let Some(v) = b.connectors { a.connectors = valid_connectors(&rt, &v)?; }
    if let Some(v) = b.skills { a.skills = valid_skills(&rt, &v)?; }
    let setup_changed = setup_before != (a.connectors.clone(), a.skills.clone());
    if let Some(v) = b.workspace.filter(|v| !v.trim().is_empty()) {
        let p = std::path::absolute(v.trim()).map_err(err)?;
        std::fs::create_dir_all(&p).map_err(err)?;
        a.workspace = p.to_string_lossy().to_string();
    }
    // Any change that affects the provider session starts a fresh one.
    if before != (a.backend.clone(), a.command.clone(), a.model.clone(), a.workspace.clone(), a.instructions.clone(), a.browser) {
        a.session_id.clear();
        rt.reset(&a.id).await;
    } else if setup_changed {
        rt.reset(&a.id).await;
    }
    rt.store.update_agent(&a).map_err(err)?;
    Ok(Json(a))
}
fn uuid_suffix() -> String {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| format!("{:x}", d.as_millis())).unwrap_or_default()
}
/// Is there a browser window to give agents (desktop app only)?
async fn browser_status(State(rt): State<App>) -> impl IntoResponse {
    Json(serde_json::json!({"available": rt.browser().is_some()}))
}
/// The web UI reports where its browser panel is, so the native view can sit on top of it.
#[derive(Deserialize)]
struct Layout { agent: String, browser: Option<String>, visible: bool, x: Option<f64>, y: Option<f64>, width: Option<f64>, height: Option<f64> }
async fn browser_layout(State(rt): State<App>, Json(l): Json<Layout>) -> Res<StatusCode> {
    let b = rt.browser().ok_or((StatusCode::CONFLICT, "the browser is only available in the desktop app".to_string()))?;
    let bounds = match (l.visible, l.x, l.y, l.width, l.height) {
        (true, Some(x), Some(y), Some(width), Some(height)) => Some(ente_core::browser::Bounds { x, y, width, height }),
        _ => None,
    };
    b.set_layout(&l.agent, l.browser.as_deref().unwrap_or("main"), bounds).await.map_err(err)?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
struct StateQuery { agent: String, browser: Option<String> }
async fn browser_state(State(rt): State<App>, axum::extract::Query(q): axum::extract::Query<StateQuery>) -> impl IntoResponse {
    let cur = match rt.browser_for(&q.agent, q.browser.as_deref().unwrap_or("main")) { Some(b) => b.current().await, None => None };
    Json(serde_json::json!({"url": cur.as_ref().map(|c| c.0.clone()), "title": cur.map(|c| c.1)}))
}
/// The browsers an agent has open, for the panel's tab strip.
async fn browser_list(State(rt): State<App>, axum::extract::Query(q): axum::extract::Query<StateQuery>) -> impl IntoResponse {
    Json(match rt.browser() { Some(h) => h.list(&q.agent).await, None => vec![] })
}
/// A PNG preview of one open browser, for the panel's cards.
async fn browser_shot(State(rt): State<App>, axum::extract::Query(q): axum::extract::Query<StateQuery>) -> axum::response::Response {
    let name = q.browser.as_deref().unwrap_or("main");
    let Some(h) = rt.browser() else { return StatusCode::NOT_FOUND.into_response() };
    if !h.list(&q.agent).await.iter().any(|i| i.name == name) { return StatusCode::NOT_FOUND.into_response(); }
    match h.for_agent(&q.agent, name).screenshot().await {
        Ok(png) => ([(axum::http::header::CONTENT_TYPE, "image/png"), (axum::http::header::CACHE_CONTROL, "no-store")], png).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    }
}
#[derive(Deserialize)]
struct CloseBrowser { agent: String, browser: String }
async fn browser_close(State(rt): State<App>, Json(c): Json<CloseBrowser>) -> Res<StatusCode> {
    let h = rt.browser().ok_or((StatusCode::CONFLICT, "the browser is only available in the desktop app".to_string()))?;
    h.close(&c.agent, &c.browser).await.map_err(err)?;
    Ok(StatusCode::NO_CONTENT)
}
/// The user's own address bar and buttons: `go` (with `url`), `back`, `forward`, `reload`.
#[derive(Deserialize)]
struct Go { agent: String, browser: Option<String>, action: String, url: Option<String> }
async fn browser_go(State(rt): State<App>, Json(g): Json<Go>) -> Res<StatusCode> {
    let b = rt.browser_for(&g.agent, g.browser.as_deref().unwrap_or("main")).ok_or((StatusCode::CONFLICT, "the browser is only available in the desktop app".to_string()))?;
    match g.action.as_str() {
        "go" => {
            let url = g.url.as_deref().and_then(ente_core::browser::http_url).ok_or((StatusCode::BAD_REQUEST, "enter an http or https address".to_string()))?;
            b.navigate(&url).await.map_err(err)?;
        }
        "back" => { b.eval("history.back()").await.map_err(err)?; }
        "forward" => { b.eval("history.forward()").await.map_err(err)?; }
        "reload" => { b.eval("location.reload()").await.map_err(err)?; }
        other => return Err((StatusCode::BAD_REQUEST, format!("unknown action `{other}`"))),
    }
    Ok(StatusCode::NO_CONTENT)
}
/// MCP endpoint (Streamable HTTP, JSON replies). The path token says which agent is calling.
async fn mcp(State(rt): State<App>, Path(token): Path<String>, Json(req): Json<serde_json::Value>) -> axum::response::Response {
    let Some(agent) = rt.agent_for_token(&token) else { return StatusCode::NOT_FOUND.into_response() };
    match ente_core::browser::handle_mcp(&rt, &agent, req).await {
        Some(r) => Json(r).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}
async fn backends(State(rt): State<App>) -> impl IntoResponse {
    // An API provider is usable once its key is saved (or when it needs none).
    let mut list = serde_json::to_value(ente_core::backends::catalog()).unwrap_or_default();
    for b in list.as_array_mut().into_iter().flatten() {
        // Anthropic needs its key; the OpenAI-compatible backend checks the chosen preset per agent.
        if b["id"] == "anthropic" { b["installed"] = rt.store.has_secret("anthropic").into(); }
    }
    Json(list)
}
/// Which providers have a key saved, and how the Claude SDK signs in. Never returns a key.
async fn credentials(State(rt): State<App>) -> impl IntoResponse {
    let providers: Vec<_> = ente_core::chat::PROVIDERS.iter().map(|p| serde_json::json!({
        "id": p.id, "label": p.label, "needs_key": p.needs_key,
        "set": rt.store.has_secret(p.id),
        "base_url": if p.id == "custom" { rt.store.setting(&ente_core::chat::url_setting("custom")).unwrap_or_default() } else { p.base.to_string() },
    })).collect();
    Json(serde_json::json!({"claude_auth": rt.claude_auth(), "providers": providers, "encrypted": rt.store.encrypted()}))
}
#[derive(Deserialize)]
struct CredBody { key: Option<String>, base_url: Option<String> }
async fn set_credential(State(rt): State<App>, Path(id): Path<String>, Json(b): Json<CredBody>) -> Result<StatusCode, (StatusCode, String)> {
    if ente_core::chat::provider(&id).is_none() { return Err((StatusCode::NOT_FOUND, "unknown provider".into())); }
    if let Some(k) = b.key { let k = k.trim(); if !k.is_empty() { rt.store.set_secret(&id, k).map_err(err)?; } }
    if let (true, Some(u)) = (id == "custom", b.base_url) {
        let u = u.trim();
        if !u.is_empty() && !(u.starts_with("http://") || u.starts_with("https://")) { return Err((StatusCode::BAD_REQUEST, "the base URL must start with http:// or https://".into())); }
        rt.store.set_setting(&ente_core::chat::url_setting("custom"), u).map_err(err)?;
    }
    rt.reset_all().await;
    Ok(StatusCode::NO_CONTENT)
}
async fn delete_credential(State(rt): State<App>, Path(id): Path<String>) -> Result<StatusCode, (StatusCode, String)> {
    rt.store.delete_secret(&id).map_err(err)?;
    rt.reset_all().await;
    Ok(StatusCode::NO_CONTENT)
}
/// Scheduled tasks. A prompt may contain `{{secret:NAME}}`; the value is filled in from the vault when it runs.
async fn list_tasks(State(rt): State<App>) -> impl IntoResponse { Json(rt.store.tasks()) }
#[derive(Deserialize)]
struct NewTask { agent_id: String, name: String, prompt: String, schedule: String, #[serde(default)] tz: i64 }
async fn create_task(State(rt): State<App>, Json(b): Json<NewTask>) -> Res<Json<ente_core::store::Task>> {
    let bad = |m: &str| (StatusCode::BAD_REQUEST, m.to_string());
    if rt.store.agent(&b.agent_id).map_err(err)?.is_none() { return Err((StatusCode::NOT_FOUND, "agent not found".into())); }
    if b.name.trim().is_empty() || b.prompt.trim().is_empty() { return Err(bad("a task needs a name and a prompt")); }
    let next_run = ente_core::schedule::next_run(&b.schedule, b.tz, ente_core::store::now_ms()).ok_or_else(|| bad("the schedule must be every:<minutes>, daily:HH:MM or weekdays:HH:MM"))?;
    let t = ente_core::store::Task { id: format!("t{}", uuid_suffix()), agent_id: b.agent_id, name: b.name.trim().into(), prompt: b.prompt, schedule: b.schedule, tz: b.tz, enabled: true, next_run, last_run: 0, last_status: String::new() };
    rt.store.add_task(&t).map_err(err)?;
    Ok(Json(t))
}
#[derive(Deserialize)]
struct TaskPatch { enabled: bool }
async fn patch_task(State(rt): State<App>, Path(id): Path<String>, Json(b): Json<TaskPatch>) -> Res<StatusCode> {
    let t = rt.store.task(&id).ok_or((StatusCode::NOT_FOUND, "task not found".to_string()))?;
    let next = ente_core::schedule::next_run(&t.schedule, t.tz, ente_core::store::now_ms()).unwrap_or(t.next_run);
    rt.store.set_task_enabled(&id, b.enabled, next).map_err(err)?;
    Ok(StatusCode::NO_CONTENT)
}
async fn delete_task(State(rt): State<App>, Path(id): Path<String>) -> Res<StatusCode> { rt.store.delete_task(&id).map_err(err)?; Ok(StatusCode::NO_CONTENT) }
async fn run_task(State(rt): State<App>, Path(id): Path<String>) -> Res<StatusCode> {
    if rt.store.task(&id).is_none() { return Err((StatusCode::NOT_FOUND, "task not found".into())); }
    rt.run_task(&id).await.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(StatusCode::ACCEPTED)
}
/// The vault: names only. A value goes in with PUT and never comes back out over HTTP.
async fn vault_names(State(rt): State<App>) -> impl IntoResponse { Json(serde_json::json!({"names": rt.store.vault_names(), "encrypted": rt.store.encrypted()})) }
#[derive(Deserialize)]
struct VaultBody { value: String }
async fn put_vault(State(rt): State<App>, Path(name): Path<String>, Json(b): Json<VaultBody>) -> Res<StatusCode> {
    if b.value.is_empty() { return Err((StatusCode::BAD_REQUEST, "the value is empty".into())); }
    rt.store.put_vault(&name, &b.value).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}
async fn delete_vault(State(rt): State<App>, Path(name): Path<String>) -> Res<StatusCode> { rt.store.delete_vault(&name).map_err(err)?; Ok(StatusCode::NO_CONTENT) }
#[derive(Deserialize)]
struct AuthBody { mode: String }
async fn set_claude_auth(State(rt): State<App>, Json(b): Json<AuthBody>) -> Result<StatusCode, (StatusCode, String)> {
    if b.mode != "apikey" && b.mode != "account" { return Err((StatusCode::BAD_REQUEST, "mode must be apikey or account".into())); }
    rt.store.set_setting("claude.auth", &b.mode).map_err(err)?;
    rt.reset_all().await;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
struct ModelsQuery { command: Option<String>, refresh: Option<bool> }
async fn models(State(rt): State<App>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<ModelsQuery>) -> impl IntoResponse {
    match rt.models(&id, q.command.as_deref().unwrap_or(""), q.refresh.unwrap_or(false)).await {
        Ok(m) => Json(serde_json::json!({"models": m})),
        Err(e) => Json(serde_json::json!({"models": [], "error": e.to_string()})),
    }
}
async fn install(State(rt): State<App>, Path(id): Path<String>) -> impl IntoResponse {
    match rt.install_backend(&id).await {
        Ok(log) => (StatusCode::OK, Json(serde_json::json!({"ok": true, "log": log}))),
        Err(e) => (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"ok": false, "error": e.to_string()}))),
    }
}
async fn stop_all(State(rt): State<App>) -> StatusCode {
    rt.broker.stop_all();
    if let Ok(agents) = rt.store.agents() { for a in agents { rt.cancel(&a.id).await; } }
    StatusCode::NO_CONTENT
}
async fn emergency_state(State(rt): State<App>) -> impl IntoResponse { Json(serde_json::json!({"stopped": rt.broker.is_stopped()})) }
async fn resume(State(rt): State<App>) -> StatusCode { rt.broker.resume(); StatusCode::NO_CONTENT }
async fn revoke_grants(State(rt): State<App>) -> StatusCode { rt.broker.revoke_grants(); StatusCode::NO_CONTENT }
async fn audit(State(rt): State<App>) -> impl IntoResponse {
    let (entries, intact) = rt.broker.audit_log();
    Json(serde_json::json!({"intact": intact, "entries": entries}))
}
async fn pending_permissions(State(rt): State<App>, Path(id): Path<String>) -> impl IntoResponse {
    Json(rt.broker.pending(&id))
}
async fn decide(State(rt): State<App>, Path(id): Path<String>, Json(b): Json<Decision>) -> StatusCode {
    if rt.broker.resolve(&id, b.option_id) { StatusCode::ACCEPTED } else { StatusCode::NOT_FOUND }
}
#[derive(Deserialize)]
struct EventsQuery { limit: Option<usize> }
async fn event_log(State(rt): State<App>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<EventsQuery>) -> Res<impl IntoResponse> {
    Ok(Json(rt.store.events(&id, q.limit.unwrap_or(100).min(1000)).map_err(err)?))
}
async fn cancel(State(rt): State<App>, Path(id): Path<String>) -> impl IntoResponse {
    let stopped = if ente_core::teams::is_team(&id) { ente_core::teams::cancel(&rt, &id).await } else { rt.cancel(&id).await };
    if stopped { StatusCode::ACCEPTED } else { StatusCode::CONFLICT }
}
#[derive(Deserialize)]
struct HistoryQuery { limit: Option<usize> }
async fn history(State(rt): State<App>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HistoryQuery>) -> Res<impl IntoResponse> {
    Ok(Json(rt.store.messages(&id, q.limit.unwrap_or(200).clamp(1, 5000)).map_err(err)?))
}
#[derive(Deserialize)]
struct SearchQuery { q: String }
/// Search every conversation. Each hit carries a short snippet around the match.
async fn search(State(rt): State<App>, axum::extract::Query(q): axum::extract::Query<SearchQuery>) -> Res<impl IntoResponse> {
    let needle = q.q.trim();
    if needle.chars().count() < 2 { return Ok(Json(vec![])); }
    let hits = rt.store.search(needle, 40).map_err(err)?;
    let lower = needle.to_lowercase();
    Ok(Json(hits.into_iter().map(|(m, agent)| {
        let chars: Vec<char> = m.text.chars().collect();
        let low: Vec<char> = m.text.to_lowercase().chars().collect();
        let pos = if low.len() == chars.len() { low.windows(lower.chars().count().max(1)).position(|w| w.iter().collect::<String>() == lower) } else { None }.unwrap_or(0);
        let from = pos.saturating_sub(40);
        let snippet: String = chars[from..(pos + 80).min(chars.len())].iter().collect::<String>().replace('\n', " ");
        serde_json::json!({"id": m.id, "agent_id": m.agent_id, "agent": agent, "role": m.role, "ts": m.ts, "snippet": snippet, "lead": from > 0})
    }).collect::<Vec<_>>()))
}
async fn send(State(rt): State<App>, Path(id): Path<String>, Json(b): Json<NewMessage>) -> Res<StatusCode> {
    if ente_core::teams::is_team(&id) {
        ente_core::teams::send(&rt, &id, &b.text).await.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        return Ok(StatusCode::ACCEPTED);
    }
    if rt.store.agent(&id).map_err(err)?.is_none() {
        return Err((StatusCode::NOT_FOUND, "agent not found".into()));
    }
    if ente_core::handoff::ping(&rt, &id, &b.text).await.map_err(err)? { return Ok(StatusCode::ACCEPTED); }
    rt.send(&id, &b.text).await.map_err(err)?;
    Ok(StatusCode::ACCEPTED)
}
#[derive(Deserialize)]
struct Resend { text: Option<String> }
/// Edit a message of yours (or send it again): it and everything after it are replaced by the new turn.
async fn resend(State(rt): State<App>, Path((id, mid)): Path<(String, String)>, Json(b): Json<Resend>) -> Res<StatusCode> {
    if ente_core::teams::is_team(&id) { return Err((StatusCode::CONFLICT, "messages in a group chat cannot be edited".into())); }
    let old = rt.rewind(&id, &mid).await.map_err(|e| (StatusCode::CONFLICT, e.to_string()))?;
    let text = b.text.filter(|t| !t.trim().is_empty()).unwrap_or(old.text);
    rt.send(&id, &text).await.map_err(err)?;
    Ok(StatusCode::ACCEPTED)
}
async fn events(State(rt): State<App>) -> impl IntoResponse {
    let s = BroadcastStream::new(rt.events.subscribe()).filter_map(|e| {
        let ev = e.ok()?;
        Some(Ok::<_, Infallible>(Sse::default().data(serde_json::to_string(&ev).ok()?)))
    });
    axum::response::Sse::new(s).keep_alive(KeepAlive::default())
}

/// Build the HTTP app: REST + SSE API, plus the built web UI when `web_dir` exists.
pub fn router(rt: App, web_dir: Option<std::path::PathBuf>) -> Router { router_and_remote(rt, web_dir).0 }

/// Same, also returning the phone-access manager. Call `start()` on it from inside the async runtime
/// so a computer that is signed in reconnects its paired phones at startup.
pub fn router_and_remote(rt: App, web_dir: Option<std::path::PathBuf>) -> (Router, Arc<remote::Remote>) {
    let mut app = Router::new()
        .route("/api/agents", get(list_agents).post(create_agent))
        .route("/api/agents/{id}", axum::routing::patch(edit_agent).delete(delete_agent))
        .route("/api/reset", axum::routing::post(reset_all))
        .route("/api/approval-rules", get(get_rules).put(put_rules))
        .route("/api/runs", get(list_runs))
        .route("/api/budgets", get(get_budgets).put(put_budgets))
        .route("/api/update-check", get(update_check))
        .route("/api/agents/{id}/messages", get(history).post(send))
        .route("/api/agents/{id}/messages/{mid}/resend", axum::routing::post(resend))
        .route("/api/search", get(search))
        .route("/api/agents/{id}/attachments", axum::routing::post(attach).layer(axum::extract::DefaultBodyLimit::max(MAX_ATTACHMENT)))
        .route("/api/agents/{id}/files/{*path}", get(attachment_file))
        .route("/api/agents/{id}/permissions", get(pending_permissions))
        .route("/api/agents/{id}/log", get(event_log))
        .route("/api/permissions/{id}", axum::routing::post(decide))
        .route("/api/emergency", get(emergency_state))
        .route("/api/emergency/stop", axum::routing::post(stop_all))
        .route("/api/emergency/resume", axum::routing::post(resume))
        .route("/api/emergency/revoke-grants", axum::routing::post(revoke_grants))
        .route("/api/audit", get(audit))
        .route("/api/browser", get(browser_status))
        .route("/api/browser/layout", axum::routing::post(browser_layout))
        .route("/api/browser/state", get(browser_state))
        .route("/api/browser/list", get(browser_list))
        .route("/api/browser/shot", get(browser_shot))
        .route("/api/browser/close", axum::routing::post(browser_close))
        .route("/api/browser/go", axum::routing::post(browser_go))
        .route("/mcp/{token}", axum::routing::post(mcp))
        .route("/api/backends", get(backends))
        .route("/api/credentials", get(credentials))
        .route("/api/credentials/{id}", axum::routing::put(set_credential).delete(delete_credential))
        .route("/api/tasks", get(list_tasks).post(create_task))
        .route("/api/tasks/{id}", axum::routing::patch(patch_task).delete(delete_task))
        .route("/api/tasks/{id}/run", axum::routing::post(run_task))
        .route("/api/vault", get(vault_names))
        .route("/api/vault/{name}", axum::routing::put(put_vault).delete(delete_vault))
        .route("/api/claude-auth", axum::routing::put(set_claude_auth))
        .route("/api/open-url", axum::routing::post(open_url))
        .route("/api/backends/{id}/models", get(models))
        .route("/api/backends/{id}/install", axum::routing::post(install))
        .route("/api/agents/{id}/cancel", axum::routing::post(cancel))
        .route("/api/events", get(events))
        .merge(workspace::routes())
        .with_state(rt.clone());
    if let Some(d) = web_dir.filter(|d| d.join("index.html").exists()) {
        // A page's own link opens the app's full-screen page view.
        let index = d.join("index.html");
        app = app.route("/pages/{id}", get(move || { let index = index.clone(); async move {
            match tokio::fs::read_to_string(&index).await { Ok(h) => axum::response::Html(h).into_response(), Err(_) => StatusCode::NOT_FOUND.into_response() }
        } }));
        app = app.fallback_service(tower_http::services::ServeDir::new(d));
    }
    // Phones are served from `app` as it is now; the phone-access routes are added after, so they are
    // unreachable from a phone even if the allowlist were wrong.
    let remote = remote::Remote::new(rt.clone(), app.clone());
    (app.merge(remote.clone().routes()).merge(extensions::routes(rt)), remote)
}

pub fn open_runtime(db: &std::path::Path) -> anyhow::Result<App> {
    if let Some(p) = db.parent() { std::fs::create_dir_all(p)?; }
    let ws = db.parent().map(|p| p.join("workspaces")).unwrap_or_else(|| "workspaces".into());
    Ok(Runtime::new(Store::open(db.to_str().unwrap())?, Provider::from_env(), ws))
}

pub async fn serve(l: tokio::net::TcpListener, app: axum::Router) {
    let _ = axum::serve(l, app).await;
}

/// One-time move from the app's old name (Kootu): copy the database, with its WAL files, to the
/// new location. Does nothing when the new database exists or the old one does not. The old
/// files stay in place, and agents keep their stored workspace paths.
pub fn migrate_legacy_db(old: &std::path::Path, new: &std::path::Path) -> std::io::Result<bool> {
    if new.exists() || !old.exists() { return Ok(false); }
    if let Some(p) = new.parent() { std::fs::create_dir_all(p)?; }
    for suffix in ["", "-wal", "-shm"] {
        let (o, n) = (format!("{}{suffix}", old.display()), format!("{}{suffix}", new.display()));
        if std::path::Path::new(&o).exists() { std::fs::copy(&o, &n)?; }
    }
    Ok(true)
}

#[derive(Deserialize)]
struct OpenUrl { url: String }

/// Open a web link from the chat in the system browser (the app window cannot open new windows itself).
async fn open_url(Json(b): Json<OpenUrl>) -> impl IntoResponse {
    let url = b.url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.contains(char::is_whitespace) {
        return (StatusCode::BAD_REQUEST, "only http and https links can be opened").into_response();
    }
    #[cfg(windows)]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    match r { Ok(_) => StatusCode::NO_CONTENT.into_response(), Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response() }
}

async fn delete_agent(State(rt): State<App>, Path(id): Path<String>) -> Res<impl IntoResponse> {
    rt.store.agent(&id).map_err(err)?.ok_or((StatusCode::NOT_FOUND, "agent not found".to_string()))?;
    rt.reset(&id).await;
    rt.store.delete_agent(&id).map_err(err)?;
    ente_core::teams::forget_agent(&rt, &id);
    Ok(StatusCode::NO_CONTENT)
}

async fn get_rules(State(rt): State<App>) -> impl IntoResponse { Json(rt.broker.rules()) }
async fn put_rules(State(rt): State<App>, Json(rules): Json<Vec<ente_core::broker::ApprovalRule>>) -> Res<impl IntoResponse> {
    rt.broker.set_rules(&rules).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(rules))
}

/// Scheduled-task runs, newest first.
async fn list_runs(State(rt): State<App>) -> impl IntoResponse { Json(rt.store.runs(500)) }
/// The budgets, with what each has spent today.
async fn get_budgets(State(rt): State<App>) -> impl IntoResponse {
    let s = ente_core::budget::load(&rt.store);
    let now = ente_core::store::now_ms();
    let spent: Vec<f64> = s.budgets.iter().map(|b| ente_core::budget::spent_today(&rt.store, b.agent.as_deref(), s.tz, now)).collect();
    Json(serde_json::json!({"budgets": s.budgets, "tz": s.tz, "spent": spent}))
}
async fn put_budgets(State(rt): State<App>, Json(s): Json<ente_core::budget::Settings>) -> Res<impl IntoResponse> {
    ente_core::budget::save(&rt.store, &s).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    rt.broker.audit_note("budgets_changed", serde_json::json!({"budgets": s.budgets}));
    Ok(StatusCode::NO_CONTENT)
}

/// Delete every agent (with its chats, memory and tasks), every group chat and every page.
/// Keys, connectors, skills and the audit log are kept.
async fn reset_all(State(rt): State<App>) -> Res<impl IntoResponse> {
    for a in rt.store.agents().map_err(err)? {
        rt.reset(&a.id).await;
        rt.store.delete_agent(&a.id).map_err(err)?;
        ente_core::teams::forget_agent(&rt, &a.id);
    }
    for t in rt.store.teams() { rt.store.delete_team(&t.id).map_err(err)?; }
    for p in rt.store.pages(None) { rt.store.delete_page(&p.id).map_err(err)?; }
    Ok(StatusCode::NO_CONTENT)
}

async fn update_check() -> Res<impl IntoResponse> {
    ente_core::update::check().await.map(Json).map_err(|e| (StatusCode::BAD_GATEWAY, format!("could not check for updates: {e}")))
}

const MAX_ATTACHMENT: usize = 25 * 1024 * 1024;

fn image_type(name: &str) -> Option<&'static str> {
    match name.rsplit('.').next()?.to_lowercase().as_str() { "png" => Some("image/png"), "jpg" | "jpeg" => Some("image/jpeg"), "gif" => Some("image/gif"), "webp" => Some("image/webp"), _ => None }
}
#[derive(Deserialize)]
struct AttachQuery { name: String }
/// Save a dropped or pasted file in the agent's workspace (`attachments/`), where the agent can read it.
async fn attach(State(rt): State<App>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<AttachQuery>, body: axum::body::Bytes) -> Res<impl IntoResponse> {
    let a = rt.store.agent(&id).map_err(err)?.ok_or((StatusCode::NOT_FOUND, "agent not found".to_string()))?;
    if a.workspace.trim().is_empty() { return Err((StatusCode::CONFLICT, "this agent has no workspace yet: send it a message first".into())); }
    if body.is_empty() { return Err((StatusCode::BAD_REQUEST, "the file is empty".into())); }
    let clean: String = q.name.rsplit(['/', '\\']).next().unwrap_or("file").chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
    let clean = clean.trim_matches('.').to_string();
    let clean = if clean.is_empty() { "file".to_string() } else { clean.chars().take(80).collect() };
    let dir = std::path::Path::new(&a.workspace).join("attachments");
    std::fs::create_dir_all(&dir).map_err(err)?;
    let (stem, ext) = match clean.rsplit_once('.') { Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")), _ => (clean.clone(), String::new()) };
    let mut name = clean.clone();
    let mut n = 1;
    while dir.join(&name).exists() { n += 1; name = format!("{stem}-{n}{ext}"); }
    std::fs::write(dir.join(&name), &body).map_err(err)?;
    Ok(Json(serde_json::json!({"name": name, "path": format!("attachments/{name}"), "size": body.len(), "image": image_type(&name).is_some()})))
}
/// Serve a saved attachment (only from `attachments/`, only inside the workspace).
async fn attachment_file(State(rt): State<App>, Path((id, path)): Path<(String, String)>) -> axum::response::Response {
    let Ok(Some(a)) = rt.store.agent(&id) else { return StatusCode::NOT_FOUND.into_response() };
    let Some(rest) = path.strip_prefix("attachments/") else { return StatusCode::NOT_FOUND.into_response() };
    if rest.contains("..") || rest.contains('/') || rest.contains('\\') { return StatusCode::BAD_REQUEST.into_response(); }
    let Ok(bytes) = std::fs::read(std::path::Path::new(&a.workspace).join("attachments").join(rest)) else { return StatusCode::NOT_FOUND.into_response() };
    let ct = image_type(rest).unwrap_or("application/octet-stream");
    ([("content-type", ct), ("x-content-type-options", "nosniff"), ("content-disposition", if image_type(rest).is_some() { "inline" } else { "attachment" })], bytes).into_response()
}
