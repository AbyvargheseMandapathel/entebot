//! Browser take-over (the agent waits while the user drives its browser) and the allowlist that keeps local
//! (stdio) connectors from running a command the user did not allow.
use kochukunj_core::{mcp::Connector, provider::Provider, runtime::Runtime, store::Store};
use std::{sync::Arc, time::Duration};

fn rt() -> Arc<Runtime> {
    let dir = std::env::temp_dir().join(format!("kochukunj-ctl-{}", kochukunj_core::store::new_id()));
    Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir)
}

#[tokio::test]
async fn the_agent_waits_while_the_user_has_its_browser() {
    let rt = rt();
    assert!(rt.wait_browser_free("a", Duration::from_millis(10)).await, "free by default");
    rt.browser_control("a", "take").unwrap();
    assert!(!rt.wait_browser_free("a", Duration::from_millis(400)).await, "blocked while taken");
    let r2 = rt.clone();
    let waiter = tokio::spawn(async move { r2.wait_browser_free("a", Duration::from_secs(5)).await });
    tokio::time::sleep(Duration::from_millis(350)).await;
    rt.browser_control("a", "release").unwrap();
    assert!(waiter.await.unwrap(), "carries on once handed back");
    assert!(rt.browser_control("a", "nonsense").is_err());
}

#[tokio::test]
async fn asking_the_user_resolves_when_they_hand_back_or_decline() {
    let rt = rt();
    let r2 = rt.clone();
    let ask = tokio::spawn(async move { r2.ask_browser_takeover("a", "Sign in to GitHub", Duration::from_secs(5)).await });
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(rt.browser_request("a").as_deref(), Some("Sign in to GitHub"));
    rt.browser_control("a", "take").unwrap();
    rt.browser_control("a", "release").unwrap();
    assert!(ask.await.unwrap(), "handed back");
    assert!(rt.browser_request("a").is_none());

    let r3 = rt.clone();
    let ask = tokio::spawn(async move { r3.ask_browser_takeover("a", "Solve the captcha", Duration::from_secs(5)).await });
    tokio::time::sleep(Duration::from_millis(350)).await;
    rt.browser_control("a", "dismiss").unwrap();
    assert!(!ask.await.unwrap(), "declined");
    assert!(!rt.ask_browser_takeover("b", "x", Duration::from_millis(400)).await, "no answer in time");
}

#[tokio::test]
async fn local_connectors_need_their_command_allowed() {
    let rt = rt();
    let k = Connector { id: "k".into(), name: "Files".into(), kind: "stdio".into(), url: String::new(), command: "definitely-not-a-real-program --x".into(), secrets: vec![], enabled: true, oauth: false };
    let e = rt.connector_conn(&k).await.err().expect("refused").to_string();
    assert!(e.contains("not allowed"), "{e}");
    rt.set_stdio_allowed(&k.command, true).unwrap();
    assert!(rt.stdio_allowed("definitely-not-a-real-program --x") && !rt.stdio_allowed("definitely-not-a-real-program"), "exact command only");
    let e = rt.connector_conn(&k).await.err().expect("the program does not exist").to_string();
    assert!(!e.contains("not allowed"), "allowed now, so it tries to start it: {e}");
    rt.set_stdio_allowed(&k.command, false).unwrap();
    assert!(!rt.stdio_allowed(&k.command));
}
