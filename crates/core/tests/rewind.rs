//! Editing a message, and searching every chat.
use kochukunj_core::{provider::Provider, runtime::Runtime, store::Store, Event};

async fn reply(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> String {
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop { if let Event::Message(m) = rx.recv().await.unwrap() { if m.role == "assistant" { return m.text; } } }
    }).await.expect("a reply")
}

#[tokio::test]
async fn editing_a_message_replaces_it_and_everything_after() {
    let dir = std::env::temp_dir().join(format!("kochukunj-rw-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("rw", "", "default", "", dir.to_str().unwrap()).unwrap();
    let mut rx = rt.events.subscribe();
    rt.send(&a.id, "first").await.unwrap(); reply(&mut rx).await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    rt.send(&a.id, "second").await.unwrap(); reply(&mut rx).await;
    let msgs = rt.store.messages(&a.id, 10).unwrap();
    assert_eq!(msgs.len(), 4);

    let old = rt.rewind(&a.id, &msgs[2].id).await.unwrap(); // the second question
    assert_eq!(old.text, "second");
    let left = rt.store.messages(&a.id, 10).unwrap();
    assert_eq!(left.len(), 2, "the edited question and its answer are gone");
    rt.send(&a.id, "second, reworded").await.unwrap();
    assert!(reply(&mut rx).await.contains("reworded"));
    assert!(rt.rewind(&a.id, &left[1].id).await.is_err(), "only your own messages can be edited");
}

#[test]
fn search_finds_messages_across_chats_and_escapes_wildcards() {
    let s = Store::open(":memory:").unwrap();
    let a = s.create_agent("alpha", "", "default", "", "").unwrap();
    let b = s.create_agent("beta", "", "default", "", "").unwrap();
    s.add_message(&a.id, "user", "the invoice is ready").unwrap();
    s.add_message(&b.id, "assistant", "100% done, see the Invoice").unwrap();
    s.add_message(&b.id, "system", "invoice error").unwrap();
    let hits = s.search("invoice", 10).unwrap();
    assert_eq!(hits.len(), 2, "system messages are skipped, case is ignored");
    assert_eq!(s.search("100%", 10).unwrap().len(), 1);
    assert_eq!(s.search("%", 10).unwrap().len(), 1, "% is not a wildcard");
}
