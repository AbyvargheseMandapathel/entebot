//! ACP client tests against a fake agent. Needs `node` on PATH; skipped otherwise.
use kochukunj_core::{acp::AcpClient, broker::Broker, driver::{TurnCtx, TurnEvent}, Event};
use std::{path::PathBuf, sync::Arc, time::Duration};

fn node_available() -> bool { kochukunj_core::backends::on_path("node") }
fn fake_cmd() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-acp.mjs");
    format!("node \"{}\"", p.display())
}
fn ctx() -> TurnCtx { TurnCtx::auto() }
fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("kochukunj-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn keeps_one_session_and_answers_permission() {
    if !node_available() { return; }
    let ws = tmp("session");
    let c = AcpClient::start(&fake_cmd(), &ws, None).await.unwrap();
    let a = c.prompt("hello", &ctx(), &mut |_| {}).await.unwrap();
    let b = c.prompt("again", &ctx(), &mut |_| {}).await.unwrap();
    assert!(a.contains("mode=auto"), "full access keeps the provider mode: {a}");
    assert!(a.contains("turn=1") && a.contains("perm=yes") && a.contains("said=hello"), "{a}");
    assert!(b.contains("turn=2"), "same process, second turn: {b}");
    assert!(a.contains(ws.file_name().unwrap().to_str().unwrap()), "runs in workspace: {a}");
}

#[tokio::test]
async fn reports_tool_activity() {
    if !node_available() { return; }
    let c = AcpClient::start(&fake_cmd(), &tmp("act"), None).await.unwrap();
    let mut seen = vec![];
    c.prompt("x", &ctx(), &mut |e| if let TurnEvent::Tool { title } = e { seen.push(title) }).await.unwrap();
    assert_eq!(seen, vec!["Working".to_string()]);
}

#[tokio::test]
async fn cancel_stops_a_running_turn() {
    if !node_available() { return; }
    let c = Arc::new(AcpClient::start(&fake_cmd(), &tmp("cancel"), None).await.unwrap());
    let c2 = c.clone();
    let turn = tokio::spawn(async move { c2.prompt("slow", &ctx(), &mut |_| {}).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    c.cancel();
    let r = tokio::time::timeout(Duration::from_secs(10), turn).await.expect("cancel must end the turn").unwrap().unwrap();
    assert_eq!(r, "(cancelled)");
}

#[tokio::test]
async fn set_model_reaches_the_agent() {
    if !node_available() { return; }
    let c = AcpClient::start(&fake_cmd(), &tmp("model"), None).await.unwrap();
    c.set_model("m-1").await.unwrap();
    assert!(c.prompt("x", &ctx(), &mut |_| {}).await.unwrap().contains("model=m-1"));
}

#[tokio::test]
async fn failing_launcher_gives_an_error_not_a_hang() {
    let r = tokio::time::timeout(Duration::from_secs(30), AcpClient::start("definitely-not-a-real-program-xyz", &tmp("bad"), None)).await;
    assert!(r.expect("must not hang").is_err());
}

fn ask_ctx() -> TurnCtx {
    let mut c = TurnCtx::auto();
    c.access = "ask".into();
    c
}

/// Ask first: the request is parked, announced to clients, and answered by `resolve`.
#[tokio::test]
async fn ask_first_waits_for_the_user_and_honours_the_choice() {
    if !node_available() { return; }
    for (choice, expect) in [("yes", "perm=yes"), ("no", "perm=no")] {
        let ctx = ask_ctx();
        let mut rx = ctx.broker.subscribe();
        let c = Arc::new(AcpClient::start(&fake_cmd(), &tmp("ask"), None).await.unwrap());
        let (c2, ctx2) = (c.clone(), ctx.clone());
        let turn = tokio::spawn(async move { c2.prompt("go", &ctx2, &mut |_| {}).await });
        let req = loop {
            match tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.expect("permission event").unwrap() {
                Event::Permission(p) => break p,
                _ => continue,
            }
        };
        assert_eq!(req.title, "Run a command");
        assert!(ctx.broker.pending("probe").len() == 1, "parked while waiting");
        assert!(!turn.is_finished(), "turn must wait for the user");
        assert!(!ctx.broker.resolve(&req.request_id, Some("not-an-option".into())), "unknown option refused");
        assert!(ctx.broker.resolve(&req.request_id, Some(choice.into())));
        let reply = tokio::time::timeout(Duration::from_secs(10), turn).await.unwrap().unwrap().unwrap();
        assert!(reply.contains(expect), "{reply}");
        assert!(reply.contains("mode=default"), "ask first uses the provider manual mode: {reply}");
        assert!(ctx.broker.pending("probe").is_empty());
    }
}

#[tokio::test]
async fn stopping_a_turn_cancels_its_pending_permission() {
    let ctx = ask_ctx();
    let b: Arc<Broker> = ctx.broker.clone();
    let b2 = b.clone();
    let waiter = tokio::spawn(async move {
        b2.request("probe", "ask", "x", vec![kochukunj_core::broker::PermissionOption { id: "a".into(), name: "A".into(), kind: "allow_once".into() }]).await
    });
    while b.pending("probe").is_empty() { tokio::time::sleep(Duration::from_millis(20)).await; }
    b.cancel_agent("probe");
    assert_eq!(waiter.await.unwrap(), None);
}

/// Switching an agent back to Full access restores the provider's own starting mode.
#[tokio::test]
async fn full_access_restores_the_start_mode() {
    if !node_available() { return; }
    let ask = ask_ctx();
    let c = Arc::new(AcpClient::start(&fake_cmd(), &tmp("mode"), None).await.unwrap());
    let mut rx = ask.broker.subscribe();
    let (c2, a2) = (c.clone(), ask.clone());
    let t = tokio::spawn(async move { c2.prompt("1", &a2, &mut |_| {}).await });
    let req = loop { if let Event::Permission(p) = rx.recv().await.unwrap() { break p; } };
    ask.broker.resolve(&req.request_id, Some("yes".into()));
    assert!(t.await.unwrap().unwrap().contains("mode=default"));
    let back = c.prompt("2", &ctx(), &mut |_| {}).await.unwrap();
    assert!(back.contains("mode=auto"), "{back}");
}

/// Regression: a resumed session (`session/load`) must still learn that the model is a config option,
/// or `set_model` falls back to `session/set_model`, which such agents do not have.
#[tokio::test]
async fn set_model_works_after_resuming_a_session() {
    if !node_available() { return; }
    let cmd = format!("{} --config-model", fake_cmd());
    let c = AcpClient::start(&cmd, &tmp("resume-model"), Some("s1")).await.unwrap();
    c.set_model("m-2").await.unwrap();
    assert!(c.prompt("x", &ctx(), &mut |_| {}).await.unwrap().contains("model=m-2"));
    assert!(c.models.iter().any(|m| m.id == "m-2"), "model list is learned on resume too");
}
