//! Memory: facts an agent keeps across sessions ("Aby prefers pnpm", "the deploy server is X"). The agent saves
//! and drops them with `remember` / `forget`; the user sees, edits, adds and clears them in the agent's settings.
//! They ride along with the agent's instructions, so a fresh session (new model, a rewind, a backup model)
//! still knows them. Each agent has its own.
use crate::runtime::Runtime;
use crate::store::{now_ms, Memory};
use crate::tool::{fail, ok};
use serde_json::{json, Value};
use std::sync::Arc;

pub const NAMES: [&str; 2] = ["remember", "forget"];
pub const MAX_PER_AGENT: usize = 200;
pub const MAX_CHARS: usize = 500;

pub fn tools() -> Vec<Value> {
    vec![
        json!({"name":"remember","description":"Save a lasting fact to your memory, so you still know it in later conversations: the user's preferences, decisions, names, where things are. One short fact per call. Not passing details of this task, and never passwords, keys or other secrets. Your memories are listed in your instructions (with ids); if one is now wrong, forget it and remember the new fact.",
            "inputSchema":{"type":"object","properties":{"fact":{"type":"string","description":"One sentence, e.g. \"Aby prefers pnpm over npm in the openbot-next repo\""}},"required":["fact"]}}),
        json!({"name":"forget","description":"Remove a fact from your memory that is wrong, out of date, or the user asked you to forget. Use its id from the memory list in your instructions.",
            "inputSchema":{"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}}),
    ]
}

/// Text that looks like a secret is not kept: memory is shown in the settings and sent with every session.
pub fn looks_secret(s: &str) -> bool {
    let l = s.to_lowercase();
    ["password", "passwd", "api key", "api_key", "apikey", "secret", "token", "private key", "-----begin"].iter().any(|w| l.contains(w))
        || s.split_whitespace().any(|w| w.len() >= 24 && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) && w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_alphabetic()))
}

/// Check and save a new memory (from the agent or the user).
pub fn add(rt: &Arc<Runtime>, agent_id: &str, text: &str, by_agent: bool) -> anyhow::Result<Memory> {
    let text = text.trim();
    if text.is_empty() { anyhow::bail!("The memory is empty."); }
    if text.chars().count() > MAX_CHARS { anyhow::bail!("Keep a memory to one short fact (at most {MAX_CHARS} characters)."); }
    if looks_secret(text) { anyhow::bail!("That looks like a password, key or other secret. Memories are not the place for secrets."); }
    let have = rt.store.memories(agent_id);
    if have.iter().any(|m| m.text.eq_ignore_ascii_case(text)) { anyhow::bail!("That is already in memory."); }
    if have.len() >= MAX_PER_AGENT { anyhow::bail!("Memory is full ({MAX_PER_AGENT} facts). Forget some first."); }
    let now = now_ms();
    let m = Memory { id: crate::store::new_id()[..10].to_string(), agent_id: agent_id.into(), text: text.into(), by_agent, created: now, updated: now };
    rt.store.save_memory(&m)?;
    Ok(m)
}

/// A line in the agent's chat, so the user notices what it remembered or forgot.
/// When it is working for a group chat, the group's thread shows the line too.
fn note(rt: &Arc<Runtime>, agent_id: &str, text: &str) {
    if let Ok(m) = rt.store.add_message(agent_id, "event", text) { let _ = rt.events.send(crate::Event::Message(m)); }
    if let Some(team) = rt.serving_team(agent_id) { crate::teams::post(rt, &team, "event", text, agent_id); }
}

pub fn call(rt: &Arc<Runtime>, agent_id: &str, name: &str, args: &Value) -> Value {
    if name == "forget" {
        let id = args["id"].as_str().unwrap_or("").trim();
        return match rt.store.memory(id) {
            Some(m) if m.agent_id == agent_id => match rt.store.delete_memory(id) {
                Ok(()) => { note(rt, agent_id, &format!("forgot: {}", m.text)); ok("Forgotten.") }
                Err(e) => fail(e.to_string()),
            },
            _ => fail("No memory with that id. The list is in your instructions."),
        };
    }
    match add(rt, agent_id, args["fact"].as_str().unwrap_or(""), true) {
        Ok(m) => { note(rt, agent_id, &format!("remembered: {}", m.text)); ok(format!("Remembered (id {}).", m.id)) }
        Err(e) => fail(e.to_string()),
    }
}

/// What the agent is told about its memory: every fact with its id, or "" when it has none.
pub fn prompt_block(store: &crate::store::Store, agent_id: &str) -> String {
    let all = store.memories(agent_id);
    if all.is_empty() { return String::new(); }
    let mut s = String::from("Things you remember from earlier conversations (your memory; use them, and keep them current with remember / forget):\n");
    for m in all { s.push_str(&format!("- [{}] {}\n", m.id, m.text)); }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn secrets_are_spotted() {
        assert!(super::looks_secret("my password is hunter2"));
        assert!(super::looks_secret("key sk-ant-api03-abcdefghijklmnop1234567890"));
        assert!(!super::looks_secret("Aby prefers pnpm over npm in the openbot-next repo"));
        assert!(!super::looks_secret("The deploy server is deploy-01.example.com"));
    }
}
