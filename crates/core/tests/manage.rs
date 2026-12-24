//! Agents that manage agents: every action waits for the user's approval, a rejection changes nothing, and a
//! manager can never hand out more than "Ask first" access.
use kochukunj_core::{manage, provider::Provider, runtime::Runtime, store::Store};
use serde_json::json;
use std::{sync::Arc, time::Duration};

/// Run a manage tool and answer the approval it asks for.
async fn run(rt: &Arc<Runtime>, from: &str, tool: &str, args: serde_json::Value, allow: bool) -> serde_json::Value {
    let (r2, from2, tool2) = (rt.clone(), from.to_string(), tool.to_string());
    let call = tokio::spawn(async move { manage::call(&r2, &from2, &tool2, &args).await });
    let req = tokio::time::timeout(Duration::from_secs(5), async {
        loop { if let Some(p) = rt.broker.pending(from).pop() { return p; } tokio::time::sleep(Duration::from_millis(20)).await; }
    }).await.expect("an approval request");
    rt.broker.resolve(&req.request_id, Some(if allow { "allow" } else { "reject" }.into()));
    call.await.unwrap()
}

#[tokio::test]
async fn a_manager_creates_and_configures_agents_with_approval() {
    let dir = std::env::temp_dir().join(format!("kochukunj-manage-{}", kochukunj_core::store::new_id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let boss = rt.store.create_agent("Boss", "", "default", "", dir.join("b").to_str().unwrap()).unwrap();
    assert_eq!(boss.access, "full", "even a full-access manager has to ask");

    let no = run(&rt, &boss.id, "create_agent", json!({"name": "Scout", "instructions": "Research"}), false).await;
    assert_eq!(no["isError"], true);
    assert_eq!(rt.store.agents().unwrap().len(), 1, "rejected: nothing created");

    let yes = run(&rt, &boss.id, "create_agent", json!({"name": "Scout", "instructions": "Research things"}), true).await;
    assert!(yes.get("isError").is_none(), "{yes}");
    let scout = rt.store.agents().unwrap().into_iter().find(|a| a.name == "Scout").unwrap();
    assert_eq!(scout.access, "ask", "never more than Ask first");
    assert!(std::path::Path::new(&scout.workspace).is_dir());

    let dup = manage::call(&rt, &boss.id, "create_agent", &json!({"name": "scout", "instructions": "x"})).await;
    assert_eq!(dup["isError"], true, "names are unique");

    let r = run(&rt, &boss.id, "configure_agent", json!({"agent": "Scout", "instructions": "Research and cite sources", "name": "Scout 2"}), true).await;
    assert!(r.get("isError").is_none(), "{r}");
    let s = rt.store.agent(&scout.id).unwrap().unwrap();
    assert_eq!((s.name.as_str(), s.instructions.as_str(), s.access.as_str()), ("Scout 2", "Research and cite sources", "ask"));
    let me = manage::call(&rt, &boss.id, "configure_agent", &json!({"agent": "Boss", "name": "x"})).await;
    assert_eq!(me["isError"], true, "its own settings go through update_my_settings");

    let g = run(&rt, &boss.id, "create_group_chat", json!({"name": "Crew", "members": ["Boss", "Scout 2"]}), true).await;
    assert!(g.get("isError").is_none(), "{g}");
    assert_eq!(rt.store.teams()[0].lead, boss.id);
    let (log, ok) = rt.broker.audit_log();
    assert!(ok && ["agent_created", "agent_configured", "group_created"].iter().all(|k| log.iter().any(|e| e.kind == *k)));
}
