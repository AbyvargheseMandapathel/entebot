//! The API-provider driver against a tiny local OpenAI-compatible server.
use kochukunj_core::{chat::{provider, ChatDriver, Endpoint}, driver::{Driver, TurnCtx}, Message};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};

/// Answers every request with one reply and records what it received.
async fn mock(reply: &'static str) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", l.local_addr().unwrap());
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { break };
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let mut n = s.read(&mut buf).await.unwrap_or(0);
                // Read until the whole body has arrived.
                loop {
                    let t = String::from_utf8_lossy(&buf[..n]).to_string();
                    if let Some((h, b)) = t.split_once("\r\n\r\n") {
                        let len = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                        if b.len() >= len { let _ = tx.send(t); break; }
                    }
                    let m = s.read(&mut buf[n..]).await.unwrap_or(0);
                    if m == 0 { break; }
                    n += m;
                }
                let (a, b) = reply.split_at(reply.len() / 2);
                let body = format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{a}\"}}}}]}}\n\ndata: {{\"choices\":[{{\"delta\":{{\"content\":\"{b}\"}}}}]}}\n\ndata: [DONE]\n\n");
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            });
        }
    });
    (base, rx)
}

fn msg(role: &str, text: &str) -> Message { Message { id: "x".into(), agent_id: "a".into(), role: role.into(), text: text.into(), ts: 0, author: String::new() } }

#[tokio::test]
async fn replies_and_remembers_the_conversation() {
    let (base, mut rx) = mock("pong").await;
    let ep = Endpoint { def: provider("custom").unwrap(), key: "sk-test".into(), base };
    let d = ChatDriver::new(ep, "Be brief.".into(), "m1".into(), &[msg("user", "earlier"), msg("assistant", "before")]);
    let ctx = TurnCtx::auto();
    let r = d.prompt("ping", &ctx, &mut |_| {}).await.unwrap();
    assert_eq!(r, "pong");
    let req = rx.recv().await.unwrap();
    assert!(req.to_lowercase().contains("authorization: bearer sk-test"));
    assert!(req.contains("Be brief.") && req.contains("earlier") && req.contains("ping"));
    // The next turn carries the previous exchange.
    d.prompt("again", &ctx, &mut |_| {}).await.unwrap();
    let req2 = rx.recv().await.unwrap();
    assert!(req2.contains("ping") && req2.contains("pong") && req2.contains("again"));
}

#[tokio::test]
async fn a_provider_without_a_model_asks_for_one() {
    let (base, _rx) = mock("x").await;
    let ep = Endpoint { def: provider("custom").unwrap(), key: String::new(), base };
    let d = ChatDriver::new(ep, String::new(), String::new(), &[]);
    let e = d.prompt("hi", &TurnCtx::auto(), &mut |_| {}).await.unwrap_err().to_string();
    assert!(e.contains("Pick a model"), "{e}");
}

/// The priority chain: the primary points at a dead endpoint, so the reply must come from the fallback.
#[tokio::test]
async fn a_failing_primary_falls_back_to_the_next_model() {
    use kochukunj_core::{provider::Provider, runtime::Runtime, store::Store, Event, Fallback};
    let dir = std::env::temp_dir().join(format!("kochukunj-fb-{}", std::process::id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.clone());
    // A port nothing listens on.
    let dead = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); format!("http://{}/v1", l.local_addr().unwrap()) };
    rt.store.set_setting("url.custom", &dead).unwrap();
    let mut a = rt.store.create_agent("fb", "", "openai-compat", "custom", dir.to_str().unwrap()).unwrap();
    a.model = "m".into();
    a.fallbacks = vec![Fallback { backend: "default".into(), command: String::new(), model: String::new() }];
    rt.store.update_agent(&a).unwrap();
    let mut rx = rt.events.subscribe();
    rt.send(&a.id, "hello there").await.unwrap();
    let reply = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            match rx.recv().await.unwrap() {
                Event::Message(m) if m.role == "assistant" => return m.text,
                Event::Error { error, .. } => panic!("turn failed: {error}"),
                _ => {}
            }
        }
    }).await.expect("a reply");
    assert!(reply.contains("hello there"), "{reply}"); // the echo provider answered
}


/// A model that asks for a tool, gets the result, then answers. Checks the loop, the sandbox and the approval path.
#[tokio::test]
async fn the_model_can_call_tools_in_the_workspace() {
    use kochukunj_core::chat::ChatTools;
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", l.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        let mut n = 0;
        loop {
            let Ok((mut s, _)) = l.accept().await else { break };
            let mut buf = vec![0u8; 131072];
            let mut got = s.read(&mut buf).await.unwrap_or(0);
            loop {
                let t = String::from_utf8_lossy(&buf[..got]).to_string();
                if let Some((h, b)) = t.split_once("\r\n\r\n") {
                    let len = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                    if b.len() >= len { seen2.lock().unwrap().push(t); break; }
                }
                let m = s.read(&mut buf[got..]).await.unwrap_or(0);
                if m == 0 { break; }
                got += m;
            }
            n += 1;
            let body = if n == 1 {
                // Two tool calls in one answer: a write, and an escape attempt.
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\":\\\"notes.txt\\\",\\\"content\\\":\\\"hello\\\"}\"}},{\"index\":1,\"id\":\"c2\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"../secret.txt\\\"}\"}}]}}]}\n\ndata: [DONE]\n\n".to_string()
            } else {
                "data: {\"choices\":[{\"delta\":{\"content\":\"all done\"}}]}\n\ndata: [DONE]\n\n".to_string()
            };
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
        }
    });
    let ws = std::env::temp_dir().join(format!("kochukunj-tools-{}", std::process::id()));
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.parent().unwrap().join("secret.txt"), "top secret").unwrap();
    let ep = Endpoint { def: provider("custom").unwrap(), key: String::new(), base };
    let d = ChatDriver::new(ep, String::new(), "m".into(), &[]).with_tools(ChatTools { workspace: ws.clone(), mcp_url: None, browser: false, extra: vec![] });
    let mut tools = vec![];
    let r = d.prompt("make a note", &TurnCtx::auto(), &mut |e| if let kochukunj_core::driver::TurnEvent::Tool { title } = e { tools.push(title) }).await.unwrap();
    assert_eq!(r, "all done");
    assert_eq!(std::fs::read_to_string(ws.join("notes.txt")).unwrap(), "hello", "the file was written inside the workspace");
    assert_eq!(tools.len(), 2);
    let second = seen.lock().unwrap()[1].clone();
    assert!(second.contains("Wrote 5 bytes"), "the tool result went back to the model");
    assert!(second.contains("outside the workspace") && !second.contains("top secret"), "an escape attempt is refused");
}
