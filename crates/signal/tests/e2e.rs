//! End to end, in private mode, with the transport stood in by Signal's relay:
//! email sign-in -> register host -> QR pairing -> tickets -> Signal -> mutual auth -> revoke.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_account::{Account, Mailer};
use kochukunj_remote::auth::*;
use kochukunj_remote::identity::Identity;
use kochukunj_remote::ticket::{HostTicketCheck, TicketVerifier};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

#[derive(Default)] struct Mail(Mutex<Vec<(String, String)>>);
impl Mailer for Mail { fn send_code(&self, e: &str, c: &str) { self.0.lock().unwrap().push((e.into(), c.into())); } }

struct Env { signal: kochukunj_signal::App, acct: String, sig: String, account: kochukunj_account::App, mail: Arc<Mail>, http: reqwest::Client, verifier: TicketVerifier }
async fn env() -> Env {
    let mail = Arc::new(Mail::default());
    let account = Account::open(":memory:", mail.clone()).unwrap();
    let verifier = TicketVerifier::from_jwks(&account.jwks()).unwrap();
    let signal = kochukunj_signal::Signal::new(TicketVerifier::from_jwks(&account.jwks()).unwrap(), account.clone());
    let account2 = account.clone();
    let signal_handle = signal.clone();
    let a = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let s = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (acct, sig) = (format!("http://{}", a.local_addr().unwrap()), format!("ws://{}/signal", s.local_addr().unwrap()));
    tokio::spawn(async move { let _ = axum::serve(a, kochukunj_account::router(account2)).await; });
    tokio::spawn(async move { let _ = axum::serve(s, kochukunj_signal::router(signal)).await; });
    Env { signal: signal_handle, acct, sig, account, mail, http: reqwest::Client::new(), verifier }
}

impl Env {
    async fn post(&self, path: &str, tok: Option<&str>, body: Value) -> (u16, Value) {
        let mut r = self.http.post(format!("{}{path}", self.acct)).json(&body);
        if let Some(t) = tok { r = r.bearer_auth(t); }
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }
    async fn sign_in(&self, email: &str) -> String {
        assert_eq!(self.post("/v1/auth/email/start", None, json!({"email": email})).await.0, 204);
        let code = self.mail.0.lock().unwrap().iter().rev().find(|(e, _)| e == email).unwrap().1.clone();
        let (st, v) = self.post("/v1/auth/email/verify", None, json!({"email": email, "code": code})).await;
        assert_eq!(st, 200); v["session"].as_str().unwrap().to_string()
    }
}

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
async fn say(w: &mut Ws, v: Value) { w.send(Message::Text(v.to_string().into())).await.unwrap(); }
async fn hear(w: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(3), w.next()).await.expect("timed out") {
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).unwrap(),
            Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return json!({"type": "closed"}),
            _ => {}
        }
    }
}
async fn join(e: &Env, ticket: &str) -> (Ws, Value) {
    let (mut w, _) = connect_async(&e.sig).await.unwrap();
    say(&mut w, json!({"type": "hello", "ticket": ticket})).await;
    let first = hear(&mut w).await;
    (w, first)
}

struct Paired { host: Identity, phone: Identity, host_id: String, host_session: String, phone_session: String, device_id: String, pinned: [u8; 32] }
async fn pair(e: &Env) -> Paired {
    let host_session = e.sign_in("me@example.com").await;
    let host = Identity::generate();
    let (_, h) = e.post("/v1/hosts", Some(&host_session), json!({"host_pub": B64.encode(host.public_bytes())})).await;
    let host_id = h["host_id"].as_str().unwrap().to_string();
    let (_, q) = e.post("/v1/pair/code", Some(&host_session), json!({"host_id": host_id})).await; // shown as a QR
    let phone = Identity::generate();
    let (st, r) = e.post("/v1/pair/redeem", None, json!({"code": q["code"], "device_pub": B64.encode(phone.public_bytes()), "device_name": "Pixel"})).await;
    assert_eq!(st, 200, "{r}");
    // the phone pins the key the QR vouched for, and checks the directory entry matches
    let hp = B64.decode(r["host"]["host_pub"].as_str().unwrap()).unwrap();
    let pinned: [u8; 32] = Sha256::digest(&hp).into();
    assert_eq!(B64.encode(pinned), q["host_fp"].as_str().unwrap());
    Paired { host, phone, host_id, host_session, phone_session: r["session"].as_str().unwrap().into(), device_id: r["device_id"].as_str().unwrap().into(), pinned }
}
async fn ticket(e: &Env, session: &str, host_id: &str) -> String {
    let (st, v) = e.post("/v1/ticket", Some(session), json!({"host_id": host_id})).await;
    assert_eq!(st, 200, "{v}"); v["ticket"].as_str().unwrap().into()
}

#[tokio::test]
async fn pair_connect_and_authenticate() {
    let e = env().await;
    let p = pair(&e).await;
    let (ht, pt) = (ticket(&e, &p.host_session, &p.host_id).await, ticket(&e, &p.phone_session, &p.host_id).await);
    let (mut host, r) = join(&e, &ht).await;
    assert_eq!(r["type"], "ready");
    let (mut phone, r) = join(&e, &pt).await;
    assert_eq!(r["type"], "ready");
    let joined = hear(&mut host).await;
    assert_eq!((joined["type"].as_str(), joined["device"].as_str(), joined["state"].as_str()), (Some("peer"), Some(p.device_id.as_str()), Some("joined")));

    let bind = Binding { client: [1; 32], host: [2; 32] }; // WebRTC fingerprints in the real transport
    let (ch, nonce) = host_challenge(&bind.host);
    say(&mut host, json!({"type": "msg", "to": p.device_id, "data": ch})).await;
    let got: Challenge = serde_json::from_value(hear(&mut phone).await["data"].clone()).unwrap();
    say(&mut phone, json!({"type": "msg", "data": client_auth(&p.phone, &pt, &got, &bind).unwrap()})).await;
    let m = hear(&mut host).await;
    assert_eq!(m["from"], p.device_id.as_str());
    let check = HostTicketCheck { verifier: &e.verifier, epochs: e.account.as_ref() };
    let (reply, claims) = host_respond(&p.host, &p.host_id, &nonce, &bind, &check, &serde_json::from_value(m["data"].clone()).unwrap()).unwrap();
    assert_eq!(claims.role, "full");
    say(&mut host, json!({"type": "msg", "to": p.device_id, "data": reply})).await;
    let reply: HostAuth = serde_json::from_value(hear(&mut phone).await["data"].clone()).unwrap();
    client_finish(&p.pinned, &got, &pt, &bind, &reply).unwrap();
}

#[tokio::test]
async fn pairing_code_is_single_use_and_owner_only() {
    let e = env().await;
    let s = e.sign_in("a@example.com").await;
    let host = Identity::generate();
    let (_, h) = e.post("/v1/hosts", Some(&s), json!({"host_pub": B64.encode(host.public_bytes())})).await;
    let hid = h["host_id"].clone();
    let (_, q) = e.post("/v1/pair/code", Some(&s), json!({"host_id": hid})).await;
    let body = |k: &Identity| json!({"code": q["code"], "device_pub": B64.encode(k.public_bytes()), "device_name": "x"});
    assert_eq!(e.post("/v1/pair/redeem", None, body(&Identity::generate())).await.0, 200);
    assert_eq!(e.post("/v1/pair/redeem", None, body(&Identity::generate())).await.0, 401, "second use");
    let other = e.sign_in("b@example.com").await;
    assert_eq!(e.post("/v1/pair/code", Some(&other), json!({"host_id": hid})).await.0, 404, "not the owner");
    assert_eq!(e.post("/v1/pair/redeem", None, json!({"code": "nope", "device_pub": B64.encode([0u8; 32]), "device_name": "x"})).await.0, 401);
}

#[tokio::test]
async fn email_code_wrong_guesses_lock_out() {
    let e = env().await;
    e.post("/v1/auth/email/start", None, json!({"email": "c@example.com"})).await;
    for _ in 0..5 { assert_eq!(e.post("/v1/auth/email/verify", None, json!({"email": "c@example.com", "code": "000000x"})).await.0, 401); }
    let real = e.mail.0.lock().unwrap()[0].1.clone();
    assert_eq!(e.post("/v1/auth/email/verify", None, json!({"email": "c@example.com", "code": real})).await.0, 401, "locked after 5 tries");
}

#[tokio::test]
async fn phone_needs_host_online_and_bad_tickets_are_refused() {
    let e = env().await;
    let p = pair(&e).await;
    let pt = ticket(&e, &p.phone_session, &p.host_id).await;
    assert_eq!(join(&e, &pt).await.1["code"], "host_unavailable");
    assert_eq!(join(&e, "not.a.ticket").await.1["code"], "bad_ticket");
    // a host-role ticket cannot be minted from a phone session
    assert_eq!(e.post("/v1/devices", Some(&p.phone_session), json!({})).await.0, 405);
}

#[tokio::test]
async fn sender_cannot_be_spoofed() {
    let e = env().await;
    let p = pair(&e).await;
    let (mut host, _) = join(&e, &ticket(&e, &p.host_session, &p.host_id).await).await;
    let (mut phone, _) = join(&e, &ticket(&e, &p.phone_session, &p.host_id).await).await;
    hear(&mut host).await; // peer joined
    say(&mut phone, json!({"type": "msg", "from": "someone-else", "data": "hi"})).await;
    let m = hear(&mut host).await;
    assert_eq!((m["from"].as_str(), m["data"].as_str()), (Some(p.device_id.as_str()), Some("hi")));
}

#[tokio::test]
async fn revoking_a_phone_cuts_it_off() {
    let e = env().await;
    let p = pair(&e).await;
    let pt = ticket(&e, &p.phone_session, &p.host_id).await;
    let (mut host, _) = join(&e, &ticket(&e, &p.host_session, &p.host_id).await).await;
    let (mut phone, r) = join(&e, &pt).await;
    assert_eq!(r["type"], "ready");
    hear(&mut host).await;
    let r = e.http.delete(format!("{}/v1/devices/{}", e.acct, p.device_id)).bearer_auth(&p.host_session).send().await.unwrap();
    assert_eq!(r.status(), 204);
    say(&mut phone, json!({"type": "msg", "data": "still here?"})).await; // live link dies on the next message
    assert_eq!(hear(&mut phone).await["type"], "closed");
    assert_eq!(e.post("/v1/ticket", Some(&p.phone_session), json!({"host_id": p.host_id})).await.0, 401, "session removed");
    assert_eq!(join(&e, &pt).await.1["code"], "bad_ticket", "old ticket no longer works");
    let list = e.http.get(format!("{}/v1/devices?host_id={}", e.acct, p.host_id)).bearer_auth(&p.host_session).send().await.unwrap().json::<Value>().await.unwrap();
    assert_eq!(list.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn peers_get_turn_credentials_and_fresh_ones_before_they_expire() {
    use hmac::{Hmac, Mac};
    use base64::engine::general_purpose::STANDARD;
    let e = env().await;
    e.signal.set_turn(Some(kochukunj_signal::turn::Turn::new("shared-secret-123", vec!["turn:turn.example:3478".into()]).with_ttl(std::time::Duration::from_secs(2))));
    e.signal.set_timing(kochukunj_signal::Timing { ping: std::time::Duration::from_millis(200), idle: std::time::Duration::from_secs(30) });
    let p = pair(&e).await;
    let (mut host, r) = join(&e, &ticket(&e, &p.host_session, &p.host_id).await).await;
    assert_eq!(r["type"], "ready");
    let t = &r["turn"];
    assert_eq!(t["urls"][0], "turn:turn.example:3478");
    // the credential is what coturn recomputes from the shared secret
    let user = t["username"].as_str().unwrap();
    let exp: u64 = user.split(':').next().unwrap().parse().unwrap();
    assert!(exp > kochukunj_remote::ticket::now() && exp <= kochukunj_remote::ticket::now() + 3);
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(b"shared-secret-123").unwrap();
    mac.update(user.as_bytes());
    assert_eq!(t["credential"].as_str().unwrap(), Engine::encode(&STANDARD, mac.finalize().into_bytes()));
    // halfway through its life a new one arrives on the same connection
    let m = hear(&mut host).await;
    assert_eq!(m["type"], "turn");
    assert_ne!(m["username"], t["username"]);
}
