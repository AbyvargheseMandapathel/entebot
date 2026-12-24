use async_trait::async_trait;
use kochukunj_core::{browser::{handle_mcp, Browser, SingleBrowser}, provider::Provider, runtime::Runtime, store::Store};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake { log: Mutex<Vec<String>> }
#[async_trait]
impl Browser for Fake {
    async fn navigate(&self, url: &str) -> anyhow::Result<()> { self.log.lock().unwrap().push(format!("nav {url}")); Ok(()) }
    async fn eval(&self, js: &str) -> anyhow::Result<Value> {
        self.log.lock().unwrap().push("eval".into());
        Ok(if js == "document.readyState" { json!("complete") } else if js.contains("data-kochukunj-ref") && js.contains("click()") { json!("Clicked [3].") } else { json!("https://example.com/ | Example") })
    }
    async fn screenshot(&self) -> anyhow::Result<Vec<u8>> { Ok(vec![0x89, b'P', b'N', b'G']) }
    async fn show(&self) -> anyhow::Result<()> { self.log.lock().unwrap().push("show".into()); Ok(()) }
}

fn rt() -> Arc<Runtime> {
    let dir = std::env::temp_dir().join(format!("kochukunj-browser-test-{}", uuid::Uuid::new_v4()));
    Runtime::new(Store::open(":memory:").unwrap(), Provider::from_env(), dir.join("workspaces"))
}
/// An agent with the browser switched on, as every agent that reaches the browser tools has.
fn browser_agent(rt: &Runtime, name: &str, instructions: &str, backend: &str, command: &str, ws: &str) -> kochukunj_core::Agent {
    let mut a = rt.store.create_agent(name, instructions, backend, command, ws).unwrap();
    a.browser = true;
    rt.store.update_agent(&a).unwrap();
    a
}
fn call(name: &str, args: Value) -> Value { json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}) }

#[tokio::test]
async fn tools_listed_and_calls_reach_the_browser() {
    let rt = rt();
    let fake = Arc::new(Fake::default());
    rt.set_browser(Arc::new(SingleBrowser(fake.clone())));
    let init = handle_mcp(&rt, "a", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})).await.unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "kochukunj-browser");
    let list = handle_mcp(&rt, "a", json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).await.unwrap();
    assert!(list["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "browser_click"));
    assert!(handle_mcp(&rt, "a", json!({"jsonrpc":"2.0","method":"notifications/initialized"})).await.is_none());

    let r = handle_mcp(&rt, "a", call("browser_navigate", json!({"url": "example.com"}))).await.unwrap();
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().starts_with("Opened"));
    assert!(fake.log.lock().unwrap().contains(&"nav https://example.com".to_string()), "bare host gets https://");

    let r = handle_mcp(&rt, "a", call("browser_click", json!({"ref": 3}))).await.unwrap();
    assert_eq!(r["result"]["content"][0]["text"], "Clicked [3].");
    let r = handle_mcp(&rt, "a", call("browser_snapshot", json!({}))).await.unwrap();
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("untrusted"));
    let r = handle_mcp(&rt, "a", call("browser_screenshot", json!({}))).await.unwrap();
    assert_eq!(r["result"]["content"][0]["type"], "image");
}

#[tokio::test]
async fn only_web_addresses_are_allowed() {
    let rt = rt();
    let fake = Arc::new(Fake::default());
    rt.set_browser(Arc::new(SingleBrowser(fake.clone())));
    for bad in ["file:///C:/Windows/win.ini", "javascript:alert(1)", "data:text/html,hi"] {
        let r = handle_mcp(&rt, "a", call("browser_navigate", json!({"url": bad}))).await.unwrap();
        assert_eq!(r["result"]["isError"], true, "{bad}");
    }
    assert!(!fake.log.lock().unwrap().iter().any(|l| l.starts_with("nav")));
}

#[tokio::test]
async fn without_a_browser_calls_fail_politely_and_agents_get_no_endpoint() {
    let rt = rt();
    let r = handle_mcp(&rt, "a", call("browser_snapshot", json!({}))).await.unwrap();
    assert_eq!(r["result"]["isError"], true);
    let mut a = browser_agent(&rt, "t", "", "default", "", "ws");
    rt.set_mcp_base("http://127.0.0.1:1".into());
    a.browser = true;
    assert!(rt.mcp_url_for(&a).is_none(), "no browser attached yet");
    rt.set_browser(Arc::new(SingleBrowser(Arc::new(Fake::default()))));
    let url = rt.mcp_url_for(&a).expect("enabled agent gets an endpoint");
    assert_eq!(rt.agent_for_token(url.rsplit('/').next().unwrap()), Some(a.id.clone()));
    a.browser = false;
    assert!(rt.mcp_url_for(&a).is_none(), "browser stays opt-in");
}

async fn pending_one(rt: &Arc<Runtime>, agent: &str) -> kochukunj_core::broker::PendingPermission {
    for _ in 0..100 {
        if let Some(p) = rt.broker.pending(agent).into_iter().next() { return p; }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("no permission request appeared");
}
fn text_of(r: &Value) -> String { r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string() }

#[tokio::test]
async fn private_destinations_are_blocked_and_audited() {
    let rt = rt();
    let fake = Arc::new(Fake::default());
    rt.set_browser(Arc::new(SingleBrowser(fake.clone())));
    let a = browser_agent(&rt, "t", "", "default", "", "ws");
    let r = handle_mcp(&rt, &a.id, call("browser_navigate", json!({"url": "http://127.0.0.1:8787/api/agents"}))).await.unwrap();
    assert_eq!(r["result"]["isError"], true);
    assert!(!fake.log.lock().unwrap().iter().any(|l| l.starts_with("nav")));
    let (log, intact) = rt.broker.audit_log();
    assert!(intact && log.iter().any(|e| e.kind == "tool_denied"));
}

#[tokio::test]
async fn full_access_navigates_freely_but_page_driven_navigation_needs_approval() {
    let rt = rt();
    rt.set_browser(Arc::new(SingleBrowser(Arc::new(Fake::default()))));
    let a = browser_agent(&rt, "t", "", "default", "", "ws");
    // Fresh from the user: allowed without asking.
    let r = handle_mcp(&rt, &a.id, call("browser_navigate", json!({"url": "example.com"}))).await.unwrap();
    assert!(text_of(&r).starts_with("Opened"));
    // After reading a page, the next navigation may be steered by that page: the user must approve.
    handle_mcp(&rt, &a.id, call("browser_snapshot", json!({}))).await.unwrap();
    let (rt2, id) = (rt.clone(), a.id.clone());
    let t = tokio::spawn(async move { handle_mcp(&rt2, &id, call("browser_navigate", json!({"url": "evil.example"}))).await.unwrap() });
    let p = pending_one(&rt, &a.id).await;
    assert!(rt.broker.resolve(&p.request_id, Some("reject".into())));
    assert_eq!(t.await.unwrap()["result"]["isError"], true);
    // A new user message resets the suspicion.
    rt.broker.clear_untrusted(&a.id);
    let r = handle_mcp(&rt, &a.id, call("browser_navigate", json!({"url": "example.org"}))).await.unwrap();
    assert!(text_of(&r).starts_with("Opened"));
}

#[tokio::test]
async fn submitting_a_form_needs_approval_even_with_full_access() {
    let rt = rt();
    rt.set_browser(Arc::new(SingleBrowser(Arc::new(Fake::default()))));
    let a = browser_agent(&rt, "t", "", "default", "", "ws");
    // Typing without submit is fine for a full-access agent.
    let r = handle_mcp(&rt, &a.id, call("browser_type", json!({"ref": 1, "text": "hi"}))).await.unwrap();
    assert_ne!(r["result"]["isError"], true);
    let (rt2, id) = (rt.clone(), a.id.clone());
    let t = tokio::spawn(async move { handle_mcp(&rt2, &id, call("browser_type", json!({"ref": 1, "text": "hi", "submit": true}))).await.unwrap() });
    let p = pending_one(&rt, &a.id).await;
    assert!(p.title.contains("submit"));
    assert!(rt.broker.resolve(&p.request_id, Some("allow".into())));
    assert_ne!(t.await.unwrap()["result"]["isError"], true);
}

#[tokio::test]
async fn emergency_stop_blocks_browser_calls() {
    let rt = rt();
    rt.set_browser(Arc::new(SingleBrowser(Arc::new(Fake::default()))));
    let a = browser_agent(&rt, "t", "", "default", "", "ws");
    rt.broker.stop_all();
    let r = handle_mcp(&rt, &a.id, call("browser_snapshot", json!({}))).await.unwrap();
    assert_eq!(r["result"]["isError"], true);
}

struct PerAgent(Mutex<std::collections::HashMap<String, Arc<Fake>>>);
impl kochukunj_core::browser::BrowserHost for PerAgent {
    fn for_agent(&self, agent_id: &str, name: &str) -> Arc<dyn Browser> {
        self.0.lock().unwrap().entry(format!("{agent_id}/{name}")).or_default().clone()
    }
}

#[tokio::test]
async fn each_agent_drives_its_own_browser() {
    let rt = rt();
    let host = Arc::new(PerAgent(Default::default()));
    rt.set_browser(host.clone());
    let a = browser_agent(&rt, "a", "", "default", "", "ws");
    let b = browser_agent(&rt, "b", "", "default", "", "ws");
    handle_mcp(&rt, &a.id, call("browser_navigate", json!({"url": "a.example"}))).await.unwrap();
    handle_mcp(&rt, &b.id, call("browser_navigate", json!({"url": "b.example"}))).await.unwrap();
    let logs = host.0.lock().unwrap();
    assert!(logs[&format!("{}/main", a.id)].log.lock().unwrap().contains(&"nav https://a.example".to_string()));
    assert!(!logs[&format!("{}/main", a.id)].log.lock().unwrap().iter().any(|l| l.contains("b.example")), "agent a never touches b's browser");
    assert!(logs[&format!("{}/main", b.id)].log.lock().unwrap().contains(&"nav https://b.example".to_string()));
}

#[tokio::test]
async fn a_screenshot_is_posted_to_the_chat_so_the_user_sees_it() {
    let rt = rt();
    rt.set_browser(Arc::new(SingleBrowser(Arc::new(Fake::default()))));
    let ws = std::env::temp_dir().join(format!("kochukunj-shot-{}", uuid::Uuid::new_v4()));
    let a = browser_agent(&rt, "shots", "", "opencode", "", ws.to_str().unwrap());
    let r = handle_mcp(&rt, &a.id, call("browser_screenshot", json!({}))).await.unwrap();
    assert_eq!(r["result"]["content"][0]["type"], "image");
    let msgs = rt.store.messages(&a.id, 10).unwrap();
    let m = msgs.iter().find(|m| m.role == "assistant").expect("a chat message with the screenshot");
    let path = m.text.split("(attachments/").nth(1).unwrap().trim_end_matches(')');
    assert!(m.text.starts_with("[attachment: screenshot]"));
    assert_eq!(std::fs::read(ws.join("attachments").join(path)).unwrap(), vec![0x89, b'P', b'N', b'G']);
    let _ = std::fs::remove_dir_all(ws);
}
