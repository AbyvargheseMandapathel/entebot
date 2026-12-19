use async_trait::async_trait;
use ente_core::{browser::{handle_mcp, Browser}, provider::Provider, runtime::Runtime, store::Store};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake { log: Mutex<Vec<String>> }
#[async_trait]
impl Browser for Fake {
    async fn navigate(&self, url: &str) -> anyhow::Result<()> { self.log.lock().unwrap().push(format!("nav {url}")); Ok(()) }
    async fn eval(&self, js: &str) -> anyhow::Result<Value> {
        self.log.lock().unwrap().push("eval".into());
        Ok(if js == "document.readyState" { json!("complete") } else if js.contains("data-ente-ref") && js.contains("click()") { json!("Clicked [3].") } else { json!("https://example.com/ | Example") })
    }
    async fn screenshot(&self) -> anyhow::Result<Vec<u8>> { Ok(vec![0x89, b'P', b'N', b'G']) }
    async fn show(&self) -> anyhow::Result<()> { self.log.lock().unwrap().push("show".into()); Ok(()) }
}

fn rt() -> Arc<Runtime> {
    let dir = std::env::temp_dir().join(format!("ente-browser-test-{}", uuid::Uuid::new_v4()));
    Runtime::new(Store::open(":memory:").unwrap(), Provider::from_env(), dir.join("workspaces"))
}
fn call(name: &str, args: Value) -> Value { json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}) }

#[tokio::test]
async fn tools_listed_and_calls_reach_the_browser() {
    let rt = rt();
    let fake = Arc::new(Fake::default());
    rt.set_browser(fake.clone());
    let init = handle_mcp(&rt, "a", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})).await.unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "ente-browser");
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
    rt.set_browser(fake.clone());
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
    let mut a = rt.store.create_agent("t", "", "default", "", "ws").unwrap();
    rt.set_mcp_base("http://127.0.0.1:1".into());
    a.browser = true;
    assert!(rt.mcp_url_for(&a).is_none(), "no browser attached yet");
    rt.set_browser(Arc::new(Fake::default()));
    let url = rt.mcp_url_for(&a).expect("enabled agent gets an endpoint");
    assert_eq!(rt.agent_for_token(url.rsplit('/').next().unwrap()), Some(a.id.clone()));
    a.browser = false;
    assert!(rt.mcp_url_for(&a).is_none(), "browser stays opt-in");
}
