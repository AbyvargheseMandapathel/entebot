//! What Signal does when peers vanish or the host reconnects.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_account::{Account, Mailer};
use kochukunj_remote::ticket::TicketVerifier;
use kochukunj_signal::Timing;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{sync::{Arc, Mutex}, time::Duration};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

#[derive(Default)] struct Mail(Mutex<Vec<String>>);
impl Mailer for Mail { fn send_code(&self, _: &str, c: &str) { self.0.lock().unwrap().push(c.into()); } }
type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
const PING: Duration = Duration::from_millis(200);
const IDLE: Duration = Duration::from_millis(3000);

struct Env { acct: String, sig: String, mail: Arc<Mail>, http: reqwest::Client, host_session: String, phone_session: String, host_id: String }

async fn env() -> Env {
    let mail = Arc::new(Mail::default());
    let account = Account::open(":memory:", mail.clone()).unwrap();
    let signal = kochukunj_signal::Signal::new(TicketVerifier::from_jwks(&account.jwks()).unwrap(), account.clone());
    // Short enough to test quickly, long enough that a busy CI machine (debug build, tests in parallel) never
    // stalls a live peer past the idle limit.
    signal.set_timing(Timing { ping: PING, idle: IDLE });
    let (a, s) = (tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(), tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    let (acct, sig) = (format!("http://{}", a.local_addr().unwrap()), format!("ws://{}/signal", s.local_addr().unwrap()));
    let acc2 = account.clone();
    tokio::spawn(async move { let _ = axum::serve(a, kochukunj_account::router(acc2)).await; });
    tokio::spawn(async move { let _ = axum::serve(s, kochukunj_signal::router(signal)).await; });
    let http = reqwest::Client::new();
    let post = |path: &str, tok: Option<&str>, body: Value| {
        let (http, url, tok) = (http.clone(), format!("{acct}{path}"), tok.map(String::from));
        async move { let mut r = http.post(url).json(&body); if let Some(t) = tok { r = r.bearer_auth(t); } r.send().await.unwrap().json::<Value>().await.unwrap_or(Value::Null) }
    };
    post("/v1/auth/email/start", None, json!({"email": "me@example.com"})).await;
    let code = mail.0.lock().unwrap()[0].clone();
    let host_session = post("/v1/auth/email/verify", None, json!({"email": "me@example.com", "code": code})).await["session"].as_str().unwrap().to_string();
    let host_id = post("/v1/hosts", Some(&host_session), json!({"host_pub": B64.encode([5u8; 32])})).await["host_id"].as_str().unwrap().to_string();
    let q = post("/v1/pair/code", Some(&host_session), json!({"host_id": host_id})).await;
    let r = post("/v1/pair/redeem", None, json!({"code": q["code"], "device_pub": B64.encode([6u8; 32]), "device_name": "Pixel"})).await;
    Env { acct, sig, mail, http, host_session, phone_session: r["session"].as_str().unwrap().into(), host_id }
}

impl Env {
    async fn ticket(&self, session: &str) -> String {
        let r: Value = self.http.post(format!("{}/v1/ticket", self.acct)).bearer_auth(session).json(&json!({"host_id": self.host_id})).send().await.unwrap().json().await.unwrap();
        r["ticket"].as_str().unwrap().into()
    }
    async fn join(&self, session: &str) -> (Ws, Value) {
        let ticket = self.ticket(session).await;
        let (mut w, _) = connect_async(&self.sig).await.unwrap();
        w.send(Message::Text(json!({"type": "hello", "ticket": ticket}).to_string().into())).await.unwrap();
        let first = hear(&mut w, 3000).await;
        (w, first)
    }
}

/// Next text message, `{"type":"closed"}` if the socket ended, `{"type":"timeout"}` if nothing came in `ms`.
/// A peer that keeps calling this answers Signal's pings, like a real phone or browser does, so it stays alive.
/// The pong is sent (and flushed) here: tungstenite only queues its automatic pong until the next write or
/// flush, and a peer that only reads may never send it, which on a slow machine looks like a silent peer.
async fn hear(w: &mut Ws, ms: u64) -> Value {
    loop {
        match tokio::time::timeout(Duration::from_millis(ms), w.next()).await {
            Err(_) => return json!({"type": "timeout"}),
            Ok(Some(Ok(Message::Ping(p)))) => { let _ = w.send(Message::Pong(p)).await; }
            Ok(Some(Ok(Message::Text(t)))) => return serde_json::from_str(&t).unwrap(),
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => return json!({"type": "closed"}),
            _ => {}
        }
    }
}

#[tokio::test]
async fn a_peer_that_goes_silent_is_dropped_and_the_host_is_told() {
    let e = env().await;
    let (mut host, r) = e.join(&e.host_session).await;
    assert_eq!(r["type"], "ready");
    let (_phone, r) = e.join(&e.phone_session).await; // joined, then never read again: it cannot answer pings
    assert_eq!(r["type"], "ready");
    assert_eq!(hear(&mut host, 2000).await["state"], "joined");
    // the host keeps reading, so it keeps answering pings itself; the phone falls past the idle limit
    let left = hear(&mut host, (IDLE * 3).as_millis() as u64).await;
    assert_eq!((left["type"].as_str(), left["state"].as_str()), (Some("peer"), Some("left")), "{left}");
}

#[tokio::test]
async fn peers_that_answer_pings_are_never_dropped() {
    let e = env().await;
    let (mut host, _) = e.join(&e.host_session).await;
    let (mut phone, _) = e.join(&e.phone_session).await;
    assert_eq!(hear(&mut host, 2000).await["state"], "joined");
    // twice the idle limit, both sides reading
    let end = tokio::time::Instant::now() + IDLE * 2 + PING;
    while tokio::time::Instant::now() < end {
        let (h, p) = tokio::join!(hear(&mut host, 100), hear(&mut phone, 100));
        assert_eq!((h["type"].as_str(), p["type"].as_str()), (Some("timeout"), Some("timeout")), "nobody should have been dropped: {h} {p}");
    }
    phone.send(Message::Text(json!({"type": "msg", "data": "still here"}).to_string().into())).await.unwrap();
    assert_eq!(hear(&mut host, 2000).await["data"], "still here");
}

#[tokio::test]
async fn a_new_host_connection_sends_waiting_phones_away_to_reconnect() {
    let e = env().await;
    let (mut host1, _) = e.join(&e.host_session).await;
    let (mut phone, _) = e.join(&e.phone_session).await;
    assert_eq!(hear(&mut host1, 2000).await["state"], "joined");

    // the desktop's network changed: it reconnects while Signal still holds the old connection
    let (mut host2, r) = e.join(&e.host_session).await;
    assert_eq!(r["type"], "ready");
    let told = hear(&mut phone, 2000).await;
    assert_eq!(told["code"], "host_unavailable", "the phone must be sent away, not left hanging: {told}");
    assert_eq!(hear(&mut phone, 2000).await["type"], "closed");

    // it comes straight back and meets the new host
    let (mut phone, r) = e.join(&e.phone_session).await;
    assert_eq!(r["type"], "ready");
    let j = hear(&mut host2, 2000).await;
    assert_eq!((j["type"].as_str(), j["state"].as_str()), (Some("peer"), Some("joined")));
    phone.send(Message::Text(json!({"type": "msg", "data": "hello again"}).to_string().into())).await.unwrap();
    assert_eq!(hear(&mut host2, 2000).await["data"], "hello again");
    let _ = &mut host1; let _ = &e.mail;
}
