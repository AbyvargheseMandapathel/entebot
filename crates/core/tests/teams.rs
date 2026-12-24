//! Group chats: the lead answers plain messages, @mentioned members answer directly, and every answer lands
//! in the group's thread under its author. Pages: an agent saves, updates and lists its own pages.
use kochukunj_core::{provider::Provider, runtime::Runtime, store::Store, teams, Event};
use std::time::Duration;

async fn replies(rx: &mut tokio::sync::broadcast::Receiver<Event>, thread: &str, n: usize) -> Vec<kochukunj_core::Message> {
    let mut got = vec![];
    tokio::time::timeout(Duration::from_secs(15), async {
        while got.len() < n {
            if let Ok(Event::Message(m)) = rx.recv().await { if m.agent_id == thread && m.role == "assistant" { got.push(m); } }
        }
    }).await.expect("replies in the group");
    got
}

#[tokio::test]
async fn group_chat_routes_to_the_lead_or_the_mentioned() {
    let dir = std::env::temp_dir().join(format!("kochukunj-team-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("Ada", "", "default", "", dir.join("a").to_str().unwrap()).unwrap();
    let b = rt.store.create_agent("Bob", "", "default", "", dir.join("b").to_str().unwrap()).unwrap();
    assert!(teams::create(&rt, "Solo", &[a.id.clone()], None).is_err(), "two members at least");
    let t = teams::create(&rt, "Crew", &[a.id.clone(), b.id.clone()], None).unwrap();
    assert!(teams::is_team(&t.id) && t.lead == a.id);

    let mut rx = rt.events.subscribe();
    teams::send(&rt, &t.id, "plan the launch").await.unwrap();
    let r = replies(&mut rx, &t.id, 1).await;
    assert_eq!(r[0].author, a.id, "a plain message goes to the lead");

    teams::send(&rt, &t.id, "@Bob what do you think?").await.unwrap();
    let r = replies(&mut rx, &t.id, 1).await;
    assert_eq!(r[0].author, b.id, "a mention goes to that member");

    let thread = rt.store.messages(&t.id, 50).unwrap();
    assert_eq!(thread.iter().filter(|m| m.role == "user").count(), 2);
    assert!(rt.store.messages(&b.id, 10).unwrap().iter().any(|m| m.text.starts_with("[Group Crew]")), "the member's own chat shows the task");

    kochukunj_core::teams::forget_agent(&rt, &b.id);
    assert_eq!(rt.store.team(&t.id).unwrap().members, vec![a.id.clone()]);
}

#[tokio::test]
async fn pages_are_saved_updated_and_private_to_their_agent() {
    let dir = std::env::temp_dir().join(format!("kochukunj-pages-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("Ada", "", "default", "", dir.join("a").to_str().unwrap()).unwrap();
    let b = rt.store.create_agent("Bob", "", "default", "", dir.join("b").to_str().unwrap()).unwrap();
    let text = |v: serde_json::Value| v["content"][0]["text"].as_str().unwrap().to_string();
    let r = text(kochukunj_core::pages::call(&rt, &a.id, "save_page", &serde_json::json!({"title": "Sales", "content": "# Sales\n\n```chart\n{}\n```"})));
    let id = r.split("/pages/").nth(1).unwrap().split(|c: char| !c.is_ascii_alphanumeric() && c != '-').next().unwrap().to_string();
    assert!(kochukunj_core::pages::valid_id(&id));
    let again = kochukunj_core::pages::call(&rt, &a.id, "save_page", &serde_json::json!({"id": id, "title": "Sales v2", "content": "updated"}));
    assert!(again.get("isError").is_none());
    assert_eq!(rt.store.page(&id).unwrap().title, "Sales v2");
    let theirs = kochukunj_core::pages::call(&rt, &b.id, "save_page", &serde_json::json!({"id": id, "title": "x", "content": "y"}));
    assert_eq!(theirs["isError"], true, "another agent cannot overwrite it");
    assert_eq!(rt.store.pages(Some(&a.id)).len(), 1);
    assert!(rt.store.pages(None)[0].content.is_empty(), "the list leaves content out");
}
