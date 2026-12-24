//! Agents that manage agents: an agent can create other agents, change their settings and start group chats,
//! so one "manager" can build and run a team. The user approves every one of these actions (whatever the
//! manager's own access level), each is in the audit log, and a manager can never hand out more than it has:
//! agents it creates start on "Ask first", and no agent's access level or workspace can be changed here.
use crate::runtime::Runtime;
use serde_json::{json, Value};
use crate::tool::{ok, fail, strings};
use std::sync::Arc;

pub const NAMES: [&str; 3] = ["create_agent", "configure_agent", "create_group_chat"];
/// No more agents than this in all, whoever creates them.
pub const MAX_AGENTS: usize = 50;

pub fn tools() -> Vec<Value> {
    let lists = |what: &str| json!({"type":"array","items":{"type":"string"},"description":format!("{what} ids (see get_my_settings for what exists)")});
    vec![
        json!({"name":"create_agent","description":"Create a new KochuKunj agent for a job, e.g. a researcher or a reviewer. The user approves it first. It starts on \"Ask first\" access with its own workspace; by default it uses your backend. Give clear instructions: they are its job description. Then hand it work with delegate_to_agent, or put it in a group chat.",
            "inputSchema":{"type":"object","properties":{
                "name":{"type":"string"},
                "instructions":{"type":"string","description":"Its role and how it should work"},
                "backend":{"type":"string","description":"Backend id; default: the same as yours"},
                "model":{"type":"string","description":"Model id or a word from its name; default: the backend's"},
                "skills":lists("Skill"), "connectors":lists("Connector"),
                "browser":{"type":"boolean"}},
              "required":["name","instructions"]}}),
        json!({"name":"configure_agent","description":"Change another agent's settings: name, instructions, model, skills, connectors, browser. The user approves it first. (Your own settings: update_my_settings.) Access level and workspace cannot be changed here.",
            "inputSchema":{"type":"object","properties":{
                "agent":{"type":"string","description":"The agent's name or id (list_agents)"},
                "name":{"type":"string"}, "instructions":{"type":"string"}, "model":{"type":"string"},
                "enable_skills":lists("Skill"), "disable_skills":lists("Skill"),
                "enable_connectors":lists("Connector"), "disable_connectors":lists("Connector"),
                "browser":{"type":"boolean"}},
              "required":["agent"]}}),
        json!({"name":"create_group_chat","description":"Start a group chat with 2 to 8 agents (you may include yourself), so they can work on something together in one thread. The user approves it first.",
            "inputSchema":{"type":"object","properties":{
                "name":{"type":"string"},
                "members":{"type":"array","items":{"type":"string"},"description":"Agent names or ids"},
                "lead":{"type":"string","description":"Name or id of the member that leads; default the first"}},
              "required":["name","members"]}}),
    ]
}


/// Always the user's call: `None` means no access level approves it automatically.
async fn approve(rt: &Arc<Runtime>, from: &crate::Agent, action: &str, what: &str) -> bool {
    let a = kochukunj_policy::Action {
        agent_id: from.id.clone(), tool: format!("agent.{action}"), action: "invoke".into(), resource: what.into(), workspace: from.workspace.clone(),
        mode: kochukunj_policy::ExecMode::Sandbox, origin: kochukunj_policy::Origin::Agent, risk: kochukunj_policy::Risk::High,
    };
    rt.broker.authorize_tool(a, &format!("{} wants to {what}", from.name), None).await
}

/// Skills and connectors by id; unknown ones are an error that lists what exists.
fn check_ids(rt: &Arc<Runtime>, skills: &[String], connectors: &[String]) -> Result<(), String> {
    let have_s = crate::skills::list(&rt.skills_dir());
    if let Some(x) = skills.iter().find(|x| !have_s.iter().any(|s| &s.slug == *x)) { return Err(format!("No skill `{x}`. Skills: {}", have_s.iter().map(|s| s.slug.as_str()).collect::<Vec<_>>().join(", "))); }
    let have_c = rt.store.connectors();
    if let Some(x) = connectors.iter().find(|x| !have_c.iter().any(|k| &k.id == *x)) { return Err(format!("No connector `{x}`. Connectors: {}", have_c.iter().map(|k| k.id.as_str()).collect::<Vec<_>>().join(", "))); }
    Ok(())
}

async fn resolve_model(rt: &Arc<Runtime>, backend: &str, command: &str, want: &str) -> Result<String, String> {
    let models = rt.models(backend, command, false).await.unwrap_or_default();
    if models.is_empty() { return Ok(want.trim().to_string()); } // this backend cannot list them: take it as given
    crate::app_tools::pick_model(&models, want).map(|m| m.id.clone())
}

pub async fn call(rt: &Arc<Runtime>, from_id: &str, name: &str, args: &Value) -> Value {
    let agents = rt.store.agents().unwrap_or_default();
    let Some(from) = agents.iter().find(|a| a.id == from_id).cloned() else { return fail("unknown caller") };
    let find = |who: &str| agents.iter().find(|a| a.id == who).or_else(|| agents.iter().find(|a| a.name.eq_ignore_ascii_case(who.trim()))).cloned();
    match name {
        "create_agent" => {
            let n = args["name"].as_str().unwrap_or("").trim();
            let instructions = args["instructions"].as_str().unwrap_or("").trim();
            if n.is_empty() || n.chars().count() > 60 { return fail("Give it a name (at most 60 characters)."); }
            if agents.iter().any(|a| a.name.eq_ignore_ascii_case(n)) { return fail(format!("There is already an agent called {n}.")); }
            if agents.len() >= MAX_AGENTS { return fail(format!("There are already {MAX_AGENTS} agents. Reuse one instead.")); }
            let (backend, command) = match args["backend"].as_str().filter(|s| !s.is_empty()) {
                Some(b) if b == "default" || crate::backends::BACKENDS.iter().any(|x| x.id == b) => (b.to_string(), String::new()),
                Some(b) => return fail(format!("Unknown backend `{b}`.")),
                None => (from.backend.clone(), from.command.clone()),
            };
            let (skills, connectors) = (strings(&args["skills"]), strings(&args["connectors"]));
            if let Err(e) = check_ids(rt, &skills, &connectors) { return fail(e); }
            let model = match args["model"].as_str().filter(|s| !s.trim().is_empty()) { Some(w) => match resolve_model(rt, &backend, &command, w).await { Ok(m) => m, Err(e) => return fail(e) }, None => String::new() };
            let what = format!("create an agent \"{n}\" ({}{}): {}", backend, if model.is_empty() { String::new() } else { format!(" · {model}") }, crate::teams::clip(instructions, 160));
            if !approve(rt, &from, "create", &what).await { return fail("The user did not approve creating this agent."); }
            let slug: String = n.chars().filter(|c| c.is_alphanumeric() || *c == '-').collect::<String>().to_lowercase();
            let ws = rt.workspaces.join(format!("{slug}-{}", &crate::store::new_id()[..8]));
            if let Err(e) = std::fs::create_dir_all(&ws) { return fail(e.to_string()); }
            let ws = std::path::absolute(&ws).unwrap_or(ws);
            let mut a = match rt.store.create_agent(n, instructions, &backend, &command, &ws.to_string_lossy()) { Ok(a) => a, Err(e) => return fail(e.to_string()) };
            a.access = "ask".into(); // never more than "Ask first": the user raises it if they want
            a.model = model; a.skills = skills; a.connectors = connectors; a.browser = args["browser"].as_bool().unwrap_or(false);
            if let Err(e) = rt.store.update_agent(&a) { return fail(e.to_string()); }
            rt.broker.audit_note("agent_created", json!({"by": from.name, "agent": a.name, "id": a.id}));
            ok(format!("Created {} (id {}). It is on \"Ask first\" access. Hand it work with delegate_to_agent.", a.name, a.id))
        }
        "configure_agent" => {
            let Some(mut a) = find(args["agent"].as_str().unwrap_or("")) else { return fail("No such agent. Call list_agents.") };
            if a.id == from.id { return fail("For your own settings use update_my_settings."); }
            let mut done: Vec<String> = Vec::new();
            let mut new_session = false;
            if let Some(n) = args["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if n.chars().count() > 60 { return fail("Names are at most 60 characters."); }
                a.name = n.into(); done.push(format!("name {n}"));
            }
            if let Some(i) = args["instructions"].as_str() { a.instructions = i.trim().into(); new_session = true; done.push("new instructions".into()); }
            if let Some(w) = args["model"].as_str().filter(|s| !s.trim().is_empty()) {
                match resolve_model(rt, &a.backend, &a.command, w).await { Ok(m) => { if m != a.model { a.model = m.clone(); new_session = true; done.push(format!("model {m}")); } } Err(e) => return fail(e) }
            }
            let (on_s, off_s, on_c, off_c) = (strings(&args["enable_skills"]), strings(&args["disable_skills"]), strings(&args["enable_connectors"]), strings(&args["disable_connectors"]));
            if let Err(e) = check_ids(rt, &[on_s.clone(), off_s.clone()].concat(), &[on_c.clone(), off_c.clone()].concat()) { return fail(e); }
            for s in on_s { if !a.skills.contains(&s) { a.skills.push(s.clone()); done.push(format!("skill {s} on")); } }
            for s in off_s { if a.skills.contains(&s) { a.skills.retain(|x| x != &s); done.push(format!("skill {s} off")); } }
            for c in on_c { if !a.connectors.contains(&c) { a.connectors.push(c.clone()); done.push(format!("connector {c} on")); } }
            for c in off_c { if a.connectors.contains(&c) { a.connectors.retain(|x| x != &c); done.push(format!("connector {c} off")); } }
            if let Some(b) = args["browser"].as_bool() { if b != a.browser { a.browser = b; new_session = true; done.push(format!("browser {}", if b { "on" } else { "off" })); } }
            if done.is_empty() { return ok("Nothing to change."); }
            let target = find(&a.id).map(|x| x.name).unwrap_or_default(); // its name before any rename
            if !approve(rt, &from, "configure", &format!("change {target}'s settings: {}", done.join(", "))).await { return fail("The user did not approve the change."); }
            if let Err(e) = rt.store.update_agent(&a) { return fail(e.to_string()); }
            rt.broker.audit_note("agent_configured", json!({"by": from.name, "agent": target, "changes": done}));
            rt.reset_after_turn(&a.id, new_session).await;
            ok(format!("Done: {}. It takes effect from its next message.", done.join(", ")))
        }
        _ => {
            let n = args["name"].as_str().unwrap_or("");
            let mut members = Vec::new();
            for who in strings(&args["members"]) { match find(&who) { Some(a) => members.push(a.id), None => return fail(format!("No agent `{who}`. Call list_agents.")) } }
            let lead = args["lead"].as_str().and_then(|l| find(l)).map(|a| a.id);
            let (name, members, lead) = match crate::teams::validate(rt, n, &members, lead.as_deref()) { Ok(v) => v, Err(e) => return fail(e.to_string()) };
            let names: Vec<String> = members.iter().filter_map(|id| agents.iter().find(|a| &a.id == id)).map(|a| a.name.clone()).collect();
            if !approve(rt, &from, "group", &format!("start a group chat \"{name}\" with {}", names.join(", "))).await { return fail("The user did not approve the group chat."); }
            match crate::teams::create(rt, &name, &members, Some(&lead)) {
                Ok(t) => { rt.broker.audit_note("group_created", json!({"by": from.name, "group": t.name})); ok(format!("Started the group chat \"{}\" ({}). The user can open it in the sidebar.", t.name, names.join(", "))) }
                Err(e) => fail(e.to_string()),
            }
        }
    }
}
