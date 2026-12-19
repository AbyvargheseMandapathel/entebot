//! Permission broker: every risky action a driver is asked about becomes one decision.
//! Full access answers at once with the least permanent "allow"; Ask first parks the request,
//! tells every client, and waits for `resolve`.
use crate::{store::Store, Event};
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
}

impl Broker {
    pub fn new(events: broadcast::Sender<Event>, store: Arc<Store>) -> Arc<Self> {
        Arc::new(Self { events, store, pending: Mutex::new(HashMap::new()) })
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
        if access != "ask" {
            return Self::least_permanent_allow(&options);
        }
        let request_id = uuid::Uuid::new_v4().to_string();
        let info = PendingPermission { request_id: request_id.clone(), agent_id: agent_id.into(), title: title.into(), options };
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(request_id.clone(), Waiting { info: info.clone(), tx });
        let _ = self.store.log_event(agent_id, "permission", &serde_json::json!({"request_id": request_id, "title": title}));
        let _ = self.events.send(Event::Permission(info));
        let chosen = rx.await.ok().flatten();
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
