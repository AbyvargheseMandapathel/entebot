//! The desktop's phone-access routes against the real account service and Signal.
use axum::{body::{Body, to_bytes}, http::Request};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_account::{Account, Mailer};
use kochukunj_remote::{identity::Identity, ticket::TicketVerifier};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

#[derive(Default)] struct Mail(Mutex<Vec<String>>);
impl Mailer for Mail { fn send_code(&self, _: &str, c: &str) { self.0.lock().unwrap().push(c.into()); } }

struct T { app: axum::Router, rt: kochukunj_server::App, mail: Arc<Mail>, acct: String, sig: String }

async fn setup() -> T {
    let mail = Arc::new(Mail::default());
    let account = Account::open(":memory:", mail.clone()).unwrap();
    let signal = kochukunj_signal::Signal::new(TicketVerifier::from_jwks(&account.jwks()).unwrap(), account.clone());
    let (a, s) = (tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(), tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    let (acct, sig) = (format!("http://{}", a.local_addr().unwrap()), format!("ws://{}/signal", s.local_addr().unwrap()));
    let acc2 = account.clone();
    tokio::spawn(async move { let _ = axum::serve(a, kochukunj_account::router(acc2)).await; });
    tokio::spawn(async move { let _ = axum::serve(s, kochukunj_signal::router(signal)).await; });
    // KOCHUKUNJ_MASTER_KEY is not set: an in-memory store uses a built-in master secret, so the vault works
    let rt = kochukunj_server::open_runtime(std::path::Path::new(":memory:")).unwrap();
    let (app, remote) = kochukunj_server::router_and_remote(rt.clone(), None);
    remote.start();
    T { app, rt, mail, acct, sig }
}

impl T {
    async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let req = Request::builder().method(method).uri(path).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
        let r = self.app.clone().oneshot(req).await.unwrap();
        let st = r.status().as_u16();
        let b = to_bytes(r.into_body(), 1 << 20).await.unwrap();
        (st, serde_json::from_slice(&b).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&b).into())))
    }
    async fn sign_in(&self) {
        let (st, _) = self.call("POST", "/api/remote/signin/start", json!({"email": "me@example.com", "account_url": self.acct, "signal_url": self.sig})).await;
        assert_eq!(st, 204);
        let code = self.mail.0.lock().unwrap().last().unwrap().clone();
        let (st, v) = self.call("POST", "/api/remote/signin/verify", json!({"email": "me@example.com", "code": code})).await;
        assert_eq!(st, 204, "{v}");
    }
    async fn wait_online(&self) {
        for _ in 0..100 {
            let (_, s) = self.call("GET", "/api/remote/status", json!(null)).await;
            if s["link"]["state"] == "online" { return; }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("never came online: {:?}", self.call("GET", "/api/remote/status", json!(null)).await.1);
    }
}

#[tokio::test]
async fn sign_in_pair_list_revoke_sign_out() {
    let t = setup().await;
    let (_, s) = t.call("GET", "/api/remote/status", json!(null)).await;
    assert_eq!((s["signed_in"].as_bool(), s["configured"].as_bool()), (Some(false), Some(false)));

    t.sign_in().await;
    t.wait_online().await;
    let (_, s) = t.call("GET", "/api/remote/status", json!(null)).await;
    assert_eq!((s["signed_in"].as_bool(), s["email"].as_str()), (Some(true), Some("me@example.com")));

    // the QR
    let (st, p) = t.call("POST", "/api/remote/pair", json!({})).await;
    assert_eq!(st, 200, "{p}");
    let url = p["url"].as_str().unwrap();
    assert!(url.starts_with("kochukunj://pair?"));
    assert!(p["svg"].as_str().unwrap().contains("<svg"));

    // a phone redeems it
    let q: std::collections::HashMap<String, String> = url.strip_prefix("kochukunj://pair?").unwrap().split('&').map(|kv| { let (k, v) = kv.split_once('=').unwrap(); (k.into(), v.replace("%3A", ":").replace("%2F", "/")) }).collect();
    let r = reqwest::Client::new().post(format!("{}/v1/pair/redeem", q["a"])).json(&json!({"code": q["c"], "device_pub": B64.encode(Identity::generate().public_bytes()), "device_name": "Pixel 9"})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let dev_id = r.json::<Value>().await.unwrap()["device_id"].as_str().unwrap().to_string();

    let (_, d) = t.call("GET", "/api/remote/devices", json!(null)).await;
    assert_eq!(d.as_array().unwrap().len(), 1);
    assert_eq!(d[0]["name"], "Pixel 9");

    assert_eq!(t.call("DELETE", &format!("/api/remote/devices/{dev_id}"), json!(null)).await.0, 204);
    assert_eq!(t.call("GET", "/api/remote/devices", json!(null)).await.1.as_array().unwrap().len(), 0);
    assert_eq!(t.call("DELETE", "/api/remote/devices/../x", json!(null)).await.0, 404, "path tricks never reach the handler");
    assert_eq!(t.call("DELETE", "/api/remote/devices/a%20b", json!(null)).await.0, 400);

    let audit = t.rt.broker.audit_log().0;
    let kinds: Vec<String> = audit.iter().map(|e| format!("{e:?}")).collect();
    for k in ["remote_signin", "phone_pairing_started", "phone_revoked"] { assert!(kinds.iter().any(|e| e.contains(k)), "audit is missing {k}"); }

    // secrets are in the vault and are not listed with the user's own
    assert!(t.rt.store.get_internal("remote.session").is_some());
    assert!(t.rt.store.vault_names().is_empty());

    assert_eq!(t.call("POST", "/api/remote/signout", json!({})).await.0, 204);
    let (_, s) = t.call("GET", "/api/remote/status", json!(null)).await;
    assert_eq!(s["signed_in"], false);
    assert!(t.rt.store.get_internal("remote.session").is_none() && t.rt.store.get_internal("remote.identity").is_none());
    assert_eq!(t.call("POST", "/api/remote/pair", json!({})).await.0, 409, "signed out");
}

#[tokio::test]
async fn bad_input_is_refused_with_clear_messages() {
    let t = setup().await;
    let (st, m) = t.call("POST", "/api/remote/signin/start", json!({"email": "me@example.com"})).await;
    assert_eq!(st, 400);
    assert!(m.as_str().unwrap().contains("addresses"));
    assert_eq!(t.call("POST", "/api/remote/signin/start", json!({"email": "x@y.z", "account_url": "ftp://nope", "signal_url": "ws://x"})).await.0, 400);
    assert_eq!(t.call("POST", "/api/remote/signin/start", json!({"email": "x@y.z", "account_url": t.acct, "signal_url": "http://not-a-websocket"})).await.0, 400);
    assert_eq!(t.call("POST", "/api/remote/signin/start", json!({"email": "no-at-sign", "account_url": t.acct, "signal_url": t.sig})).await.0, 400);
    t.call("POST", "/api/remote/signin/start", json!({"email": "me@example.com", "account_url": t.acct, "signal_url": t.sig})).await;
    let (st, m) = t.call("POST", "/api/remote/signin/verify", json!({"email": "me@example.com", "code": "000000"})).await;
    assert_eq!(st, 401);
    assert!(m.as_str().unwrap().contains("wrong"));
    assert_eq!(t.call("POST", "/api/remote/pair", json!({})).await.0, 409);
}

#[tokio::test]
async fn signing_in_again_keeps_the_same_host_so_paired_phones_survive() {
    let t = setup().await;
    t.sign_in().await;
    let first = t.rt.store.setting("remote.host_id").unwrap();
    t.sign_in().await;
    assert_eq!(t.rt.store.setting("remote.host_id").unwrap(), first);
}

/// A hosted server has nobody to type a code: it signs in with the claim the hosting service gave it.
#[tokio::test]
async fn a_hosted_server_signs_itself_in_with_its_claim() {
    let token = "h".repeat(40);
    let mail = Arc::new(Mail::default());
    let account = Account::open_with(":memory:", mail.clone(), kochukunj_account::Options { hosting_token: Some(token.clone()), ..Default::default() }).unwrap();
    let signal = kochukunj_signal::Signal::new(TicketVerifier::from_jwks(&account.jwks()).unwrap(), account.clone());
    let (a, s) = (tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(), tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    let (acct, sig) = (format!("http://{}", a.local_addr().unwrap()), format!("ws://{}/signal", s.local_addr().unwrap()));
    tokio::spawn(async move { let _ = axum::serve(a, kochukunj_account::router(account)).await; });
    tokio::spawn(async move { let _ = axum::serve(s, kochukunj_signal::router(signal)).await; });
    let rt = kochukunj_server::open_runtime(std::path::Path::new(":memory:")).unwrap();
    let (app, remote) = kochukunj_server::router_and_remote(rt.clone(), None);
    let t = T { app, rt, mail, acct: acct.clone(), sig: sig.clone() };
    t.rt.store.set_setting("remote.account_url", &acct).unwrap();
    t.rt.store.set_setting("remote.signal_url", &sig).unwrap();

    remote.claim("not a claim").await;
    assert_eq!(t.call("GET", "/api/remote/activity", json!(null)).await.1["signed_in"], false);

    // the account exists because the customer signed in on the hosting page
    let http = reqwest::Client::new();
    let post = |path: &str, bearer: &str, b: Value| http.post(format!("{acct}{path}")).bearer_auth(bearer).json(&b).send();
    post("/v1/auth/email/start", "", json!({"email": "me@example.com"})).await.unwrap();
    let code = t.mail.0.lock().unwrap().last().unwrap().clone();
    let me = post("/v1/auth/email/verify", "", json!({"email": "me@example.com", "code": code})).await.unwrap().json::<Value>().await.unwrap()["session"].as_str().unwrap().to_string();
    let who: Value = post("/internal/hosting/whoami", &token, json!({"session": me})).await.unwrap().json().await.unwrap();
    let c: Value = post("/internal/hosting/claim", &token, json!({"account_id": who["account_id"]})).await.unwrap().json().await.unwrap();

    remote.claim(c["claim"].as_str().unwrap()).await;
    t.wait_online().await;
    let (_, s) = t.call("GET", "/api/remote/status", json!(null)).await;
    assert_eq!((s["signed_in"].as_bool(), s["email"].as_str()), (Some(true), Some("me@example.com")));
    assert_eq!(t.rt.store.setting("remote.host_id").as_deref(), c["host_id"].as_str(), "the id the hosting service already knows");
    let (_, a) = t.call("GET", "/api/remote/activity", json!(null)).await;
    assert_eq!((a["signed_in"].as_bool(), a["busy"].as_bool(), a["next_run"].is_null()), (Some(true), Some(false), true), "{a}");
    // its session is enough for everything the server does itself
    assert_eq!(t.call("POST", "/api/remote/pair", json!({})).await.0, 200);
    assert_eq!(t.call("GET", "/api/remote/devices", json!(null)).await.0, 200);
}
