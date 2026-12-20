//! The scheduling tools an agent sees over MCP, so its reminders run inside Ente and land in its chat
//! (instead of a timer inside the agent's own tool that Ente cannot see).
use crate::{runtime::Runtime, store::Task};
use serde_json::{json, Value};
use std::sync::Arc;

pub const NAMES: [&str; 3] = ["schedule_task", "list_tasks", "cancel_task"];
const MAX_PER_AGENT: usize = 20;

pub fn tools() -> Vec<Value> {
    vec![
        json!({"name":"schedule_task","description":"Schedule a reminder or recurring job for yourself in Ente. Use this instead of any built-in timer or automation: only tasks made here run inside Ente and appear in this chat. When it is due, `prompt` arrives as a new message from the user, and you answer it. Give either `in_seconds` (one time) or `schedule`.",
            "inputSchema":{"type":"object","properties":{
                "name":{"type":"string","description":"Short title"},
                "prompt":{"type":"string","description":"The message you will receive when it is due, e.g. \"Reminder: say HI\""},
                "in_seconds":{"type":"integer","description":"Run once, this many seconds from now"},
                "schedule":{"type":"string","description":"every:<minutes>, daily:HH:MM or weekdays:HH:MM (the user's local time)"},
                "tz":{"type":"integer","description":"Minutes east of UTC, for daily/weekdays. Default 0."}},
              "required":["name","prompt"]}}),
        json!({"name":"list_tasks","description":"List your scheduled tasks (id, name, schedule, next run).","inputSchema":{"type":"object","properties":{}}}),
        json!({"name":"cancel_task","description":"Delete one of your scheduled tasks by id.","inputSchema":{"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}}),
    ]
}

fn ok(text: impl Into<String>) -> Value { json!({"content":[{"type":"text","text":text.into()}]}) }
fn fail(text: impl Into<String>) -> Value { json!({"isError":true,"content":[{"type":"text","text":text.into()}]}) }

/// Handle one tool call. Returns the MCP `tools/call` result.
pub fn call(rt: &Arc<Runtime>, agent_id: &str, name: &str, args: &Value) -> Value {
    let mine = || rt.store.tasks().into_iter().filter(|t| t.agent_id == agent_id).collect::<Vec<_>>();
    match name {
        "list_tasks" => {
            let v: Vec<Value> = mine().iter().map(|t| json!({"id":t.id,"name":t.name,"schedule":t.schedule,"enabled":t.enabled,"next_run_ms":t.next_run,"last_status":t.last_status})).collect();
            ok(serde_json::to_string(&v).unwrap_or_default())
        }
        "cancel_task" => {
            let id = args["id"].as_str().unwrap_or("");
            if !mine().iter().any(|t| t.id == id) { return fail("No such task of yours."); }
            match rt.store.delete_task(id) { Ok(()) => ok("Cancelled."), Err(e) => fail(e.to_string()) }
        }
        _ => {
            let (tname, prompt) = (args["name"].as_str().unwrap_or("").trim(), args["prompt"].as_str().unwrap_or("").trim());
            if tname.is_empty() || prompt.is_empty() { return fail("name and prompt are required."); }
            // An agent must not be able to read the user's vault by scheduling a prompt that names a secret.
            if !crate::schedule::placeholders(prompt).is_empty() { return fail("Agents cannot use {{secret:...}} placeholders; only the user can."); }
            if mine().len() >= MAX_PER_AGENT { return fail("Too many scheduled tasks; cancel one first."); }
            let now = crate::store::now_ms();
            let tz = args["tz"].as_i64().unwrap_or(0);
            let schedule = match (args["in_seconds"].as_i64(), args["schedule"].as_str()) {
                (Some(s), _) if (1..=31_536_000).contains(&s) => format!("once:{}", now + s * 1000),
                (Some(_), _) => return fail("in_seconds must be between 1 and 31536000."),
                (None, Some(s)) => s.to_string(),
                _ => return fail("give in_seconds or schedule."),
            };
            let Some(next_run) = crate::schedule::next_run(&schedule, tz, now) else { return fail("schedule must be every:<minutes>, daily:HH:MM or weekdays:HH:MM.") };
            let t = Task { id: format!("t{:x}", now), agent_id: agent_id.into(), name: tname.into(), prompt: prompt.into(), schedule, tz, enabled: true, next_run, last_run: 0, last_status: String::new() };
            match rt.store.add_task(&t) {
                Ok(()) => { rt.broker.audit_note("task_created", json!({"task": t.name, "agent": agent_id, "schedule": t.schedule})); ok(format!("Scheduled \"{}\" (id {}).", t.name, t.id)) }
                Err(e) => fail(e.to_string()),
            }
        }
    }
}
