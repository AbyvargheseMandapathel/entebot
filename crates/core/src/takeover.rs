//! Two guards around what agents run: the browser take-over (the user drives an agent's browser, to sign in,
//! while the agent waits) and the allowlist of commands local (stdio) connectors may start.
use crate::runtime::Runtime;
use std::collections::{HashMap, HashSet};

/// Who has each agent's browser: `taken` while the user drives it; `asked` holds the agent's request to the user;
/// `done` how that request ended (true: handed back, false: declined), read once by the waiting agent.
#[derive(Default)]
pub(crate) struct BrowserCtl { pub(crate) taken: HashSet<String>, pub(crate) asked: HashMap<String, String>, pub(crate) done: HashMap<String, bool> }

impl Runtime {
    // ---- local connectors: an allowlist of commands ----

    /// Commands the user allowed for local (stdio) connectors, plus any in KOCHUKUNJ_MCP_STDIO_ALLOWED (one per line or `;`).
    pub fn stdio_allowlist(&self) -> Vec<String> {
        let mut v = self.stdio_allowed_saved();
        if let Ok(env) = std::env::var("KOCHUKUNJ_MCP_STDIO_ALLOWED") { v.extend(env.split(['\n', ';']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())); }
        v
    }
    pub fn stdio_allowed(&self, command: &str) -> bool { let c = command.trim(); !c.is_empty() && self.stdio_allowlist().iter().any(|a| a == c) }
    fn stdio_allowed_saved(&self) -> Vec<String> { self.store.setting("mcp.stdio_allowed").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default() }
    /// Allow (or stop allowing) one exact command.
    pub fn set_stdio_allowed(&self, command: &str, on: bool) -> anyhow::Result<()> {
        let mut v = self.stdio_allowed_saved();
        let c = command.trim().to_string();
        v.retain(|x| x != &c);
        if on && !c.is_empty() { v.push(c); }
        self.store.set_setting("mcp.stdio_allowed", &serde_json::to_string(&v)?)
    }

    // ---- browser take-over: the user drives the agent's browser (to sign in), then hands it back ----

    /// The user has the agent's browser: its browser actions wait until it is handed back.
    pub fn browser_taken(&self, agent_id: &str) -> bool { self.browser_ctl.lock().unwrap().taken.contains(agent_id) }
    /// What the agent asked the user to do in its browser, while it waits.
    pub fn browser_request(&self, agent_id: &str) -> Option<String> { self.browser_ctl.lock().unwrap().asked.get(agent_id).cloned() }
    /// "take", "release" (hand back) or "dismiss" (decline the agent's request).
    pub fn browser_control(&self, agent_id: &str, action: &str) -> anyhow::Result<()> {
        let mut c = self.browser_ctl.lock().unwrap();
        match action {
            "take" => { c.taken.insert(agent_id.to_string()); }
            "release" => { c.taken.remove(agent_id); c.asked.remove(agent_id); c.done.insert(agent_id.to_string(), true); }
            "dismiss" => { c.asked.remove(agent_id); c.done.insert(agent_id.to_string(), false); }
            _ => anyhow::bail!("action is take, release or dismiss"),
        }
        drop(c);
        self.browser_changed.notify_waiters();
        self.broker.audit_note("browser_control", serde_json::json!({"agent": agent_id, "action": action}));
        Ok(())
    }
    /// Wait while the user has the agent's browser (at most `limit`). False if it was not handed back in time.
    pub async fn wait_browser_free(&self, agent_id: &str, limit: std::time::Duration) -> bool {
        self.wait_browser(limit, || (!self.browser_taken(agent_id)).then_some(())).await.is_some()
    }
    /// Wait (at most `limit`) until `check` gives a value, re-checking each time the take-over state changes.
    async fn wait_browser<T>(&self, limit: std::time::Duration, check: impl Fn() -> Option<T>) -> Option<T> {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            // Listen before checking, so a change between the check and the wait is not missed.
            let changed = self.browser_changed.notified();
            if let Some(v) = check() { return Some(v); }
            if tokio::time::timeout_at(deadline, changed).await.is_err() { return None; }
        }
    }
    /// The agent asks the user to take over (to sign in, solve a check...). Resolves to true when the user handed
    /// the browser back, false when they declined or did not answer within `limit`.
    pub async fn ask_browser_takeover(&self, agent_id: &str, reason: &str, limit: std::time::Duration) -> bool {
        { let mut c = self.browser_ctl.lock().unwrap(); c.asked.insert(agent_id.to_string(), reason.to_string()); c.done.remove(agent_id); }
        let answer = self.wait_browser(limit, || self.browser_ctl.lock().unwrap().done.remove(agent_id)).await;
        if answer.is_none() { self.browser_ctl.lock().unwrap().asked.remove(agent_id); }
        answer.unwrap_or(false)
    }

}
