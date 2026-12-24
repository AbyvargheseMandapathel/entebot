//! Memory: the agent remembers and forgets its own facts (each with a line in its chat), they reach its
//! instructions, secrets are refused, and one agent cannot forget another's.
use kochukunj_core::{memory, provider::Provider, runtime::Runtime, store::Store};
use serde_json::json;

#[tokio::test]
async fn remember_and_forget() {
    let dir = std::env::temp_dir().join(format!("kochukunj-mem-{}", kochukunj_core::store::new_id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("Ada", "", "default", "", dir.join("a").to_str().unwrap()).unwrap();
    let b = rt.store.create_agent("Bob", "", "default", "", dir.join("b").to_str().unwrap()).unwrap();
    let text = |v: serde_json::Value| v["content"][0]["text"].as_str().unwrap().to_string();

    let r = memory::call(&rt, &a.id, "remember", &json!({"fact": "Aby prefers pnpm over npm"}));
    assert!(r.get("isError").is_none(), "{r}");
    let id = rt.store.memories(&a.id)[0].id.clone();
    assert!(text(r).contains(&id));
    assert!(rt.instructions_for(&rt.store.agent(&a.id).unwrap().unwrap()).contains(&format!("[{id}] Aby prefers pnpm over npm")), "it rides with the instructions");
    let chat = rt.store.messages(&a.id, 10).unwrap();
    assert!(chat.iter().any(|m| m.role == "event" && m.text == "remembered: Aby prefers pnpm over npm"), "a marker in the chat");

    assert_eq!(memory::call(&rt, &a.id, "remember", &json!({"fact": "aby prefers PNPM over npm"}))["isError"], true, "no duplicates");
    assert_eq!(memory::call(&rt, &a.id, "remember", &json!({"fact": "the GitHub token is ghp_abcdefghijklmnop1234567890"}))["isError"], true, "no secrets");
    assert_eq!(memory::call(&rt, &b.id, "forget", &json!({"id": id}))["isError"], true, "only its own");

    assert!(memory::call(&rt, &a.id, "forget", &json!({"id": id})).get("isError").is_none());
    assert!(rt.store.memories(&a.id).is_empty());
    assert!(rt.store.messages(&a.id, 10).unwrap().iter().any(|m| m.text == "forgot: Aby prefers pnpm over npm"));

    rt.store.add_message(&a.id, "assistant", "a real reply").unwrap();
    memory::call(&rt, &a.id, "remember", &json!({"fact": "Ships on Fridays"}));
    assert_eq!(rt.store.last_preview(&a.id).unwrap().text, "a real reply", "previews skip the marker lines");

    memory::add(&rt, &a.id, "Written by the user", false).unwrap();
    assert!(!rt.store.memories(&a.id).iter().find(|m| m.text == "Written by the user").unwrap().by_agent);
    rt.store.delete_agent(&a.id).unwrap();
    assert!(rt.store.memories(&a.id).is_empty(), "deleted with the agent");
}
