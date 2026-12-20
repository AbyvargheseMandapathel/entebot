//! Permission broker: every risky action a driver is asked about becomes one decision.
//! Full access answers at once with the least permanent "allow"; Ask first parks the request,
//! tells every client, and waits for `resolve`.
use crate::{store::Store, Event};
use ente_audit::AuditLog;
use ente_policy::{Action, Decision as Verdict, Engine, ExecMode, Grant, Origin, Policy, Risk};
use serde::Serialize;
use std::{collections::HashMap, sync::{Arc, Mutex}};
use tokio::sync::{broadcast, oneshot};

#[derive(Clone, Debug, Serialize)]
pub struct PermissionOption {
    pub id: String,
    pub name: String,
    /// ACP kind: allow_once | allow_always | reject_once | reject_always
    pub kind: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PendingPermission {
    pub request_id: String,
    pub agent_id: String,
    pub title: String,
    pub options: Vec<PermissionOption>,
}

struct Waiting {
    info: PendingPermission,
    tx: oneshot::Sender<Option<String>>,
}

pub struct Broker {
    events: broadcast::Sender<Event>,
    store: Arc<Store>,
    pending: Mutex<HashMap<String, Waiting>>,
    /// Central authorization: every request is evaluated here before anything is allowed.
    engine: Mutex<Engine>,
    /// Tamper-evident record of every request and decision (in memory; rows also go to the event log).
    audit: Mutex<AuditLog>,
    /// Agents that have read page content since the user last spoke.
    tainted: Mutex<std::collections::HashSet<String>>,
}

impl Broker {
    pub fn new(events: broadcast::Sender<Event>, store: Arc<Store>) -> Arc<Self> {
        // Resume the persisted chain so history survives restarts.
        let audit_rows = store.audit_load().unwrap_or_default();
        Arc::new(Self { events, store, pending: Mutex::new(HashMap::new()), engine: Mutex::new(Engine::new(Policy::default())), audit: Mutex::new(AuditLog::from_entries(audit_rows)), tainted: Default::default() })
    }

    fn now() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

    /// Emergency stop, independent of any model: denies every request and cancels all waiting ones.
    pub fn stop_all(&self) {
        self.engine.lock().unwrap().stop_all();
        let ids: Vec<String> = self.pending.lock().unwrap().values().map(|w| w.info.agent_id.clone()).collect();
        for id in ids { self.cancel_agent(&id); }
        self.record("emergency_stop", serde_json::json!({}));
    }
    pub fn is_stopped(&self) -> bool { self.engine.lock().unwrap().is_stopped() }
    pub fn resume(&self) { self.engine.lock().unwrap().resume(); }
    /// Forget every "approve for session" grant.
    pub fn revoke_grants(&self) { self.engine.lock().unwrap().revoke_all(); }
    /// Audit chain copy and whether it verifies.
    pub fn audit_log(&self) -> (Vec<ente_audit::Entry>, bool) {
        let e = self.audit.lock().unwrap().entries().to_vec();
        let ok = AuditLog::verify(&e).is_none();
        (e, ok)
    }
    fn record(&self, kind: &str, data: serde_json::Value) {
        let mut log = self.audit.lock().unwrap();
        let e = log.append(Self::now(), kind, &data).clone();
        // Persisted under the same lock so rows land in chain order.
        if let Err(err) = self.store.audit_append(&e) { eprintln!("audit persist failed: {err}"); }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    fn least_permanent_allow(options: &[PermissionOption]) -> Option<String> {
        options.iter().find(|o| o.kind == "allow_once")
            .or_else(|| options.iter().find(|o| o.kind == "allow_always"))
            .map(|o| o.id.clone())
    }

    /// Decide one request. `None` means cancelled (no option chosen).
    pub async fn request(&self, agent_id: &str, access: &str, title: &str, options: Vec<PermissionOption>) -> Option<String> {
        // "full" access is a low-risk request (auto-approved); "ask" is medium, which the default policy gates.
        let action = Action {
            agent_id: agent_id.into(), tool: "agent.permission".into(), action: "request".into(), resource: title.into(),
            workspace: String::new(), mode: ExecMode::Sandbox, origin: Origin::Agent,
            risk: if access == "ask" { Risk::Medium } else { Risk::Low },
        };
        self.request_action(action, title, options, None).await
    }

    /// Mark that an agent has read page content: what it does next may be driven by that (untrusted) text.
    pub fn mark_untrusted(&self, agent_id: &str) { self.tainted.lock().unwrap().insert(agent_id.into()); }
    /// A new user message resets that: the user is steering again.
    pub fn clear_untrusted(&self, agent_id: &str) { self.tainted.lock().unwrap().remove(agent_id); }
    pub fn is_untrusted(&self, agent_id: &str) -> bool { self.tainted.lock().unwrap().contains(agent_id) }

    /// Authorize a tool call. `auto_allow_up_to`: approval-level risks up to this are allowed without
    /// asking (the agent's own "Full access" choice), but never for untrusted-origin or higher risks.
    /// Returns true when the call may run.
    pub async fn authorize_tool(&self, mut action: Action, title: &str, auto_allow_up_to: Option<Risk>) -> bool {
        if self.is_untrusted(&action.agent_id) && action.risk >= Risk::Medium && action.origin == Origin::Agent
            && matches!(action.tool.as_str(), "browser.navigate" | "browser.type") {
            action.origin = Origin::UntrustedContent;
        }
        let opts = vec![
            PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
            PermissionOption { id: "reject".into(), name: "Reject".into(), kind: "reject_once".into() },
        ];
        self.request_action(action, title, opts, auto_allow_up_to).await.as_deref() == Some("allow")
    }

    /// Record a call refused before policy evaluation (hard blocks).
    /// Record that something ran. Callers pass names only, never secret values.
    pub fn audit_note(&self, kind: &str, data: serde_json::Value) { self.record(kind, data); }
    pub fn audit_denied(&self, agent_id: &str, tool: &str, resource: &str, reason: &str) {
        self.record("tool_denied", serde_json::json!({"agent": agent_id, "tool": tool, "resource": resource, "reason": reason}));
    }

    async fn request_action(&self, action: Action, title: &str, options: Vec<PermissionOption>, auto_allow_up_to: Option<Risk>) -> Option<String> {
        let agent_id = action.agent_id.clone();
        let agent_id = agent_id.as_str();
        let digest = action.digest();
        let mut verdict = self.engine.lock().unwrap().evaluate(&action, Self::now());
        let mut auto = false;
        if let Verdict::RequireApproval { risk, .. } = &verdict {
            if auto_allow_up_to.is_some_and(|m| *risk <= m) && action.origin == Origin::Agent {
                verdict = Verdict::Allow;
                auto = true;
            }
        }
        self.record("permission_evaluated", serde_json::json!({"agent": agent_id, "tool": action.tool, "title": title, "digest": digest, "origin": action.origin, "risk": action.risk, "auto_allowed_by_access": auto, "verdict": verdict}));
        match verdict {
            Verdict::Allow => return Self::least_permanent_allow(&options),
            Verdict::Deny { .. } | Verdict::RequireUserTakeover { .. } => {
                return options.iter().find(|o| o.kind.starts_with("reject")).map(|o| o.id.clone());
            }
            Verdict::RequireApproval { .. } => {}
        }
        let request_id = uuid::Uuid::new_v4().to_string();
        let kinds: HashMap<String, String> = options.iter().map(|o| (o.id.clone(), o.kind.clone())).collect();
        let info = PendingPermission { request_id: request_id.clone(), agent_id: agent_id.into(), title: title.into(), options };
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(request_id.clone(), Waiting { info: info.clone(), tx });
        let _ = self.store.log_event(agent_id, "permission", &serde_json::json!({"request_id": request_id, "title": title}));
        let _ = self.events.send(Event::Permission(info));
        let chosen = rx.await.ok().flatten();
        // "Allow always" becomes a session grant bound to this exact request, so it is not asked again.
        if chosen.as_ref().and_then(|c| kinds.get(c)).is_some_and(|k| k == "allow_always") {
            self.engine.lock().unwrap().grant(&action, Grant::Session);
        }
        self.record("permission_resolved", serde_json::json!({"agent": agent_id, "digest": digest, "option": chosen}));
        let _ = self.store.log_event(agent_id, "permission_resolved", &serde_json::json!({"request_id": request_id, "option": chosen}));
        let _ = self.events.send(Event::PermissionResolved { agent_id: agent_id.into(), request_id });
        chosen
    }

    /// Answer a parked request. False when it is unknown (already answered, or the turn ended).
    /// An option id that the request did not offer is refused.
    pub fn resolve(&self, request_id: &str, option_id: Option<String>) -> bool {
        let mut p = self.pending.lock().unwrap();
        let Some(w) = p.get(request_id) else { return false };
        if let Some(o) = &option_id {
            if !w.info.options.iter().any(|x| &x.id == o) { return false; }
        }
        let w = p.remove(request_id).unwrap();
        let _ = w.tx.send(option_id);
        true
    }

    /// Cancel everything an agent is waiting on (its turn was stopped).
    pub fn cancel_agent(&self, agent_id: &str) {
        let mut p = self.pending.lock().unwrap();
        let ids: Vec<String> = p.iter().filter(|(_, w)| w.info.agent_id == agent_id).map(|(k, _)| k.clone()).collect();
        for id in ids {
            if let Some(w) = p.remove(&id) { let _ = w.tx.send(None); }
        }
    }

    pub fn pending(&self, agent_id: &str) -> Vec<PendingPermission> {
        self.pending.lock().unwrap().values().filter(|w| w.info.agent_id == agent_id).map(|w| w.info.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn opts() -> Vec<PermissionOption> {
        vec![
            PermissionOption { id: "a".into(), name: "Allow".into(), kind: "allow_once".into() },
            PermissionOption { id: "r".into(), name: "Reject".into(), kind: "reject_once".into() },
        ]
    }
    fn broker() -> Arc<Broker> {
        let (ev, _) = broadcast::channel(16);
        Broker::new(ev, Arc::new(Store::open(":memory:").unwrap()))
    }
    #[tokio::test]
    async fn full_access_allows_and_is_audited() {
        let b = broker();
        assert_eq!(b.request("ag", "full", "run ls", opts()).await.as_deref(), Some("a"));
        let (log, intact) = b.audit_log();
        assert!(intact && log.len() == 1);
    }
    #[tokio::test]
    async fn emergency_stop_rejects_even_full_access_until_resume() {
        let b = broker();
        b.stop_all();
        assert_eq!(b.request("ag", "full", "run ls", opts()).await.as_deref(), Some("r"));
        b.resume();
        assert_eq!(b.request("ag", "full", "run ls", opts()).await.as_deref(), Some("a"));
        assert!(b.audit_log().1);
    }
    #[tokio::test]
    async fn ask_access_parks_until_resolved() {
        let b = broker();
        let b2 = b.clone();
        let t = tokio::spawn(async move { b2.request("ag", "ask", "rm x", opts()).await });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let p = b.pending("ag");
        assert_eq!(p.len(), 1);
        assert!(b.resolve(&p[0].request_id, Some("r".into())));
        assert_eq!(t.await.unwrap().as_deref(), Some("r"));
    }
    #[tokio::test]
    async fn audit_chain_survives_restart_and_is_append_only() {
        let path = std::env::temp_dir().join(format!("ente-audit-{}.db", uuid::Uuid::new_v4()));
        let p = path.to_str().unwrap();
        {
            let (ev, _) = broadcast::channel(16);
            let b = Broker::new(ev, Arc::new(Store::open(p).unwrap()));
            b.request("ag", "full", "one", opts()).await;
        }
        let (ev, _) = broadcast::channel(16);
        let store = Arc::new(Store::open(p).unwrap());
        let b = Broker::new(ev, store.clone());
        b.request("ag", "full", "two", opts()).await;
        let (log, intact) = b.audit_log();
        assert_eq!(log.len(), 2);
        assert!(intact);
        assert_eq!(store.audit_load().unwrap().len(), 2);
        let c = rusqlite::Connection::open(p).unwrap();
        assert!(c.execute("DELETE FROM audit", []).is_err());
        assert!(c.execute("UPDATE audit SET data='x'", []).is_err());
        drop((c, b, store));
        let _ = std::fs::remove_file(&path);
    }
}
