//! The API-provider driver against a tiny local OpenAI-compatible server.
use ente_core::{chat::{provider, ChatDriver, Endpoint}, driver::{Driver, TurnCtx}, Message};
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
                let body = format!(r#"{{"choices":[{{"message":{{"content":"{reply}"}}}}]}}"#);
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            });
        }
    });
    (base, rx)
}

fn msg(role: &str, text: &str) -> Message { Message { id: "x".into(), agent_id: "a".into(), role: role.into(), text: text.into(), ts: 0 } }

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
