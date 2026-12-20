//! Scheduled tasks: secrets come from the vault at run time and are never saved in the chat or the task.
use ente_core::{provider::Provider, runtime::Runtime, store::{Store, Task}, Event};

fn task(agent: &str, prompt: &str) -> Task {
    Task { id: "t1".into(), agent_id: agent.into(), name: "morning".into(), prompt: prompt.into(), schedule: "every:60".into(), tz: 0, enabled: true, next_run: 0, last_run: 0, last_status: String::new() }
}

#[tokio::test]
async fn a_task_fills_in_vault_secrets_without_saving_them() {
    let dir = std::env::temp_dir().join(format!("ente-task-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("t", "", "default", "", dir.to_str().unwrap()).unwrap();
    rt.store.put_vault("site-pw", "hunter2-SECRET").unwrap();
    assert_eq!(rt.store.vault_names(), vec!["site-pw"]);
    rt.store.add_task(&task(&a.id, "log in with {{secret:site-pw}}")).unwrap();
    let mut rx = rt.events.subscribe();
    rt.run_due_tasks().await;
    let reply = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop { if let Event::Message(m) = rx.recv().await.unwrap() { if m.role == "assistant" { return m.text; } } }
    }).await.expect("a reply");
    assert!(reply.contains("hunter2-SECRET"), "the agent receives the real value: {reply}");
    let saved = rt.store.messages(&a.id, 10).unwrap();
    assert!(saved.iter().any(|m| m.text.contains("{{secret:site-pw}}")), "the chat keeps the placeholder");
    assert!(!rt.store.tasks()[0].prompt.contains("hunter2"));
    let (log, ok) = rt.broker.audit_log();
    assert!(ok && log.iter().any(|e| e.kind == "task_run"));
    assert!(!serde_json::to_string(&log).unwrap().contains("hunter2"), "the audit log holds names only");
    assert!(rt.store.tasks()[0].next_run > 0 && rt.store.tasks()[0].last_status == "ok");
}

#[tokio::test]
async fn a_missing_secret_stops_the_task_and_says_which() {
    let dir = std::env::temp_dir().join(format!("ente-task2-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("t", "", "default", "", dir.to_str().unwrap()).unwrap();
    rt.store.add_task(&task(&a.id, "use {{secret:nope}}")).unwrap();
    assert!(rt.run_task("t1").await.is_err());
    assert!(rt.store.tasks()[0].last_status.contains("nope"));
    assert!(rt.store.messages(&a.id, 10).unwrap().is_empty(), "nothing is sent");
}

#[tokio::test]
async fn an_agent_can_schedule_a_one_time_reminder_but_not_read_secrets() {
    let dir = std::env::temp_dir().join(format!("ente-task3-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("t", "", "default", "", dir.to_str().unwrap()).unwrap();
    let call = |args: serde_json::Value| ente_core::tasks::call(&rt, &a.id, "schedule_task", &args);
    let r = call(serde_json::json!({"name":"hi","prompt":"Reminder: say HI","in_seconds":1}));
    assert!(r["isError"].is_null(), "{r}");
    assert!(call(serde_json::json!({"name":"x","prompt":"{{secret:k}}","in_seconds":1}))["isError"] == true);
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let mut rx = rt.events.subscribe();
    rt.run_due_tasks().await;
    loop { if let Event::Message(m) = rx.recv().await.unwrap() { if m.role == "assistant" { assert!(m.text.contains("say HI")); break; } } }
    let t = &rt.store.tasks()[0];
    assert!(!t.enabled, "a one-time task is finished after it runs");
    rt.run_due_tasks().await;
    assert_eq!(rt.store.messages(&a.id, 10).unwrap().len(), 2, "and it does not run again");
}
