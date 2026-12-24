//! Asks the account service to notify the paired phones. Sends only what kind of thing happened, never
//! chat text. Every approval request is pushed. A reply is pushed only when that agent's conversation was
//! last driven from a phone, so working at the desktop does not make the phone buzz on every answer.
use crate::{Config, http_client};
use kochukunj_core::{Event, runtime::Runtime};
use std::{collections::HashMap, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};

/// How long after the phone's last message a reply still counts as one the phone waits for.
const PHONE_WINDOW: Duration = Duration::from_secs(6 * 3600);
/// Replies close together make one notification (the phone shows one per kind anyway).
const REPLY_GAP: Duration = Duration::from_secs(20);
const PERMISSION_GAP: Duration = Duration::from_secs(3);
/// The account service has no push set up: ask again only after this long.
const OFF_PAUSE: Duration = Duration::from_secs(30 * 60);

static PHONE_AGENTS: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

/// Called for every request a phone makes. Sending a message to an agent makes its replies worth a push.
pub(crate) fn note_phone_request(method: &str, path: &str) {
    if method != "POST" { return; }
    let segs: Vec<&str> = path.split('?').next().unwrap_or("").split('/').collect();
    // /api/agents/{id}/messages and /api/agents/{id}/messages/{mid}/resend
    if segs.len() >= 5 && segs[1] == "api" && segs[2] == "agents" && segs[4] == "messages" {
        let mut m = PHONE_AGENTS.lock().unwrap();
        m.retain(|_, t| t.elapsed() < PHONE_WINDOW);
        m.insert(segs[3].to_string(), Instant::now());
    }
}

fn phone_driven(agent: &str) -> bool { PHONE_AGENTS.lock().unwrap().get(agent).is_some_and(|t| t.elapsed() < PHONE_WINDOW) }

/// What to push for one runtime event, if anything.
pub(crate) fn kind_for(ev: &Event) -> Option<&'static str> {
    match ev {
        Event::Permission(_) => Some("permission"),
        Event::Message(m) if m.role == "assistant" && phone_driven(&m.agent_id) => Some("reply"),
        _ => None,
    }
}

/// Runs for as long as remote access is on, independent of the Signal connection, so a phone is still
/// told when Signal is down for a moment.
pub async fn watch(cfg: Config, rt: Arc<Runtime>) {
    let mut events = rt.events.subscribe();
    let http = http_client();
    let mut last: HashMap<&'static str, Instant> = HashMap::new();
    let mut off_until: Option<Instant> = None;
    let mut warned = false;
    loop {
        let ev = match events.recv().await {
            Ok(ev) => ev,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let Some(kind) = kind_for(&ev) else { continue };
        if off_until.is_some_and(|t| t > Instant::now()) { continue; }
        let gap = if kind == "permission" { PERMISSION_GAP } else { REPLY_GAP };
        if last.get(kind).is_some_and(|t| t.elapsed() < gap) { continue; }
        last.insert(kind, Instant::now());
        let r = http.post(format!("{}/v1/push", cfg.account_url)).bearer_auth(&cfg.session)
            .json(&serde_json::json!({"host_id": cfg.host_id, "kind": kind})).send().await;
        match r {
            Ok(r) if r.status().is_success() => { warned = false; }
            Ok(r) if r.status() == 404 => {
                if !warned { eprintln!("remote: the account service has no push notifications set up"); warned = true; }
                off_until = Some(Instant::now() + OFF_PAUSE);
            }
            Ok(r) => eprintln!("remote: push refused: HTTP {}", r.status()),
            Err(e) => eprintln!("remote: push failed: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kochukunj_core::Message;

    fn reply(agent: &str) -> Event { Event::Message(Message { id: "m".into(), agent_id: agent.into(), role: "assistant".into(), text: "secret".into(), ts: 0, author: String::new() }) }

    #[test]
    fn replies_are_pushed_only_for_conversations_the_phone_drives() {
        assert_eq!(kind_for(&reply("push-test-a")), None, "desktop conversation");
        note_phone_request("GET", "/api/agents/push-test-a/messages");
        assert_eq!(kind_for(&reply("push-test-a")), None, "reading is not driving");
        note_phone_request("POST", "/api/agents/push-test-a/messages");
        assert_eq!(kind_for(&reply("push-test-a")), Some("reply"));
        assert_eq!(kind_for(&reply("push-test-b")), None, "other agents are unaffected");
        note_phone_request("POST", "/api/agents/push-test-b/messages/m1/resend");
        assert_eq!(kind_for(&reply("push-test-b")), Some("reply"));
        let user = Event::Message(Message { id: "m".into(), agent_id: "push-test-a".into(), role: "user".into(), text: "x".into(), ts: 0, author: String::new() });
        assert_eq!(kind_for(&user), None, "the user's own message");
        note_phone_request("POST", "/api/agents/push-test-c/cancel");
        assert_eq!(kind_for(&reply("push-test-c")), None);
    }
}
