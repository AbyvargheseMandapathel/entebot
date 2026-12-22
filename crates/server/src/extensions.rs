//! Connectors (MCP servers), skills and global instructions. For the desktop UI only: these routes are
//! added after the router phones are served from, so a paired phone cannot reach them (a connector can
//! run a program on this computer, and skills and instructions steer every agent).
use crate::App;
use axum::{extract::{Path, State}, http::StatusCode, routing::{get, post, put}, Json, Router};
use ente_core::mcp::{self, Connector};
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
        .route("/api/skills", get(list_skills).post(create_skill))
        .route("/api/skills/import", post(import_skill))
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
    v
}

async fn list_connectors(State(rt): State<App>) -> Json<Value> {
    Json(rt.store.connectors().iter().map(|k| view(&rt, k)).collect())
}

#[derive(Deserialize)]
struct SecretIn { name: String, value: Option<String> }
#[derive(Deserialize)]
struct ConnectorIn { name: Option<String>, kind: Option<String>, url: Option<String>, command: Option<String>, enabled: Option<bool>, secrets: Option<Vec<SecretIn>> }

fn apply(rt: &App, k: &mut Connector, b: ConnectorIn) -> Res<()> {
    if let Some(v) = b.name { k.name = v.trim().to_string(); }
    if let Some(v) = b.kind { k.kind = v; }
    if let Some(v) = b.url { k.url = v.trim().to_string(); }
    if let Some(v) = b.command { k.command = v.trim().to_string(); }
    if let Some(v) = b.enabled { k.enabled = v; }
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
    let mut k = Connector { id: uuid(), name: String::new(), kind: "http".into(), url: String::new(), command: String::new(), secrets: vec![], enabled: true };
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

/// Connect and list the tools, so the user sees it works before giving it to an agent.
async fn test_connector(State(rt): State<App>, Path(id): Path<String>) -> Res<Json<Value>> {
    let k = rt.store.connector(&id).ok_or((StatusCode::NOT_FOUND, "connector not found".to_string()))?;
    let tools = rt.test_connector(&k).await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(tools.iter().map(|t| json!({"name": t["name"], "description": t["description"]})).collect()))
}

fn uuid() -> String { format!("k{}", &ente_core::store::new_id()[..12]) }

// ---------- skills ----------

async fn list_skills(State(rt): State<App>) -> Json<Value> {
    let agents = rt.store.agents().unwrap_or_default();
    Json(ente_core::skills::list(&rt.skills_dir()).iter().map(|s| {
        let mut v = serde_json::to_value(s).unwrap_or_default();
        v["agents"] = agents.iter().filter(|a| a.skills.contains(&s.slug)).map(|a| a.id.clone()).collect();
        v
    }).collect())
}

async fn read_skill(State(rt): State<App>, Path(slug): Path<String>) -> Res<Json<Value>> {
    let md = ente_core::skills::read(&rt.skills_dir(), &slug).map_err(|e| (StatusCode::NOT_FOUND, e.to_string()))?;
    Ok(Json(json!({"slug": slug, "content": md})))
}

#[derive(Deserialize)]
struct SkillIn { slug: Option<String>, content: String }

async fn create_skill(State(rt): State<App>, Json(b): Json<SkillIn>) -> Res<Json<Value>> {
    let (name, _) = ente_core::skills::front_matter(&b.content);
    let slug = b.slug.filter(|s| !s.is_empty()).unwrap_or_else(|| ente_core::skills::slugify(name.as_deref().unwrap_or("")));
    if ente_core::skills::list(&rt.skills_dir()).iter().any(|s| s.slug == slug) { return bad(format!("A skill called `{slug}` already exists.")); }
    ente_core::skills::write(&rt.skills_dir(), &slug, &b.content).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    rt.broker.audit_note("skill_added", json!({"skill": slug}));
    Ok(Json(json!({"slug": slug})))
}

async fn update_skill(State(rt): State<App>, Path(slug): Path<String>, Json(b): Json<SkillIn>) -> Res<StatusCode> {
    ente_core::skills::write(&rt.skills_dir(), &slug, &b.content).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    rt.setup_changed().await;
    rt.broker.audit_note("skill_changed", json!({"skill": slug}));
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_skill(State(rt): State<App>, Path(slug): Path<String>) -> Res<StatusCode> {
    ente_core::skills::delete(&rt.skills_dir(), &slug).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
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

/// Add a skill from a folder on this computer (one with a SKILL.md, as Claude Code and Codex use).
async fn import_skill(State(rt): State<App>, Json(b): Json<ImportIn>) -> Res<Json<Value>> {
    let p = std::path::PathBuf::from(b.path.trim().trim_matches('"'));
    let p = if p.file_name().is_some_and(|n| n == "SKILL.md") { p.parent().map(|d| d.to_path_buf()).unwrap_or(p) } else { p };
    let slug = ente_core::skills::import(&rt.skills_dir(), &p).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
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
