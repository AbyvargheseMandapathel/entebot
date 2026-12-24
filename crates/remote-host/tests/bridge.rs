//! Whole stack, in process: account service, Signal, a real KochuKunj runtime with its API, the
//! host bridge, and a phone client written here against the same wire format.
mod common;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_account::{Account, Mailer};
use kochukunj_remote::identity::Identity;
use kochukunj_remote::frame::{Channel, Frame};
use kochukunj_remote::rpc::{EventEnvelope, RpcRequest};
use kochukunj_remote::ticket::TicketVerifier;
use kochukunj_remote_host::{Config, connect_once, enroll, pairing_url};
use futures_util::SinkExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use tokio_tungstenite::tungstenite::Message;

#[derive(Default)] struct Mail(Mutex<Vec<String>>);
impl Mailer for Mail { fn send_code(&self, _: &str, c: &str) { self.0.lock().unwrap().push(c.into()); } }
use common::{Phone, next_json};

struct Stack { signal: String, ticket: String, device: Identity, pinned: [u8; 32], rt: Arc<kochukunj_core::runtime::Runtime>, phone: Phone, device_id: String, host_session: String, acct: String, host_id: String, _task: tokio::task::JoinHandle<()> }

async fn stack() -> Stack {
    let mail = Arc::new(Mail::default());
    let account = Account::open(":memory:", mail.clone()).unwrap();
    let signal = kochukunj_signal::Signal::new(TicketVerifier::from_jwks(&account.jwks()).unwrap(), account.clone());
    let (a, s) = (tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(), tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    let (acct, sig) = (format!("http://{}", a.local_addr().unwrap()), format!("ws://{}/signal", s.local_addr().unwrap()));
    let acc2 = account.clone();
    tokio::spawn(async move { let _ = axum::serve(a, kochukunj_account::router(acc2)).await; });
    tokio::spawn(async move { let _ = axum::serve(s, kochukunj_signal::router(signal)).await; });

    // the desktop signs in and enrols
    let http = reqwest::Client::new();
    http.post(format!("{acct}/v1/auth/email/start")).json(&json!({"email": "me@example.com"})).send().await.unwrap();
    let code = mail.0.lock().unwrap()[0].clone();
    let v: Value = http.post(format!("{acct}/v1/auth/email/verify")).json(&json!({"email": "me@example.com", "code": code})).send().await.unwrap().json().await.unwrap();
    let host_session = v["session"].as_str().unwrap().to_string();
    let mut cfg: Config = enroll(&acct, &sig, &host_session).await.unwrap();
    cfg.rtc.bind = vec!["127.0.0.1:0".into()]; // the test machine's loopback is the only network needed

    // a real runtime and its API
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let db = std::env::temp_dir().join(format!("kochukunj-remote-test-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))).join("kochukunj.db");
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let rt = kochukunj_server::open_runtime(&db).unwrap();
    rt.store.create_agent("Aria", "be helpful", "default", "", db.parent().unwrap().to_str().unwrap()).unwrap();
    let api = kochukunj_server::router(rt.clone(), None);
    let (rt2, cfg2) = (rt.clone(), cfg.clone());
    let task = tokio::spawn(async move { let _ = connect_once(&cfg2, &rt2, &api).await; });

    // the phone scans the QR
    let qr = pairing_url(&cfg).await.unwrap();
    let q: std::collections::HashMap<String, String> = qr.strip_prefix("kochukunj://pair?").unwrap().split('&').map(|kv| { let (k, v) = kv.split_once('=').unwrap(); (k.into(), v.replace("%3A", ":").replace("%2F", "/")) }).collect();
    let device = Identity::generate();
    let r: Value = http.post(format!("{}/v1/pair/redeem", q["a"])).json(&json!({"code": q["c"], "device_pub": B64.encode(device.public_bytes()), "device_name": "Pixel"})).send().await.unwrap().json().await.unwrap();
    let hp = B64.decode(r["host"]["host_pub"].as_str().unwrap()).unwrap();
    let pinned: [u8; 32] = Sha256::digest(&hp).into();
    assert_eq!(B64.encode(pinned), q["f"]);
    let device_id = r["device_id"].as_str().unwrap().to_string();
    let t: Value = http.post(format!("{}/v1/ticket", q["a"])).bearer_auth(r["session"].as_str().unwrap()).json(&json!({"host_id": q["h"]})).send().await.unwrap().json().await.unwrap();
    let ticket = t["ticket"].as_str().unwrap().to_string();

    // wait for the host to be online, then connect and authenticate
    let phone = loop {
        match common::handshake(&q["s"], &ticket, &device, pinned).await { Ok(p) => break p, Err(_) => tokio::time::sleep(std::time::Duration::from_millis(50)).await }
    };
    Stack { signal: q["s"].clone(), ticket, device, pinned, rt, phone, device_id, host_session, acct, host_id: q["h"].clone(), _task: task }
}

#[tokio::test]
async fn phone_lists_agents_and_reads_messages() {
    let mut s = stack().await;
    let r = s.phone.rpc("GET", "/api/agents", None).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body[0]["name"], "Aria");
    let id = r.body[0]["id"].as_str().unwrap().to_string();
    let m = s.phone.rpc("GET", &format!("/api/agents/{id}/messages"), None).await;
    assert_eq!((m.status, m.body.is_array()), (200, true));
}

#[tokio::test]
async fn sensitive_routes_are_refused() {
    let mut s = stack().await;
    for (m, p) in [("POST", "/api/agents"), ("GET", "/api/vault"), ("PUT", "/api/vault/x"), ("GET", "/api/credentials"), ("POST", "/api/open-url"), ("GET", "/api/agents/../vault")] {
        let r = s.phone.rpc(m, p, Some(json!({}))).await;
        assert_eq!(r.status, 403, "{m} {p}");
    }
}

#[tokio::test]
async fn emergency_stop_and_resume_work_from_the_phone() {
    let mut s = stack().await;
    assert_eq!(s.phone.rpc("POST", "/api/emergency/stop", Some(json!({}))).await.status, 204);
    let st = s.phone.rpc("GET", "/api/emergency", None).await;
    assert_eq!(st.status, 200);
    assert_eq!(s.phone.rpc("POST", "/api/emergency/resume", Some(json!({}))).await.status, 204);
}

#[tokio::test]
async fn runtime_events_reach_the_phone_encrypted_and_in_order() {
    let mut s = stack().await;
    for on in [true, false] { let _ = s.rt.events.send(kochukunj_core::Event::Thinking { agent_id: "a".into(), on }); }
    let mut got = vec![];
    while got.len() < 2 {
        let f = s.phone.frame().await;
        assert_eq!(f.channel, Channel::Events);
        got.push(serde_json::from_slice::<EventEnvelope>(&f.payload).unwrap());
    }
    assert_eq!(got.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!((got[0].event["type"].as_str(), got[0].event["on"].as_bool()), (Some("thinking"), Some(true)));
}

#[tokio::test]
async fn revoked_phone_loses_access() {
    let mut s = stack().await;
    assert_eq!(s.phone.rpc("GET", "/api/agents", None).await.status, 200);
    let r = reqwest::Client::new().delete(format!("{}/v1/devices/{}", s.acct, s.device_id)).bearer_auth(&s.host_session).send().await.unwrap();
    assert_eq!(r.status(), 204);
    let rec = s.phone.chan.seal(&Frame::new(Channel::Rpc, serde_json::to_vec(&RpcRequest { id: 99, method: "GET".into(), path: "/api/agents".into(), body: None }).unwrap()).encode().unwrap()).unwrap();
    s.phone.ws.send(Message::Text(json!({"type": "msg", "data": {"t": "rec", "d": B64.encode(rec)}}).to_string().into())).await.unwrap();
    assert_eq!(next_json(&mut s.phone.ws).await["type"], "closed");
    let _ = &s.host_id;
}

#[tokio::test]
async fn phone_works_over_the_encrypted_relay() {
    let s = stack().await;
    let mut p = common::handshake_relay(&s.signal, &s.ticket, &s.device, s.pinned).await.unwrap();
    let r = p.rpc("GET", "/api/agents", None).await;
    assert_eq!((r.status, r.body[0]["name"].as_str()), (200, Some("Aria")));
    // the same allowlist applies on this path
    assert_eq!(p.rpc("GET", "/api/vault", None).await.status, 403);
}

#[tokio::test]
async fn a_grant_works_once_and_a_wrong_pin_fails_over_the_relay() {
    let s = stack().await;
    let wrong = common::handshake_relay(&s.signal, &s.ticket, &s.device, [7u8; 32]).await;
    assert!(wrong.is_err(), "pinned key mismatch must abort");
    // a made-up grant is refused
    let (mut ws, _) = tokio_tungstenite::connect_async(s.signal.replace("/signal", "/relay")).await.unwrap();
    ws.send(Message::Text(json!({"grant": "nope"}).to_string().into())).await.unwrap();
    assert_eq!(next_json(&mut ws).await["code"], "bad_grant");
}

#[tokio::test]
async fn revoking_a_phone_closes_its_relay_and_blocks_new_ones() {
    let s = stack().await;
    let mut p = common::handshake_relay(&s.signal, &s.ticket, &s.device, s.pinned).await.unwrap();
    assert_eq!(p.rpc("GET", "/api/agents", None).await.status, 200);
    let r = reqwest::Client::new().delete(format!("{}/v1/devices/{}", s.acct, s.device_id)).bearer_auth(&s.host_session).send().await.unwrap();
    assert_eq!(r.status(), 204);
    let rec = p.chan.seal(&Frame::new(Channel::Rpc, serde_json::to_vec(&RpcRequest { id: 99, method: "GET".into(), path: "/api/agents".into(), body: None }).unwrap()).encode().unwrap()).unwrap();
    p.send_rec(rec).await;
    let closed = tokio::time::timeout(std::time::Duration::from_secs(5), async { loop { match futures_util::StreamExt::next(&mut p.ws).await { Some(Ok(Message::Binary(_))) => panic!("answered a revoked phone"), Some(Ok(_)) => {}, _ => break } } }).await;
    assert!(closed.is_ok(), "relay must close");
    assert!(common::handshake_relay(&s.signal, &s.ticket, &s.device, s.pinned).await.is_err(), "no new relay for a revoked phone");
}

#[tokio::test]
async fn a_grant_cannot_be_used_twice() {
    let s = stack().await;
    let (mut sig, _) = tokio_tungstenite::connect_async(&s.signal).await.unwrap();
    sig.send(Message::Text(json!({"type": "hello", "ticket": s.ticket}).to_string().into())).await.unwrap();
    assert_eq!(next_json(&mut sig).await["type"], "ready");
    sig.send(Message::Text(json!({"type": "relay_request"}).to_string().into())).await.unwrap();
    let g = loop { let m = next_json(&mut sig).await; if m["type"] == "relay_grant" { break m; } };
    let url = s.signal.replace("/signal", "/relay");
    let (mut a, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    a.send(Message::Text(json!({"grant": g["grant"]}).to_string().into())).await.unwrap();
    assert_eq!(next_json(&mut a).await["type"], "ready"); // the host side was already waiting with its grant
    let (mut b, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    b.send(Message::Text(json!({"grant": g["grant"]}).to_string().into())).await.unwrap();
    assert_eq!(next_json(&mut b).await["code"], "bad_grant");
}

#[tokio::test]
async fn phone_works_over_a_direct_webrtc_channel() {
    let s = stack().await;
    let mut p = common::handshake_rtc(&s.signal, &s.ticket, &s.device, s.pinned).await.unwrap();
    let r = p.rpc("GET", "/api/agents", None).await;
    assert_eq!((r.status, r.body[0]["name"].as_str()), (200, Some("Aria")));
    assert_eq!(p.rpc("GET", "/api/vault", None).await.status, 403);
}

#[tokio::test]
async fn a_wrong_pin_aborts_the_direct_path_too() {
    let s = stack().await;
    assert!(common::handshake_rtc(&s.signal, &s.ticket, &s.device, [9u8; 32]).await.is_err());
}

#[tokio::test]
async fn revoking_a_phone_ends_its_direct_session() {
    let mut s = stack().await;
    let mut p = common::handshake_rtc(&s.signal, &s.ticket, &s.device, s.pinned).await.unwrap();
    assert_eq!(p.rpc("GET", "/api/agents", None).await.status, 200);
    let r = reqwest::Client::new().delete(format!("{}/v1/devices/{}", s.acct, s.device_id)).bearer_auth(&s.host_session).send().await.unwrap();
    assert_eq!(r.status(), 204);
    // This in-process Signal learns of the revocation on the phone's next message (a standalone Signal is told at once and
    // closes the connection itself); it then closes the phone's Signal connection, the host hears it and drops the direct session.
    p.ws.send(Message::Text(json!({"type": "msg", "data": {}}).to_string().into())).await.unwrap();
    let end = tokio::time::timeout(std::time::Duration::from_secs(5), async { while p.rtc.as_mut().unwrap().inbox.recv().await.is_some() {} }).await;
    assert!(end.is_ok(), "the direct channel must close");
    let _ = &mut s;
}
