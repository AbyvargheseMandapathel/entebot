//! The desktop when the network misbehaves: a relay that goes silent, and a relay that restarts.
mod common;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use common::{Phone, handshake};
use kochukunj_account::{Account, Mailer};
use kochukunj_remote::{identity::Identity, ticket::TicketVerifier};
use kochukunj_remote_host::{Config, LinkStatus, Timing, connect_timed, enroll, new_status, pairing_url, run_timed};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{sync::{Arc, Mutex}, time::Duration};
use tokio_tungstenite::tungstenite::Message;

#[derive(Default)] struct Mail(Mutex<Vec<String>>);
impl Mailer for Mail { fn send_code(&self, _: &str, c: &str) { self.0.lock().unwrap().push(c.into()); } }

const FAST: Timing = Timing { ping: Duration::from_millis(100), idle: Duration::from_millis(1500), max_retry: Duration::from_secs(1) };

struct Acct { url: String, account: kochukunj_account::App, cfg: Config, http: reqwest::Client }

/// An account service plus a host already signed in; `signal_url` is where that host will connect.
async fn account(signal_url: &str) -> Acct {
    let mail = Arc::new(Mail::default());
    let account = Account::open(":memory:", mail.clone()).unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let a2 = account.clone();
    tokio::spawn(async move { let _ = axum::serve(l, kochukunj_account::router(a2)).await; });
    let http = reqwest::Client::new();
    http.post(format!("{url}/v1/auth/email/start")).json(&json!({"email": "me@example.com"})).send().await.unwrap();
    let code = mail.0.lock().unwrap()[0].clone();
    let v: Value = http.post(format!("{url}/v1/auth/email/verify")).json(&json!({"email": "me@example.com", "code": code})).send().await.unwrap().json().await.unwrap();
    let cfg = enroll(&url, signal_url, v["session"].as_str().unwrap()).await.unwrap();
    Acct { url, account, cfg, http }
}

fn runtime() -> (Arc<kochukunj_core::runtime::Runtime>, axum::Router) {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("kochukunj-recovery-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rt = kochukunj_server::open_runtime(&dir.join("kochukunj.db")).unwrap();
    rt.store.create_agent("Aria", "x", "default", "", dir.to_str().unwrap()).unwrap();
    let api = kochukunj_server::router(rt.clone(), None);
    (rt, api)
}

#[tokio::test]
async fn a_relay_that_goes_silent_is_given_up_on() {
    // a "Signal" that accepts the host, says ready, then never reads or writes again, like a dead network path
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let signal_url = format!("ws://{}/signal", l.local_addr().unwrap());
    tokio::spawn(async move {
        let (tcp, _) = l.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let _hello = ws.next().await;
        ws.send(Message::Text(json!({"type": "ready", "role": "host"}).to_string().into())).await.unwrap();
        let _held = ws; // keep the socket open, say nothing
        tokio::time::sleep(Duration::from_secs(60)).await;
    });
    let a = account(&signal_url).await;
    let (rt, api) = runtime();
    let started = std::time::Instant::now();
    let r = tokio::time::timeout(Duration::from_secs(10), connect_timed(&a.cfg, &rt, &api, FAST)).await.expect("the host must notice on its own, not hang");
    let e = r.expect_err("a silent relay is an error, so the caller reconnects").to_string();
    assert!(e.contains("silent"), "{e}");
    assert!(started.elapsed() < Duration::from_secs(5), "took {:?}", started.elapsed());
}

/// Signal on a fixed port, in its own runtime so that dropping it really cuts every connection, like a crash.
struct SignalProc { rt: Option<tokio::runtime::Runtime> }
impl SignalProc {
    fn start(port: u16, verifier: TicketVerifier, epochs: Arc<dyn kochukunj_remote::ticket::EpochSource>) -> Self {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let signal = kochukunj_signal::Signal::new(verifier, epochs);
        signal.set_timing(kochukunj_signal::Timing { ping: Duration::from_millis(100), idle: Duration::from_millis(1500) });
        let app = kochukunj_signal::router(signal);
        let l = (0..50).find_map(|_| std::net::TcpListener::bind(("127.0.0.1", port)).ok().or_else(|| { std::thread::sleep(Duration::from_millis(100)); None })).expect("could not bind the port again");
        l.set_nonblocking(true).unwrap();
        rt.spawn(async move { let _ = axum::serve(tokio::net::TcpListener::from_std(l).unwrap(), app).await; });
        SignalProc { rt: Some(rt) }
    }
    fn crash(&mut self) { if let Some(rt) = self.rt.take() { rt.shutdown_background(); } }
}
impl Drop for SignalProc { fn drop(&mut self) { self.crash(); } } // a runtime may not be dropped inside async code

async fn wait_for(status: &kochukunj_remote_host::Status, want: fn(&LinkStatus) -> bool, secs: u64) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    while std::time::Instant::now() < end { if want(&status.lock().unwrap()) { return true; } tokio::time::sleep(Duration::from_millis(50)).await; }
    false
}

#[tokio::test]
async fn desktop_and_phone_recover_when_signal_restarts() {
    let port = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap().port() };
    let signal_url = format!("ws://127.0.0.1:{port}/signal");
    let a = account(&signal_url).await;
    let verifier = || TicketVerifier::from_jwks(&a.account.jwks()).unwrap();
    let mut signal = SignalProc::start(port, verifier(), a.account.clone());

    let (rt, api) = runtime();
    let status = new_status();
    tokio::spawn(run_timed(a.cfg.clone(), rt, api, status.clone(), FAST));
    assert!(wait_for(&status, |s| *s == LinkStatus::Online, 10).await, "desktop never came online");

    // pair a phone
    let q = pairing_url(&a.cfg).await.unwrap();
    let code = q.split("&c=").nth(1).unwrap().split('&').next().unwrap().to_string();
    let device = Identity::generate();
    let r: Value = a.http.post(format!("{}/v1/pair/redeem", a.url)).json(&json!({"code": code, "device_pub": B64.encode(device.public_bytes()), "device_name": "Pixel"})).send().await.unwrap().json().await.unwrap();
    let hp = B64.decode(r["host"]["host_pub"].as_str().unwrap()).unwrap();
    let pinned: [u8; 32] = Sha256::digest(&hp).into();
    let session = r["session"].as_str().unwrap().to_string();
    let ticket = || async { let t: Value = a.http.post(format!("{}/v1/ticket", a.url)).bearer_auth(&session).json(&json!({"host_id": a.cfg.host_id})).send().await.unwrap().json().await.unwrap(); t["ticket"].as_str().unwrap().to_string() };

    let mut phone: Phone = handshake(&signal_url, &ticket().await, &device, pinned).await.expect("first connection");
    assert_eq!(phone.rpc("GET", "/api/agents", None).await.status, 200);

    // Signal crashes: every connection drops without a goodbye
    signal.crash();
    assert!(wait_for(&status, |s| matches!(s, LinkStatus::Offline { .. } | LinkStatus::Connecting), 10).await, "desktop did not notice Signal was gone");
    // the phone's old connection is simply dead
    let dead = phone.ws.next().await;
    assert!(matches!(dead, None | Some(Err(_)) | Some(Ok(Message::Close(_)))), "{dead:?}");

    // Signal comes back (empty memory, same keys); the desktop finds it on its own and a fresh phone connection works
    let _signal2 = SignalProc::start(port, verifier(), a.account.clone());
    assert!(wait_for(&status, |s| *s == LinkStatus::Online, 15).await, "desktop did not reconnect: {:?}", status.lock().unwrap());
    let mut phone = loop {
        match handshake(&signal_url, &ticket().await, &device, pinned).await { Ok(p) => break p, Err(_) => tokio::time::sleep(Duration::from_millis(100)).await }
    };
    let r = phone.rpc("GET", "/api/agents", None).await;
    assert_eq!((r.status, r.body[0]["name"].as_str()), (200, Some("Aria")));
}
