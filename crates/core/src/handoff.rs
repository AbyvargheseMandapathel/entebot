//! Agent-to-agent handoff. An agent hands a task to another over MCP; the other agent's answer comes back to the
//! first one as a new message, so a manager agent can delegate and then carry on with the results.
use crate::runtime::{Handoff, Runtime};
use serde_json::{json, Value};
use crate::tool::{ok, fail};
use std::sync::Arc;

pub const NAMES: [&str; 2] = ["list_agents", "delegate_to_agent"];
/// How many agents deep a chain of handoffs may go (A hands to B, B to C, C to D is the most).
const MAX_CHAIN: usize = 3;

pub fn tools() -> Vec<Value> {
    vec![
        json!({"name":"list_agents","description":"List the other agents in KochuKunj you can hand a task to (name, id, what they are for).","inputSchema":{"type":"object","properties":{}}}),
        json!({"name":"delegate_to_agent","description":"Hand a task to another KochuKunj agent. It works on it in its own chat and its answer arrives back here later as a new message starting with \"[Reply from ...]\". Do not wait for it: carry on, or tell the user you are waiting. Give the whole task, since the other agent cannot see this conversation.",
            "inputSchema":{"type":"object","properties":{"agent":{"type":"string","description":"The agent's name or id"},"task":{"type":"string"}},"required":["agent","task"]}}),
    ]
}


pub async fn call(rt: &Arc<Runtime>, from_id: &str, name: &str, args: &Value) -> Value {
    let agents = rt.store.agents().unwrap_or_default();
    let Some(from) = agents.iter().find(|a| a.id == from_id) else { return fail("unknown caller") };
    if name == "list_agents" {
        let v: Vec<Value> = agents.iter().filter(|a| a.id != from_id).map(|a| json!({"name":a.name,"id":a.id,"instructions":a.instructions.chars().take(200).collect::<String>()})).collect();
        return ok(serde_json::to_string(&v).unwrap_or_default());
    }
    let (who, task) = (args["agent"].as_str().unwrap_or("").trim(), args["task"].as_str().unwrap_or("").trim());
    if who.is_empty() || task.is_empty() { return fail("agent and task are required."); }
    let Some(to) = agents.iter().find(|a| a.id == who).or_else(|| agents.iter().find(|a| a.name.eq_ignore_ascii_case(who))) else { return fail("No such agent. Call list_agents.") };
    // No loops: the target may not already be upstream of this chain, and chains stay short.
    let mut chain = rt.serving_chain(from_id);
    chain.push(from_id.to_string());
    if to.id == from_id || chain.contains(&to.id) { return fail("That would hand the task back up the chain. Pick a different agent."); }
    if chain.len() >= MAX_CHAIN { return fail("Handoffs are already nested too deep. Do this one yourself."); }
    // In a group chat, the handoff happens in the open: the group sees who asked whom, and gets the answer.
    let team = rt.serving_team(from_id);
    if let Some(t) = &team {
        let mut s = rt.teams.lock().unwrap();
        let n = s.rounds.entry(t.clone()).or_insert(0);
        if *n >= crate::teams::MAX_ROUNDS { return fail("This group has passed work around enough for one message. Answer with what you have."); }
        *n += 1;
    }
    // Same gate as any other tool: "Ask first" agents need the user's approval, and it is audited.
    let access = from.access.as_str();
    let action = kochukunj_policy::Action {
        agent_id: from_id.into(), tool: "agent.delegate".into(), action: "invoke".into(), resource: to.name.clone(), workspace: from.workspace.clone(),
        mode: kochukunj_policy::ExecMode::Sandbox, origin: kochukunj_policy::Origin::Agent, risk: kochukunj_policy::Risk::Medium,
    };
    let auto = (access == "full" || access == "ask").then_some(kochukunj_policy::Risk::Medium);
    if !rt.broker.authorize_tool(action, &format!("{} wants to hand a task to {}", from.name, to.name), auto).await {
        return fail("This handoff was not approved (declined by the user or blocked by policy).");
    }
    rt.broker.audit_note("handoff", json!({"from": from.name, "to": to.name}));
    if let Some(t) = &team { crate::teams::post(rt, t, "event", &format!("asked @{}: {}", to.name, crate::teams::clip(task, 240)), from_id); }
    let shown = format!("[Task from {}] {task}", from.name);
    let actual = format!("{shown}\n\n(Another agent handed you this task. Answer it; your reply goes back to {} automatically.)", from.name);
    match rt.send_marked(&to.id, &shown, &actual, Some(Handoff { from: from_id.into(), chain, quiet: false, team })).await {
        Ok(()) => ok(format!("Handed to {}. Its answer will arrive here as a new message.", to.name)),
        Err(e) => fail(e.to_string()),
    }
}

/// The target finished its turn: send what it answered (or the error) back to whoever handed it the task.
pub async fn reply(rt: &Arc<Runtime>, agent_id: &str, h: &Handoff, error: Option<String>) {
    let name = rt.store.agent(agent_id).ok().flatten().map(|a| a.name).unwrap_or_else(|| agent_id.to_string());
    let text = match error {
        Some(e) => format!("failed: {e}"),
        None => rt.store.messages(agent_id, 5).unwrap_or_default().into_iter().rev().find(|m| m.role == "assistant").map(|m| m.text).unwrap_or_else(|| "(no answer)".into()),
    };
    if let Some(team) = &h.team {
        // Everything a member says for a group lands in the group's thread, under its name.
        if text.starts_with("failed: ") { crate::teams::post(rt, team, "event", &text, agent_id); } else { crate::teams::post(rt, team, "assistant", &text, agent_id); }
        if h.from == *team { return; } // answered the user directly: nothing goes back up
        // A member answered another member: the asker's next turn is for the group too.
        let msg = format!("[Reply from {name}] {text}");
        let _ = rt.send_marked(&h.from, &msg, &msg, Some(Handoff { from: team.clone(), chain: vec![], quiet: true, team: Some(team.clone()) })).await;
        return;
    }
    if h.quiet {
        // The user pinged this agent: show its answer in their chat, and leave the agent they were talking to alone.
        if let Ok(m) = rt.store.add_message(&h.from, "assistant", &format!("**@{name}:** {text}")) { let _ = rt.events.send(crate::Event::Message(m)); }
        return;
    }
    let msg = format!("[Reply from {name}] {text}");
    let _ = rt.send_marked(&h.from, &msg, &msg, None).await;
}

/// Does `text` mention `name` as `@name` (case-insensitive, whole word)?
pub(crate) fn mentions(text: &str, name: &str) -> bool {
    let (t, tag) = (text.to_lowercase(), format!("@{}", name.to_lowercase()));
    let name_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    t.match_indices(&tag).any(|(i, _)| {
        t[..i].chars().next_back().is_none_or(|c| !name_char(c)) && t[i + tag.len()..].chars().next().is_none_or(|c| !name_char(c))
    })
}

/// The user wrote `@name` in `from_id`'s chat: hand the message to each mentioned agent, show their answers in
/// this chat. Returns false when nobody was mentioned (a normal message).
pub async fn ping(rt: &Arc<Runtime>, from_id: &str, text: &str) -> anyhow::Result<bool> {
    let agents = rt.store.agents()?;
    let Some(from) = agents.iter().find(|a| a.id == from_id) else { return Ok(false) };
    let targets: Vec<_> = agents.iter().filter(|a| a.id != from_id && mentions(text, &a.name)).collect();
    if targets.is_empty() { return Ok(false); }
    let m = rt.store.add_message(from_id, "user", text)?;
    let _ = rt.events.send(crate::Event::Message(m));
    for to in targets {
        rt.broker.audit_note("handoff", json!({"from": from.name, "to": to.name, "by": "user"}));
        let shown = format!("[Task from {}] {text}", from.name);
        let actual = format!("{shown}\n\n(The user pinged you from {}'s chat. Answer it; your reply is shown there automatically.)", from.name);
        rt.send_marked(&to.id, &shown, &actual, Some(Handoff { from: from_id.into(), chain: vec![from_id.into()], quiet: true, team: None })).await?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::mentions;
    #[test] fn mentions_need_a_whole_word() {
        assert!(mentions("hey @Worker do it", "worker"));
        assert!(mentions("@worker", "worker"));
        assert!(!mentions("mail me@worker.com", "worker"));
        assert!(!mentions("@workers", "worker"));
        assert!(!mentions("no mention", "worker"));
    }
}
