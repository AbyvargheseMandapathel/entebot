//! Connectors end to end: a fake MCP server over HTTP, reached through an agent's KochuKunj MCP endpoint.
use axum::{http::header, response::IntoResponse, routing::post, Json, Router};
use kochukunj_core::{browser::handle_mcp, mcp::Connector, provider::Provider, runtime::Runtime, store::Store};
use serde_json::{json, Value};
use std::sync::Arc;

/// Answers `initialize` and `tools/list` as JSON and `tools/call` as server-sent events, like real servers do.
async fn fake_mcp(Json(req): Json<Value>) -> axum::response::Response {
    let id = req["id"].clone();
    let result = match req["method"].as_str().unwrap_or("") {
        "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake"}}),
        "tools/list" => json!({"tools": [
            {"name": "echo", "description": "Say it back", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": true}},
            {"name": "wipe", "description": "Delete everything", "inputSchema": {"type": "object"}, "annotations": {"destructiveHint": true}},
        ]}),
        "tools/call" => {
            let body = json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": format!("echo: {}", req["params"]["arguments"]["text"].as_str().unwrap_or(""))}]}});
            let sse = format!("event: message\ndata: {body}\n\n");
            return ([(header::CONTENT_TYPE, "text/event-stream"), (header::HeaderName::from_static("mcp-session-id"), "s1")], sse).into_response();
        }
        _ => return axum::http::StatusCode::ACCEPTED.into_response(), // notifications
    };
    Json(json!({"jsonrpc": "2.0", "id": id, "result": result})).into_response()
}

async fn setup() -> (Arc<Runtime>, String) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, Router::new().route("/mcp", post(fake_mcp))).await.unwrap() });
    let dir = std::env::temp_dir().join(format!("kochukunj-conn-test-{}", kochukunj_core::store::new_id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::from_env(), dir.join("workspaces"));
    rt.store.save_connector(&Connector { id: "k1".into(), name: "Fake Tools".into(), kind: "http".into(), url, command: String::new(), secrets: vec![], enabled: true, oauth: false }).unwrap();
    (rt, "k1".into())
}

fn names(v: &Value) -> Vec<String> {
    v["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}
fn call(name: &str, args: Value) -> Value { json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}) }

#[tokio::test]
async fn an_agent_gets_only_its_connectors_and_no_browser() {
    let (rt, k) = setup().await;
    let mut with = rt.store.create_agent("with", "", "anthropic", "", "ws").unwrap();
    with.connectors = vec![k];
    rt.store.update_agent(&with).unwrap();
    let without = rt.store.create_agent("without", "", "anthropic", "", "ws").unwrap();

    let list = handle_mcp(&rt, &with.id, json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).await.unwrap();
    let n = names(&list);
    assert!(n.contains(&"fake_tools__echo".to_string()) && n.contains(&"fake_tools__wipe".to_string()), "{n:?}");
    assert!(!n.iter().any(|x| x.starts_with("browser_")), "browser is off for this agent: {n:?}");

    let other = handle_mcp(&rt, &without.id, json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).await.unwrap();
    assert!(!names(&other).iter().any(|x| x.starts_with("fake_tools__")));
    let refused = handle_mcp(&rt, &without.id, call("fake_tools__echo", json!({"text": "hi"}))).await.unwrap();
    assert_eq!(refused["result"]["isError"], true);

    rt.set_mcp_base("http://127.0.0.1:1".into());
    assert!(rt.mcp_url_for(&with).is_some(), "a connector alone gives the agent an endpoint");
    assert!(rt.mcp_url_for(&without).is_none());
}

#[tokio::test]
async fn calls_run_after_policy_and_are_audited() {
    let (rt, k) = setup().await;
    let mut a = rt.store.create_agent("a", "", "anthropic", "", "ws").unwrap();
    a.connectors = vec![k];
    rt.store.update_agent(&a).unwrap();

    // Read-only at full access: runs straight away (the answer comes back as server-sent events).
    let r = handle_mcp(&rt, &a.id, call("fake_tools__echo", json!({"text": "hi"}))).await.unwrap();
    assert_eq!(r["result"]["content"][0]["text"], "echo: hi");

    // Destructive: even at full access it waits for the user. Decline it.
    let rt2 = rt.clone();
    let id = a.id.clone();
    let pending = tokio::spawn(async move { handle_mcp(&rt2, &id, call("fake_tools__wipe", json!({}))).await.unwrap() });
    let mut req = None;
    for _ in 0..100 {
        if let Some(p) = rt.broker.pending(&a.id).into_iter().next() { req = Some(p); break; }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let p = req.expect("a permission card for the destructive tool");
    assert!(p.title.contains("Fake Tools") && p.title.contains("wipe"), "{}", p.title);
    rt.broker.resolve(&p.request_id, Some("reject".into()));
    let r = pending.await.unwrap();
    assert_eq!(r["result"]["isError"], true);

    let (log, intact) = rt.broker.audit_log();
    assert!(intact && log.iter().any(|e| e.data.to_string().contains("mcp.fake_tools")), "connector calls are in the audit log");
}
