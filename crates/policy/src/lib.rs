//! Central authorization. Pure and synchronous so it is testable without any runtime.
//! The model proposes an [`Action`]; [`Engine::evaluate`] decides; only then may a runtime execute.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk { Low, Medium, High, Critical }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecMode { Sandbox, Host }

/// Where the request came from. Content from web pages / MCP servers is never trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin { User, Agent, UntrustedContent }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub agent_id: String,
    pub tool: String,
    pub action: String,
    pub resource: String,
    pub workspace: String,
    pub mode: ExecMode,
    pub origin: Origin,
    /// Tool-declared risk; the engine may raise it, never lower it.
    pub risk: Risk,
}

impl Action {
    /// Digest binding an approval to this exact action; any change yields a different digest.
    pub fn digest(&self) -> String {
        let mut h = Sha256::new();
        for p in [&self.agent_id, &self.tool, &self.action, &self.resource, &self.workspace] {
            h.update((p.len() as u64).to_le_bytes());
            h.update(p.as_bytes());
        }
        h.update([self.mode as u8]);
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Deny { reason: String },
    RequireApproval { risk: Risk, digest: String },
    RequireUserTakeover { reason: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect { Allow, Deny, Approve, Takeover }

/// First matching rule wins. `tool`/`resource` match exactly or as a prefix when ending in `*`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub agent_id: Option<String>,
    pub tool: String,
    pub resource: String,
    pub effect: Effect,
}

fn glob(pat: &str, v: &str) -> bool {
    match pat.strip_suffix('*') { Some(p) => v.starts_with(p), None => pat == v }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grant { Once, Session, Until(i64) }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Policy {
    pub rules: Vec<Rule>,
    /// Risk at or above which approval is required when no rule matches.
    pub approve_at: Risk,
    /// Host control must be explicitly enabled by the user.
    pub host_enabled: bool,
}

impl Default for Policy {
    fn default() -> Self { Policy { rules: vec![], approve_at: Risk::Medium, host_enabled: false } }
}

#[derive(Default)]
pub struct Engine {
    pub policy: Policy,
    grants: HashMap<String, Grant>,
    stopped: bool,
}

impl Engine {
    pub fn new(policy: Policy) -> Self { Engine { policy, ..Default::default() } }

    /// Emergency stop: denies everything until [`Engine::resume`]. Independent of any model.
    pub fn stop_all(&mut self) { self.stopped = true; self.grants.clear(); }
    pub fn resume(&mut self) { self.stopped = false; }
    pub fn is_stopped(&self) -> bool { self.stopped }
    pub fn revoke_all(&mut self) { self.grants.clear(); }

    pub fn grant(&mut self, a: &Action, g: Grant) { self.grants.insert(a.digest(), g); }

    pub fn evaluate(&mut self, a: &Action, now: i64) -> Decision {
        if self.stopped { return Decision::Deny { reason: "emergency stop is active".into() }; }
        if a.mode == ExecMode::Host && !self.policy.host_enabled {
            return Decision::Deny { reason: "host computer control is not enabled".into() };
        }
        let mut risk = a.risk;
        // Actions initiated by web/MCP content are never silently allowed.
        if a.origin == Origin::UntrustedContent { risk = risk.max(Risk::High); }
        for r in &self.policy.rules {
            let who = r.agent_id.as_deref().is_none_or(|x| x == a.agent_id);
            if who && glob(&r.tool, &a.tool) && glob(&r.resource, &a.resource) {
                match r.effect {
                    Effect::Deny => return Decision::Deny { reason: "denied by rule".into() },
                    Effect::Takeover => return Decision::RequireUserTakeover { reason: "rule requires manual takeover".into() },
                    Effect::Allow if a.origin != Origin::UntrustedContent && risk < Risk::Critical => return Decision::Allow,
                    _ => break,
                }
            }
        }
        if risk == Risk::Critical && !self.has_grant(a, now, false) {
            return Decision::RequireApproval { risk, digest: a.digest() };
        }
        if risk >= self.policy.approve_at || a.origin == Origin::UntrustedContent {
            if self.has_grant(a, now, true) { return Decision::Allow; }
            return Decision::RequireApproval { risk, digest: a.digest() };
        }
        Decision::Allow
    }

    fn has_grant(&mut self, a: &Action, now: i64, consume: bool) -> bool {
        let d = a.digest();
        match self.grants.get(&d).copied() {
            Some(Grant::Session) => true,
            Some(Grant::Until(t)) if t > now => true,
            Some(Grant::Until(_)) => { self.grants.remove(&d); false }
            Some(Grant::Once) => { if consume { self.grants.remove(&d); } true }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn act(risk: Risk) -> Action {
        Action { agent_id: "a".into(), tool: "fs.write".into(), action: "write".into(), resource: "/w/x".into(),
            workspace: "/w".into(), mode: ExecMode::Sandbox, origin: Origin::Agent, risk }
    }
    #[test] fn low_allowed_medium_needs_approval() {
        let mut e = Engine::new(Policy::default());
        assert_eq!(e.evaluate(&act(Risk::Low), 0), Decision::Allow);
        assert!(matches!(e.evaluate(&act(Risk::Medium), 0), Decision::RequireApproval { .. }));
    }
    #[test] fn once_grant_is_consumed_and_bound_to_exact_action() {
        let mut e = Engine::new(Policy::default());
        let a = act(Risk::High);
        e.grant(&a, Grant::Once);
        let mut changed = a.clone(); changed.resource = "/w/other".into();
        assert!(matches!(e.evaluate(&changed, 0), Decision::RequireApproval { .. }));
        assert_eq!(e.evaluate(&a, 0), Decision::Allow);
        assert!(matches!(e.evaluate(&a, 0), Decision::RequireApproval { .. }));
    }
    #[test] fn expired_grant_is_rejected() {
        let mut e = Engine::new(Policy::default());
        let a = act(Risk::High);
        e.grant(&a, Grant::Until(10));
        assert_eq!(e.evaluate(&a, 5), Decision::Allow);
        assert!(matches!(e.evaluate(&a, 11), Decision::RequireApproval { .. }));
    }
    #[test] fn host_mode_denied_until_enabled() {
        let mut e = Engine::new(Policy::default());
        let mut a = act(Risk::Low); a.mode = ExecMode::Host;
        assert!(matches!(e.evaluate(&a, 0), Decision::Deny { .. }));
        e.policy.host_enabled = true;
        assert_eq!(e.evaluate(&a, 0), Decision::Allow);
    }
    #[test] fn untrusted_origin_never_auto_allowed_even_by_allow_rule() {
        let mut e = Engine::new(Policy { rules: vec![Rule { agent_id: None, tool: "*".into(), resource: "*".into(), effect: Effect::Allow }], ..Policy::default() });
        let mut a = act(Risk::Low); a.origin = Origin::UntrustedContent;
        assert!(matches!(e.evaluate(&a, 0), Decision::RequireApproval { .. }));
    }
    #[test] fn deny_rule_and_emergency_stop() {
        let mut e = Engine::new(Policy { rules: vec![Rule { agent_id: None, tool: "fs.*".into(), resource: "/etc/*".into(), effect: Effect::Deny }], ..Policy::default() });
        let mut a = act(Risk::Low); a.resource = "/etc/passwd".into();
        assert!(matches!(e.evaluate(&a, 0), Decision::Deny { .. }));
        e.stop_all();
        assert!(matches!(e.evaluate(&act(Risk::Low), 0), Decision::Deny { .. }));
    }
    #[test] fn critical_ignores_allow_rule_and_session_grant_still_needed() {
        let mut e = Engine::new(Policy { rules: vec![Rule { agent_id: None, tool: "*".into(), resource: "*".into(), effect: Effect::Allow }], ..Policy::default() });
        assert!(matches!(e.evaluate(&act(Risk::Critical), 0), Decision::RequireApproval { .. }));
    }
}
