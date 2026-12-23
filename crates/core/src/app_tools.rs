//! Settings tools an agent sees over MCP, so the user can run the app by asking: "switch to Opus",
//! "turn on the pdf skill", "rename yourself to Scout". An agent changes only its own settings, and never
//! its access level or workspace: those widen what it may do, so they stay in the settings panel.
use crate::runtime::Runtime;
use serde_json::{json, Value};
use std::sync::Arc;

pub const NAMES: [&str; 3] = ["get_my_settings", "update_my_settings", "get_usage"];

pub fn tools() -> Vec<Value> {
    vec![
        json!({"name":"get_my_settings","description":"Your own settings in Ente (name, model, skills, connectors, browser), and the models, skills and connectors you could switch to. Call this before update_my_settings when the user asks to change one of them.",
            "inputSchema":{"type":"object","properties":{}}}),
        json!({"name":"get_usage","description":"Ente's usage stats: model calls, input and output tokens, cost (where the backend reports it) and time, per agent, per model and per day. Use it when the user asks about usage, tokens or spend; show it as a table, and a chart when that helps.",
            "inputSchema":{"type":"object","properties":{"days":{"type":"integer","description":"How many days back, default 30"},"tz":{"type":"integer","description":"The user's time zone in minutes east of UTC, default 0"}}}}),
        json!({"name":"update_my_settings","description":"Change your own settings in Ente when the user asks you to, e.g. \"use Opus\" or \"turn on the pdf skill\". `model` may be a model id or part of its name (\"opus\"). A new model or name takes effect from the user's next message; tell them so. Access level and workspace cannot be changed here: send the user to the settings panel for those.",
            "inputSchema":{"type":"object","properties":{
                "model":{"type":"string","description":"Model id, or a word from its name"},
                "name":{"type":"string","description":"Your new display name"},
                "enable_skills":{"type":"array","items":{"type":"string"},"description":"Skill ids to switch on"},
                "disable_skills":{"type":"array","items":{"type":"string"}},
                "enable_connectors":{"type":"array","items":{"type":"string"},"description":"Connector ids to switch on"},
                "disable_connectors":{"type":"array","items":{"type":"string"}},
                "browser":{"type":"boolean","description":"Use Ente's built-in browser"}}}}),
    ]
}

fn ok(text: impl Into<String>) -> Value { json!({"content":[{"type":"text","text":text.into()}]}) }
fn fail(text: impl Into<String>) -> Value { json!({"isError":true,"content":[{"type":"text","text":text.into()}]}) }
fn strings(v: &Value) -> Vec<String> { v.as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|s| s.trim().to_string()).collect()).unwrap_or_default() }

/// The model a request means: an exact id, else the one whose id or name contains every word asked for.
/// Several matches with a clear newest (the list's order puts it first) pick that one.
pub fn pick_model<'a>(list: &'a [crate::acp::ModelInfo], want: &str) -> Result<&'a crate::acp::ModelInfo, String> {
    let w = want.trim().to_lowercase();
    if let Some(m) = list.iter().find(|m| m.id.to_lowercase() == w || m.name.to_lowercase() == w) { return Ok(m); }
    let words: Vec<&str> = w.split(|c: char| c.is_whitespace() || c == '-').filter(|s| !s.is_empty()).collect();
    let hits: Vec<&crate::acp::ModelInfo> = list.iter().filter(|m| {
        let hay = format!("{} {}", m.id, m.name).to_lowercase();
        !words.is_empty() && words.iter().all(|x| hay.contains(x))
    }).collect();
    match hits.as_slice() {
        [] => Err(format!("No model matches \"{want}\". Available: {}", list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join(", "))),
        [m] => Ok(m),
        [first, ..] => Ok(first),
    }
}

pub async fn call(rt: &Arc<Runtime>, agent_id: &str, name: &str, args: &Value) -> Value {
    let Some(mut a) = rt.store.agent(agent_id).ok().flatten() else { return fail("unknown agent") };
    let skills = crate::skills::list(&rt.skills_dir());
    let connectors = rt.store.connectors();
    if name == "get_usage" {
        return ok(crate::usage::summary(&rt.store, args["days"].as_i64().unwrap_or(30), args["tz"].as_i64().unwrap_or(0), None).to_string());
    }
    if name == "get_my_settings" {
        let models = rt.models(&a.backend, &a.command, false).await.unwrap_or_default();
        return ok(json!({
            "name": a.name, "backend": a.backend, "model": if a.model.is_empty() { "(backend default)" } else { &a.model },
            "access": a.access, "browser": a.browser, "skills": a.skills, "connectors": a.connectors,
            "models_available": models.iter().map(|m| json!({"id": m.id, "name": m.name})).collect::<Vec<_>>(),
            "skills_available": skills.iter().map(|s| json!({"id": s.slug, "description": s.description})).collect::<Vec<_>>(),
            "connectors_available": connectors.iter().map(|k| json!({"id": k.id, "name": k.name, "enabled": k.enabled})).collect::<Vec<_>>(),
        }).to_string());
    }

    let mut done: Vec<String> = Vec::new();
    let mut new_session = false;
    if let Some(want) = args["model"].as_str().filter(|s| !s.trim().is_empty()) {
        let models = match rt.models(&a.backend, &a.command, false).await { Ok(m) => m, Err(e) => return fail(format!("Could not list this backend's models: {e}")) };
        // Some backends cannot list models: then take the id as given.
        let id = if models.is_empty() { want.trim().to_string() } else { match pick_model(&models, want) { Ok(m) => m.id.clone(), Err(e) => return fail(e) } };
        if id != a.model { a.model = id.clone(); new_session = true; done.push(format!("model is now {id}")); }
    }
    if let Some(n) = args["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        if n.chars().count() > 60 { return fail("Names are at most 60 characters."); }
        a.name = n.to_string(); done.push(format!("name is now {n}"));
    }
    for (key, on) in [("enable_skills", true), ("disable_skills", false)] {
        for s in strings(&args[key]) {
            if !skills.iter().any(|k| k.slug == s) { return fail(format!("No skill `{s}`. Skills: {}", skills.iter().map(|k| k.slug.as_str()).collect::<Vec<_>>().join(", "))); }
            if on && !a.skills.contains(&s) { a.skills.push(s.clone()); done.push(format!("skill {s} on")); }
            if !on && a.skills.contains(&s) { a.skills.retain(|x| x != &s); done.push(format!("skill {s} off")); }
        }
    }
    for (key, on) in [("enable_connectors", true), ("disable_connectors", false)] {
        for c in strings(&args[key]) {
            if !connectors.iter().any(|k| k.id == c) { return fail(format!("No connector `{c}`. Connectors: {}", connectors.iter().map(|k| k.id.as_str()).collect::<Vec<_>>().join(", "))); }
            if on && !a.connectors.contains(&c) { a.connectors.push(c.clone()); done.push(format!("connector {c} on")); }
            if !on && a.connectors.contains(&c) { a.connectors.retain(|x| x != &c); done.push(format!("connector {c} off")); }
        }
    }
    if let Some(b) = args["browser"].as_bool() {
        if b != a.browser { a.browser = b; new_session = true; done.push(format!("browser {}", if b { "on" } else { "off" })); }
    }
    if done.is_empty() { return ok("Nothing to change: those settings are already set."); }

    // Same gate as other tools: an "Ask first" agent needs the user's approval, and it is audited.
    let action = ente_policy::Action {
        agent_id: agent_id.into(), tool: "agent.settings".into(), action: "update".into(), resource: done.join(", "), workspace: a.workspace.clone(),
        mode: ente_policy::ExecMode::Sandbox, origin: ente_policy::Origin::Agent, risk: ente_policy::Risk::Medium,
    };
    let auto = matches!(a.access.as_str(), "full" | "ask").then_some(ente_policy::Risk::Medium);
    if !rt.broker.authorize_tool(action, &format!("{} wants to change its settings: {}", a.name, done.join(", ")), auto).await {
        return fail("The change was not approved (declined by the user or blocked by policy).");
    }
    if let Err(e) = rt.store.update_agent(&a) { return fail(e.to_string()); }
    rt.broker.audit_note("settings", json!({"agent": a.name, "changes": done}));
    // The running turn keeps its session; the new settings start with the next message.
    rt.reset_after_turn(agent_id, new_session).await;
    ok(format!("Done: {}. It takes effect from the next message.", done.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::ModelInfo;
    fn m(id: &str, name: &str) -> ModelInfo { ModelInfo { id: id.into(), name: name.into() } }
    #[test]
    fn picks_models_by_word() {
        let l = vec![m("claude-opus-5-6", "Claude Opus 5.6"), m("claude-opus-5-5", "Claude Opus 5.5"), m("claude-sonnet-5-6", "Claude Sonnet 5.6")];
        assert_eq!(pick_model(&l, "opus").unwrap().id, "claude-opus-5-6");
        assert_eq!(pick_model(&l, "Opus 5.5").unwrap().id, "claude-opus-5-5");
        assert_eq!(pick_model(&l, "claude-sonnet-5-6").unwrap().id, "claude-sonnet-5-6");
        assert!(pick_model(&l, "gpt").is_err());
    }
}
