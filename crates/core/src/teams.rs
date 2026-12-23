//! Group chats: several agents in one thread. A message that @mentions members goes to them; any other
//! message goes to the lead, which splits the work with `delegate_to_agent` and has members check each
//! other. Every answer, and every "asked @X", is posted in the group's thread under its author's name.
//!
//! Each member still works in its own session (and its own chat shows what it was asked); the group thread
//! is what the user reads.
use crate::runtime::{Handoff, Runtime};
use crate::store::Team;
use std::sync::Arc;

pub const PREFIX: &str = "team-";
pub const MAX_MEMBERS: usize = 8;
/// Handoffs inside a group per user message.
pub const MAX_ROUNDS: usize = 12;
/// Recent messages from the group's thread that a member gets with each task.
const CONTEXT: usize = 16;

pub fn is_team(id: &str) -> bool { id.starts_with(PREFIX) }

pub fn clip(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if t.len() < s.len() { format!("{t}…") } else { t }
}

/// Post a message in the group's thread and tell every client.
pub fn post(rt: &Arc<Runtime>, team: &str, role: &str, text: &str, author: &str) {
    if let Ok(m) = rt.store.add_message_by(team, role, text, author) { let _ = rt.events.send(crate::Event::Message(m)); }
}

/// Check a group's name and members (real agents, 2 to 8, no repeats); the lead defaults to the first member.
pub fn validate(rt: &Arc<Runtime>, name: &str, members: &[String], lead: Option<&str>) -> anyhow::Result<(String, Vec<String>, String)> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 { anyhow::bail!("Give the group a name (at most 60 characters)."); }
    let agents = rt.store.agents()?;
    let mut out: Vec<String> = Vec::new();
    for m in members {
        if !agents.iter().any(|a| &a.id == m) { anyhow::bail!("unknown agent `{m}`"); }
        if !out.contains(m) { out.push(m.clone()); }
    }
    if out.len() < 2 { anyhow::bail!("A group chat needs at least two agents."); }
    if out.len() > MAX_MEMBERS { anyhow::bail!("A group chat has at most {MAX_MEMBERS} agents."); }
    let lead = lead.filter(|l| out.iter().any(|m| m == l)).map(String::from).unwrap_or_else(|| out[0].clone());
    Ok((name.to_string(), out, lead))
}

pub fn create(rt: &Arc<Runtime>, name: &str, members: &[String], lead: Option<&str>) -> anyhow::Result<Team> {
    let (name, members, lead) = validate(rt, name, members, lead)?;
    let t = Team { id: format!("{PREFIX}{}", crate::store::new_id()), name, members, lead, created: crate::store::now_ms() };
    rt.store.save_team(&t)?;
    Ok(t)
}

/// The user wrote in a group: send it to the members it @mentions, or else to the lead.
pub async fn send(rt: &Arc<Runtime>, team_id: &str, text: &str) -> anyhow::Result<()> {
    let team = rt.store.team(team_id).ok_or_else(|| anyhow::anyhow!("group chat not found"))?;
    let agents = rt.store.agents()?;
    let members: Vec<&crate::Agent> = team.members.iter().filter_map(|id| agents.iter().find(|a| &a.id == id)).collect();
    if members.is_empty() { anyhow::bail!("this group has no agents left"); }
    let lead = members.iter().find(|a| a.id == team.lead).copied().unwrap_or(members[0]);
    let mut targets: Vec<&crate::Agent> = members.iter().copied().filter(|a| crate::handoff::mentions(text, &a.name)).collect();
    if targets.is_empty() { targets.push(lead); }

    let history = rt.store.messages(team_id, CONTEXT)?;
    post(rt, team_id, "user", text, "");
    rt.teams.lock().unwrap().rounds.insert(team_id.to_string(), 0);
    let roster: Vec<String> = members.iter().map(|a| if a.id == lead.id { format!("{} (lead)", a.name) } else { a.name.clone() }).collect();
    let transcript: Vec<String> = history.iter().filter(|m| m.role != "system").map(|m| {
        let who = match (m.role.as_str(), agents.iter().find(|a| a.id == m.author)) { ("user", _) => "User".to_string(), (_, Some(a)) => a.name.clone(), _ => "Agent".into() };
        format!("{who}: {}", clip(&m.text, 600))
    }).collect();
    for to in targets {
        let role = if to.id == lead.id && !crate::handoff::mentions(text, &to.name) {
            "You lead this group. If the work splits, hand parts to members with delegate_to_agent (one task each, with everything they need, since they cannot see this thread); their answers come back to you. When a result matters, ask another member to check it. Then give the user the combined answer. Small questions you can answer yourself."
        } else {
            "The user asked you directly. Answer; you may hand a part to another member with delegate_to_agent."
        };
        let actual = format!(
            "[Group chat \"{}\": {}. You are {}. Your reply is posted in the group.]\n{}{}\n\nNew message from the user: {text}\n\n({role})",
            team.name, roster.join(", "), to.name,
            if transcript.is_empty() { String::new() } else { "Recent messages in the group:\n".into() },
            transcript.join("\n"),
        );
        let shown = format!("[Group {}] {text}", team.name);
        rt.send_marked(&to.id, &shown, &actual, Some(Handoff { from: team_id.into(), chain: vec![], quiet: true, team: Some(team_id.into()) })).await?;
    }
    Ok(())
}

/// Stop every member's work.
pub async fn cancel(rt: &Arc<Runtime>, team_id: &str) -> bool {
    let Some(t) = rt.store.team(team_id) else { return false };
    let mut any = false;
    for m in &t.members { any |= rt.cancel(m).await; }
    any
}

/// An agent was deleted: take it out of every group (a group left with fewer than two keeps its thread).
pub fn forget_agent(rt: &Arc<Runtime>, agent_id: &str) {
    for mut t in rt.store.teams() {
        if !t.members.iter().any(|m| m == agent_id) { continue; }
        t.members.retain(|m| m != agent_id);
        if t.lead == agent_id { t.lead = t.members.first().cloned().unwrap_or_default(); }
        let _ = rt.store.save_team(&t);
    }
}
