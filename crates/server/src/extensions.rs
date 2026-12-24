//! Connectors (MCP servers), skills and global instructions. For the desktop UI only: these routes are
//! added after the router phones are served from, so a paired phone cannot reach them (a connector can
//! run a program on this computer, and skills and instructions steer every agent).
use crate::App;
use axum::{extract::{Path, State}, http::StatusCode, routing::{get, post, put}, Json, Router};
use kochukunj_core::mcp::{self, Connector};
use serde::Deserialize;
use serde_json::{json, Value};

type Res<T> = Result<T, (StatusCode, String)>;
fn bad<T>(m: impl Into<String>) -> Res<T> { Err((StatusCode::BAD_REQUEST, m.into())) }
fn ierr(e: impl std::fmt::Display) -> (StatusCode, String) { (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()) }

pub fn routes(rt: App) -> Router {
    Router::new()
        .route("/api/connectors", get(list_connectors).post(create_connector))
        .route("/api/connectors/{id}", put(update_connector).delete(delete_connector))
        .route("/api/connectors/{id}/test", post(test_connector))
        .route("/api/connectors/{id}/allow", post(allow_connector))
        .route("/api/connectors/{id}/signin", post(signin))
        .route("/api/connectors/{id}/signout", post(signout))
        .route("/api/connectors/oauth/callback", get(oauth_callback))
        .route("/api/skills", get(list_skills).post(create_skill))
        .route("/api/skills/import", post(import_skill))
        .route("/api/skills/found", get(found_skills))
        .route("/api/skills/{slug}", get(read_skill).put(update_skill).delete(delete_skill))
        .route("/api/instructions", get(get_instructions).put(put_instructions))
        .with_state(rt)
}

// ---------- connectors ----------

/// A connector as the UI sees it: secret names and whether each has a value, never the values.
fn view(rt: &App, k: &Connector) -> Value {
    let mut v = serde_json::to_value(k).unwrap_or_default();
    v["secrets"] = k.secrets.iter().map(|n| json!({"name": n, "set": rt.store.has_secret(&mcp::secret_id(&k.id, n))})).collect();
    v["agents"] = rt.store.agents().unwrap_or_default().iter().filter(|a| a.connectors.contains(&k.id)).map(|a| a.id.clone()).collect();
    v["signed_in"] = rt.oauth_tokens(&k.id).is_some().into();
    // A local connector runs only once the user allowed its exact command.
    v["allowed"] = (k.kind != "stdio" || rt.stdio_allowed(&k.command)).into();
    v
}

async fn list_connectors(State(rt): State<App>) -> Json<Value> {
    Json(rt.store.connectors().iter().map(|k| view(&rt, k)).collect())
}

#[derive(Deserialize)]
struct SecretIn { name: String, value: Option<String> }
#[derive(Deserialize)]
struct ConnectorIn { name: Option<String>, kind: Option<String>, url: Option<String>, command: Option<String>, enabled: Option<bool>, oauth: Option<bool>, secrets: Option<Vec<SecretIn>> }

fn apply(rt: &App, k: &mut Connector, b: ConnectorIn) -> Res<()> {
    if let Some(v) = b.name { k.name = v.trim().to_string(); }
    if let Some(v) = b.kind { k.kind = v; }
    if let Some(v) = b.url { k.url = v.trim().to_string(); }
    if let Some(v) = b.command { k.command = v.trim().to_string(); }
    if let Some(v) = b.enabled { k.enabled = v; }
    if let Some(v) = b.oauth { k.oauth = v; }
    if k.name.is_empty() || k.name.len() > 60 { return bad("Give the connector a name (at most 60 characters)."); }
    if rt.store.connectors().iter().any(|o| o.id != k.id && mcp::slug(&o.name) == mcp::slug(&k.name)) {
        return bad("Another connector already has that name.");
    }
    match k.kind.as_str() {
        "http" => {
            if !(k.url.starts_with("https://") || k.url.starts_with("http://")) || k.url.contains(char::is_whitespace) {
                return bad("The address must start with https:// (or http:// for a server on this computer).");
            }
        }
        "stdio" if k.oauth => return bad("Browser sign-in is only for connectors with a web address."),
        "stdio" => if k.command.is_empty() { return bad("Enter the command that starts the server, e.g. npx -y @modelcontextprotocol/server-filesystem C:\\notes"); },
        _ => return bad("kind must be http or stdio"),
    }
    if let Some(list) = b.secrets {
        if list.len() > 20 { return bad("at most 20 secrets per connector"); }
        let mut names = Vec::new();
        for s in list {
            let n = s.name.trim().to_string();
            if !mcp::valid_secret_name(&n) { return bad(format!("`{n}` is not a valid header or variable name.")); }
            if let Some(v) = s.value.filter(|v| !v.is_empty()) {
                if !rt.store.encrypted() { return bad("There is no secure place to keep secrets on this computer."); }
                rt.store.set_secret(&mcp::secret_id(&k.id, &n), &v).map_err(ierr)?;
            }
            if !names.contains(&n) { names.push(n); }
        }
        for gone in k.secrets.iter().filter(|o| !names.contains(o)) { let _ = rt.store.delete_secret(&mcp::secret_id(&k.id, gone)); }
        k.secrets = names;
    }
    Ok(())
}

async fn create_connector(State(rt): State<App>, Json(b): Json<ConnectorIn>) -> Res<Json<Value>> {
    if rt.store.connectors().len() >= mcp::MAX_CONNECTORS { return bad("too many connectors"); }
    let mut k = Connector { id: uuid(), name: String::new(), kind: "http".into(), url: String::new(), command: String::new(), secrets: vec![], enabled: true, oauth: false };
    apply(&rt, &mut k, b)?;
    rt.store.save_connector(&k).map_err(ierr)?;
    rt.broker.audit_note("connector_added", json!({"id": k.id, "name": k.name, "kind": k.kind}));
    Ok(Json(view(&rt, &k)))
}

async fn update_connector(State(rt): State<App>, Path(id): Path<String>, Json(b): Json<ConnectorIn>) -> Res<Json<Value>> {
    let mut k = rt.store.connector(&id).ok_or((StatusCode::NOT_FOUND, "connector not found".to_string()))?;
    apply(&rt, &mut k, b)?;
    rt.store.save_connector(&k).map_err(ierr)?;
    rt.drop_connector(&id).await;
    rt.setup_changed().await; // agents list tools at session start
    rt.broker.audit_note("connector_changed", json!({"id": k.id, "name": k.name}));
    Ok(Json(view(&rt, &k)))
}

async fn delete_connector(State(rt): State<App>, Path(id): Path<String>) -> Res<StatusCode> {
    let k = rt.store.connector(&id).ok_or((StatusCode::NOT_FOUND, "connector not found".to_string()))?;
    for s in &k.secrets { let _ = rt.store.delete_secret(&mcp::secret_id(&k.id, s)); }
    rt.oauth_signout(&k.id).await;
    for mut a in rt.store.agents().unwrap_or_default().into_iter().filter(|a| a.connectors.contains(&id)) {
        a.connectors.retain(|c| c != &id);
        rt.store.update_agent(&a).map_err(ierr)?;
    }
    rt.store.delete_connector(&id).map_err(ierr)?;
    rt.drop_connector(&id).await;
    rt.setup_changed().await;
    rt.broker.audit_note("connector_removed", json!({"id": id, "name": k.name}));
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct AllowIn { on: bool }
/// Allow (or stop allowing) a local connector's command to run on this computer. Desktop UI only: phones cannot reach it.
async fn allow_connector(State(rt): State<App>, Path(id): Path<String>, Json(b): Json<AllowIn>) -> Res<Json<Value>> {
    let k = rt.store.connector(&id).ok_or((StatusCode::NOT_FOUND, "connector not found".to_string()))?;
    if k.kind != "stdio" { return bad("Only local connectors need allowing."); }
    rt.set_stdio_allowed(&k.command, b.on).map_err(ierr)?;
    if !b.on { rt.drop_connector(&id).await; }
    rt.broker.audit_note(if b.on { "connector_allowed" } else { "connector_disallowed" }, json!({"id": k.id, "name": k.name, "command": k.command}));
    Ok(Json(view(&rt, &k)))
}

/// Connect and list the tools, so the user sees it works before giving it to an agent.
async fn test_connector(State(rt): State<App>, Path(id): Path<String>) -> Res<Json<Value>> {
    let k = rt.store.connector(&id).ok_or((StatusCode::NOT_FOUND, "connector not found".to_string()))?;
    let tools = rt.test_connector(&k).await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(tools.iter().map(|t| json!({"name": t["name"], "description": t["description"]})).collect()))
}

/// Start a browser sign-in. The page to open comes back; the redirect returns to this server.
async fn signin(State(rt): State<App>, Path(id): Path<String>, headers: axum::http::HeaderMap) -> Res<Json<Value>> {
    let k = rt.store.connector(&id).ok_or((StatusCode::NOT_FOUND, "connector not found".to_string()))?;
    if !k.oauth || k.kind != "http" { return bad("This connector does not use browser sign-in."); }
    // The browser must come back to this same server, on loopback.
    let host = headers.get("host").and_then(|h| h.to_str().ok()).unwrap_or("127.0.0.1");
    let port = host.rsplit_once(':').map(|(_, p)| p).filter(|p| p.chars().all(|c| c.is_ascii_digit())).unwrap_or("80");
    let redirect = format!("http://127.0.0.1:{port}/api/connectors/oauth/callback");
    let url = rt.oauth_start(&k, &redirect).await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(json!({"url": url})))
}

async fn signout(State(rt): State<App>, Path(id): Path<String>) -> Res<StatusCode> {
    rt.oauth_signout(&id).await;
    rt.broker.audit_note("connector_signed_out", json!({"id": id}));
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Callback { code: Option<String>, state: Option<String>, error: Option<String>, error_description: Option<String> }

/// Where the browser lands after signing in. A plain page: the user goes back to KochuKunj.
async fn oauth_callback(State(rt): State<App>, axum::extract::Query(q): axum::extract::Query<Callback>) -> axum::response::Html<String> {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (title, body) = match (q.code, q.state, q.error) {
        (_, _, Some(e)) => ("Sign-in was not completed".to_string(), esc(&q.error_description.unwrap_or(e))),
        (Some(code), Some(state), None) => match rt.oauth_finish(&state, &code).await {
            Ok(name) => (format!("Signed in to {}", esc(&name)), "You can close this tab and go back to KochuKunj.".to_string()),
            Err(e) => ("Sign-in failed".to_string(), esc(&e.to_string())),
        },
        _ => ("Sign-in failed".to_string(), "The sign-in server sent back an incomplete answer.".to_string()),
    };
    axum::response::Html(format!("<!doctype html><meta charset=utf-8><title>{title}</title><body style=\"font:16px system-ui;background:#111;color:#eee;display:grid;place-items:center;height:90vh;text-align:center\"><div><h2>{title}</h2><p>{body}</p></div>"))
}

fn uuid() -> String { format!("k{}", &kochukunj_core::store::new_id()[..12]) }

// ---------- skills ----------

async fn list_skills(State(rt): State<App>) -> Json<Value> {
    let agents = rt.store.agents().unwrap_or_default();
    Json(kochukunj_core::skills::list(&rt.skills_dir()).iter().map(|s| {
        let mut v = serde_json::to_value(s).unwrap_or_default();
        v["agents"] = agents.iter().filter(|a| a.skills.contains(&s.slug)).map(|a| a.id.clone()).collect();
        v
    }).collect())
}

async fn read_skill(State(rt): State<App>, Path(slug): Path<String>) -> Res<Json<Value>> {
    let md = kochukunj_core::skills::read(&rt.skills_dir(), &slug).map_err(|e| (StatusCode::NOT_FOUND, e.to_string()))?;
    Ok(Json(json!({"slug": slug, "content": md})))
}

#[derive(Deserialize)]
struct SkillIn { slug: Option<String>, content: String }

async fn create_skill(State(rt): State<App>, Json(b): Json<SkillIn>) -> Res<Json<Value>> {
    let (name, _) = kochukunj_core::skills::front_matter(&b.content);
    let slug = b.slug.filter(|s| !s.is_empty()).unwrap_or_else(|| kochukunj_core::skills::slugify(name.as_deref().unwrap_or("")));
    if kochukunj_core::skills::list(&rt.skills_dir()).iter().any(|s| s.slug == slug) { return bad(format!("A skill called `{slug}` already exists.")); }
    kochukunj_core::skills::write(&rt.skills_dir(), &slug, &b.content).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    rt.broker.audit_note("skill_added", json!({"skill": slug}));
    Ok(Json(json!({"slug": slug})))
}

async fn update_skill(State(rt): State<App>, Path(slug): Path<String>, Json(b): Json<SkillIn>) -> Res<StatusCode> {
    kochukunj_core::skills::write(&rt.skills_dir(), &slug, &b.content).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    rt.setup_changed().await;
    rt.broker.audit_note("skill_changed", json!({"skill": slug}));
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_skill(State(rt): State<App>, Path(slug): Path<String>) -> Res<StatusCode> {
    kochukunj_core::skills::delete(&rt.skills_dir(), &slug).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    for mut a in rt.store.agents().unwrap_or_default().into_iter().filter(|a| a.skills.contains(&slug)) {
        a.skills.retain(|s| s != &slug);
        rt.store.update_agent(&a).map_err(ierr)?;
    }
    rt.setup_changed().await;
    rt.broker.audit_note("skill_removed", json!({"skill": slug}));
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ImportIn { path: String }

/// Skills agents installed into their own folders (OpenCode, Claude Code, Codex...), ready to import.
async fn found_skills(State(rt): State<App>) -> Json<Value> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(std::path::PathBuf::from).unwrap_or_default();
    Json(serde_json::to_value(kochukunj_core::skills::found(&home, &rt.skills_dir())).unwrap_or_default())
}

/// Add a skill from a folder on this computer (one with a SKILL.md, as Claude Code and Codex use),
/// or from a link to a skill folder on GitHub.
async fn import_skill(State(rt): State<App>, Json(b): Json<ImportIn>) -> Res<Json<Value>> {
    let raw = b.path.trim().trim_matches('"');
    if raw.starts_with("https://") || raw.starts_with("http://") {
        let slug = kochukunj_core::skills::import_github(&rt.skills_dir(), raw).await.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        rt.setup_changed().await;
        rt.broker.audit_note("skill_imported", json!({"skill": slug, "from": raw}));
        return Ok(Json(json!({"slug": slug})));
    }
    let p = std::path::PathBuf::from(raw);
    let p = if p.file_name().is_some_and(|n| n == "SKILL.md") { p.parent().map(|d| d.to_path_buf()).unwrap_or(p) } else { p };
    let slug = kochukunj_core::skills::import(&rt.skills_dir(), &p).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    rt.setup_changed().await;
    rt.broker.audit_note("skill_imported", json!({"skill": slug}));
    Ok(Json(json!({"slug": slug})))
}

// ---------- global instructions ----------

async fn get_instructions(State(rt): State<App>) -> Json<Value> { Json(json!({"text": rt.global_instructions()})) }

#[derive(Deserialize)]
struct InstrIn { text: String }
async fn put_instructions(State(rt): State<App>, Json(b): Json<InstrIn>) -> Res<StatusCode> {
    if b.text.len() > 50_000 { return bad("at most 50,000 characters"); }
    rt.store.set_setting("instructions.global", b.text.trim()).map_err(ierr)?;
    rt.setup_changed().await;
    rt.broker.audit_note("global_instructions_changed", json!({"length": b.text.trim().len()}));
    Ok(StatusCode::NO_CONTENT)
}
