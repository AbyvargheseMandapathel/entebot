//! Signal as its own process: it shares nothing with the account service except HTTP, a shared
//! secret and the public keys. Revocation, restarts and key changes must still behave.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_account::{Account, Mailer, Options};
use kochukunj_remote::ticket::TicketVerifier;
use kochukunj_signal::{Signal, sync::sync_once};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

#[derive(Default)] struct Mail(Mutex<Vec<String>>);
impl Mailer for Mail { fn send_code(&self, _: &str, c: &str) { self.0.lock().unwrap().push(c.into()); } }
type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

const TOKEN: &str = "0123456789abcdef0123456789abcdef-shared";

struct Net { acct: String, sig_http: String, sig_ws: String, signal: kochukunj_signal::App, mail: Arc<Mail>, http: reqwest::Client }

async fn serve(app: axum::Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { let _ = axum::serve(l, app).await; });
    addr.to_string()
}

/// `account` may be an existing service (a restarted Signal talks to the same one).
async fn net(existing: Option<(String, Arc<Mail>)>) -> Net {
    let http = reqwest::Client::new();
    let (acct, mail) = match existing {
        Some(x) => x,
        None => unreachable!("use net_new"),
    };
    let stale = TicketVerifier::from_jwks(&Account::open(":memory:", Arc::new(Mail::default())).unwrap().jwks()).unwrap(); // wrong keys until the first sync
    let signal = Signal::standalone(stale, TOKEN);
    let addr = serve(kochukunj_signal::router(signal.clone())).await;
    Net { acct, sig_http: format!("http://{addr}"), sig_ws: format!("ws://{addr}/signal"), signal, mail, http }
}

async fn net_new() -> Net {
    let mail = Arc::new(Mail::default());
    // Signal's address is needed by the account service, so reserve it first
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sig_addr = l.local_addr().unwrap();
    let account = Account::open_with(":memory:", mail.clone(), Options { internal_token: Some(TOKEN.into()), signal_url: Some(format!("http://{sig_addr}")), trust_proxy: false, pusher: None }).unwrap();
    let acct = format!("http://{}", serve(kochukunj_account::router(account)).await);
    let stale = TicketVerifier::from_jwks(&Account::open(":memory:", Arc::new(Mail::default())).unwrap().jwks()).unwrap();
    let signal = Signal::standalone(stale, TOKEN);
    let app = kochukunj_signal::router(signal.clone());
    tokio::spawn(async move { let _ = axum::serve(l, app).await; });
    Net { acct, sig_http: format!("http://{sig_addr}"), sig_ws: format!("ws://{sig_addr}/signal"), signal, mail, http: reqwest::Client::new() }
}

impl Net {
    async fn post(&self, path: &str, tok: Option<&str>, body: Value) -> (u16, Value) {
        let mut r = self.http.post(format!("{}{path}", self.acct)).json(&body);
        if let Some(t) = tok { r = r.bearer_auth(t); }
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }
    async fn sync(&self) -> anyhow::Result<()> { sync_once(&self.signal, &self.http, &self.acct, TOKEN).await }
    async fn join(&self, ticket: &str) -> (Ws, Value) {
        let (mut w, _) = connect_async(&self.sig_ws).await.unwrap();
        w.send(Message::Text(json!({"type": "hello", "ticket": ticket}).to_string().into())).await.unwrap();
        let first = hear(&mut w).await;
        (w, first)
    }
}

async fn hear(w: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(3), w.next()).await {
            Err(_) => return json!({"type": "timeout"}),
            Ok(Some(Ok(Message::Text(t)))) => return serde_json::from_str(&t).unwrap(),
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => return json!({"type": "closed"}),
            _ => {}
        }
    }
}

struct Fleet { host_session: String, phone_session: String, host_id: String, device_id: String }
async fn pair(n: &Net) -> Fleet {
    n.post("/v1/auth/email/start", None, json!({"email": "me@example.com"})).await;
    let code = n.mail.0.lock().unwrap().last().unwrap().clone();
    let host_session = n.post("/v1/auth/email/verify", None, json!({"email": "me@example.com", "code": code})).await.1["session"].as_str().unwrap().to_string();
    let host_id = n.post("/v1/hosts", Some(&host_session), json!({"host_pub": B64.encode([3u8; 32])})).await.1["host_id"].as_str().unwrap().to_string();
    let q = n.post("/v1/pair/code", Some(&host_session), json!({"host_id": host_id})).await.1;
    let r = n.post("/v1/pair/redeem", None, json!({"code": q["code"], "device_pub": B64.encode([4u8; 32]), "device_name": "Pixel"})).await.1;
    Fleet { host_session, phone_session: r["session"].as_str().unwrap().into(), host_id, device_id: r["device_id"].as_str().unwrap().into() }
}
async fn ticket(n: &Net, session: &str, host: &str) -> String { n.post("/v1/ticket", Some(session), json!({"host_id": host})).await.1["ticket"].as_str().unwrap().into() }

#[tokio::test]
async fn signal_refuses_tickets_until_it_has_the_account_keys() {
    let n = net_new().await;
    let f = pair(&n).await;
    let ht = ticket(&n, &f.host_session, &f.host_id).await;
    assert_eq!(n.join(&ht).await.1["code"], "bad_ticket", "keys from another service must not be accepted");
    n.sync().await.unwrap();
    assert_eq!(n.join(&ht).await.1["type"], "ready");
}

#[tokio::test]
async fn revoking_a_phone_drops_its_live_connection_at_once_without_any_message() {
    let n = net_new().await;
    let f = pair(&n).await;
    n.sync().await.unwrap();
    let (mut host, r) = n.join(&ticket(&n, &f.host_session, &f.host_id).await).await;
    assert_eq!(r["type"], "ready");
    let (mut phone, r) = n.join(&ticket(&n, &f.phone_session, &f.host_id).await).await;
    assert_eq!(r["type"], "ready");
    assert_eq!(hear(&mut host).await["state"], "joined");

    let r = n.http.delete(format!("{}/v1/devices/{}", n.acct, f.device_id)).bearer_auth(&f.host_session).send().await.unwrap();
    assert_eq!(r.status(), 204);
    // the push closes the phone's socket without it sending anything
    assert_eq!(hear(&mut phone).await["type"], "closed");
    assert_eq!(hear(&mut host).await["state"], "left");
}

#[tokio::test]
async fn a_restarted_signal_relearns_revoked_phones_from_the_account_service() {
    let n = net_new().await;
    let f = pair(&n).await;
    let phone_ticket = ticket(&n, &f.phone_session, &f.host_id).await; // still valid for five minutes
    n.http.delete(format!("{}/v1/devices/{}", n.acct, f.device_id)).bearer_auth(&f.host_session).send().await.unwrap();
    // brand new Signal with an empty list: it must pull the list and refuse the old ticket
    let fresh = net(Some((n.acct.clone(), n.mail.clone()))).await;
    let _host = {
        fresh.sync().await.unwrap();
        fresh.join(&ticket(&fresh, &f.host_session, &f.host_id).await).await
    };
    assert_eq!(fresh.join(&phone_ticket).await.1["code"], "bad_ticket");
}

#[tokio::test]
async fn the_internal_endpoint_needs_the_shared_secret() {
    let n = net_new().await;
    let url = format!("{}/internal/revoke", n.sig_http);
    let body = json!({"sub": "d1"});
    assert_eq!(n.http.post(&url).json(&body).send().await.unwrap().status(), 401);
    assert_eq!(n.http.post(&url).bearer_auth("wrong").json(&body).send().await.unwrap().status(), 401);
    assert_eq!(n.http.post(&url).bearer_auth(TOKEN).json(&json!({"sub": ""})).send().await.unwrap().status(), 400);
    assert_eq!(n.http.post(&url).bearer_auth(TOKEN).json(&body).send().await.unwrap().status(), 204);
    // sync with the wrong secret fails loudly and says why
    let e = sync_once(&n.signal, &n.http, &n.acct, "not-the-secret").await.unwrap_err().to_string();
    assert!(e.contains("shared secret"), "{e}");
    // an in-process Signal has no internal endpoint
    let shared = kochukunj_signal::Signal::new(TicketVerifier::from_jwks(&Account::open(":memory:", Arc::new(Mail::default())).unwrap().jwks()).unwrap(), Arc::new(kochukunj_signal::RevocationList::default()));
    let addr = serve(kochukunj_signal::router(shared)).await;
    assert_eq!(n.http.post(format!("http://{addr}/internal/revoke")).bearer_auth(TOKEN).json(&body).send().await.unwrap().status(), 404);
}
