//! Scheduled tasks: secrets come from the vault at run time and are never saved in the chat or the task.
use kochukunj_core::{provider::Provider, runtime::Runtime, store::{Store, Task}, Event};

fn task(agent: &str, prompt: &str) -> Task {
    Task { id: "t1".into(), agent_id: agent.into(), name: "morning".into(), prompt: prompt.into(), schedule: "every:60".into(), tz: 0, enabled: true, next_run: 0, last_run: 0, last_status: String::new() }
}

#[tokio::test]
async fn a_task_fills_in_vault_secrets_without_saving_them() {
    let dir = std::env::temp_dir().join(format!("kochukunj-task-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("kochukunj-task2-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("t", "", "default", "", dir.to_str().unwrap()).unwrap();
    rt.store.add_task(&task(&a.id, "use {{secret:nope}}")).unwrap();
    assert!(rt.run_task("t1").await.is_err());
    assert!(rt.store.tasks()[0].last_status.contains("nope"));
    assert!(rt.store.messages(&a.id, 10).unwrap().is_empty(), "nothing is sent");
}

#[tokio::test]
async fn an_agent_can_schedule_a_one_time_reminder_but_not_read_secrets() {
    let dir = std::env::temp_dir().join(format!("kochukunj-task3-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("t", "", "default", "", dir.to_str().unwrap()).unwrap();
    let call = |args: serde_json::Value| kochukunj_core::tasks::call(&rt, &a.id, "schedule_task", &args);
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

#[tokio::test]
async fn an_agent_hands_a_task_over_and_gets_the_answer_back() {
    let dir = std::env::temp_dir().join(format!("kochukunj-handoff-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let boss = rt.store.create_agent("boss", "", "default", "", dir.to_str().unwrap()).unwrap();
    let worker = rt.store.create_agent("worker", "", "default", "", dir.to_str().unwrap()).unwrap();
    let go = |from: &str, to: &str| { let (rt, from, to) = (rt.clone(), from.to_string(), to.to_string()); async move { kochukunj_core::handoff::call(&rt, &from, "delegate_to_agent", &serde_json::json!({"agent": to, "task": "count the files"})).await } };
    assert!(go(&boss.id, "nobody").await["isError"] == true);
    assert!(go(&boss.id, &boss.id).await["isError"] == true, "no handing a task to yourself");
    let r = go(&boss.id, "WORKER").await;
    assert!(r["isError"].is_null(), "{r}");
    let back = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop { if rt.store.messages(&boss.id, 10).unwrap().iter().any(|m| m.text.starts_with("[Reply from worker]")) { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
    }).await;
    assert!(back.is_ok(), "the worker's answer reaches the boss");
    let w = rt.store.messages(&worker.id, 10).unwrap();
    assert!(w[0].text.starts_with("[Task from boss]") && w[0].text.contains("count the files"));
    assert!(go(&worker.id, &boss.id).await["isError"].is_null(), "once it is idle again, the worker may hand a task to the boss");
}

#[tokio::test]
async fn an_at_mention_pings_that_agent_and_shows_its_answer_here() {
    let dir = std::env::temp_dir().join(format!("kochukunj-ping-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let me = rt.store.create_agent("me", "", "default", "", dir.to_str().unwrap()).unwrap();
    let other = rt.store.create_agent("helper", "", "default", "", dir.to_str().unwrap()).unwrap();
    assert!(!kochukunj_core::handoff::ping(&rt, &me.id, "no mention here").await.unwrap());
    assert!(kochukunj_core::handoff::ping(&rt, &me.id, "@helper what time is it").await.unwrap());
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop { if rt.store.messages(&me.id, 10).unwrap().iter().any(|m| m.role == "assistant" && m.text.starts_with("**@helper:**")) { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
    }).await.expect("the answer shows in my chat");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(rt.store.messages(&me.id, 10).unwrap().len(), 2, "my own agent did not answer; only the user message and the pinged answer");
    assert!(rt.store.messages(&other.id, 10).unwrap()[0].text.starts_with("[Task from me]"));
}

#[tokio::test]
async fn each_run_is_kept_in_run_history() {
    let dir = std::env::temp_dir().join(format!("kochukunj-task-runs-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("t", "", "default", "", dir.to_str().unwrap()).unwrap();
    rt.store.add_task(&task(&a.id, "hello")).unwrap();
    let mut rx = rt.events.subscribe();
    rt.run_task("t1").await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop { if let Event::Thinking { on: false, .. } = rx.recv().await.unwrap() { return; } }
    }).await.expect("the turn ends");
    let runs = rt.store.runs(10);
    assert_eq!(runs.len(), 1);
    assert_eq!((runs[0].task_name.as_str(), runs[0].status.as_str()), ("morning", "ok"));
    assert!(runs[0].finished >= runs[0].started && runs[0].finished > 0);
    // A missing secret is a failed run too.
    rt.store.add_task(&Task { id: "t2".into(), ..task(&a.id, "use {{secret:nope}}") }).unwrap();
    assert!(rt.run_task("t2").await.is_err());
    assert!(rt.store.runs(10).iter().any(|r| r.task_id == "t2" && r.status.contains("nope") && r.finished > 0));
}

#[tokio::test]
async fn a_budget_that_stops_refuses_the_turn() {
    let dir = std::env::temp_dir().join(format!("kochukunj-budget-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    let a = rt.store.create_agent("t", "", "default", "", dir.to_str().unwrap()).unwrap();
    rt.store.add_usage(&kochukunj_core::store::UsageRow { ts: kochukunj_core::store::now_ms(), agent_id: a.id.clone(), backend: "b".into(), model: "m".into(),
        input: 1, cached: 0, cache_write: 0, output: 1, cost: Some(2.0), priced: true, reported: true, ms: 1, ok: true, skills: vec![] }).unwrap();
    kochukunj_core::budget::save(&rt.store, &kochukunj_core::budget::Settings { budgets: vec![kochukunj_core::budget::Budget { agent: Some(a.id.clone()), daily: 1.0, action: "stop".into() }], tz: 0 }).unwrap();
    let mut rx = rt.events.subscribe();
    rt.send(&a.id, "hi").await.unwrap();
    let err = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop { if let Event::Error { error, .. } = rx.recv().await.unwrap() { return error; } }
    }).await.expect("an error");
    assert!(err.starts_with("Budget reached: $2.00"), "{err}");
    assert!(!rt.store.messages(&a.id, 10).unwrap().iter().any(|m| m.role == "assistant"), "no reply");
}
