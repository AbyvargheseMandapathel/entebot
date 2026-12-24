//! Deployment behaviour of the account service: the key survives restarts, abuse is limited,
//! mail goes out as promised, and Signal is told when a phone is revoked.
use axum::{body::{Body, to_bytes}, http::Request};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_account::{Account, Mailer, Options, mail::ResendMailer};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

#[derive(Default)] struct Mail(Mutex<Vec<(String, String)>>);
impl Mailer for Mail { fn send_code(&self, e: &str, c: &str) { self.0.lock().unwrap().push((e.into(), c.into())); } }

async fn call(app: &axum::Router, method: &str, path: &str, token: Option<&str>, body: Value) -> (u16, Value) {
    let mut r = Request::builder().method(method).uri(path).header("content-type", "application/json");
    if let Some(t) = token { r = r.header("authorization", format!("Bearer {t}")); }
    let resp = app.clone().oneshot(r.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let st = resp.status().as_u16();
    let b = to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (st, serde_json::from_slice(&b).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&b).into())))
}

fn temp_db(tag: &str) -> String {
    let p = std::env::temp_dir().join(format!("kochukunj-account-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p.to_string_lossy().into_owned()
}

#[test]
fn signing_key_survives_a_restart_and_is_not_shared_between_databases() {
    let path = temp_db("key");
    let m: Arc<dyn Mailer> = Arc::new(Mail::default());
    let first = serde_json::to_string(&Account::open(&path, m.clone()).unwrap().jwks()).unwrap();
    let second = serde_json::to_string(&Account::open(&path, m.clone()).unwrap().jwks()).unwrap();
    assert_eq!(first, second, "same key after a restart");
    let other = serde_json::to_string(&Account::open(&temp_db("key2"), m).unwrap().jwks()).unwrap();
    assert_ne!(first, other);
    assert!(!first.contains("\"k1\""), "the key id comes from the key, not a constant");
}

#[tokio::test]
async fn sign_in_codes_are_rate_limited_per_address_and_per_email() {
    let mail = Arc::new(Mail::default());
    let app = kochukunj_account::router(Account::open(":memory:", mail.clone()).unwrap());
    for i in 0..3 { assert_eq!(call(&app, "POST", "/v1/auth/email/start", None, json!({"email": "a@example.com"})).await.0, 204, "attempt {i}"); }
    let (st, m) = call(&app, "POST", "/v1/auth/email/start", None, json!({"email": "A@Example.com"})).await;
    assert_eq!(st, 429, "case does not dodge the limit");
    assert!(m.as_str().unwrap().contains("Try again"));
    assert_eq!(mail.0.lock().unwrap().len(), 3, "no fourth email was sent");
    assert_eq!(call(&app, "POST", "/v1/auth/email/start", None, json!({"email": "b@example.com"})).await.0, 204, "other addresses are unaffected");
    // one client address sending to many addresses is limited too
    for i in 0..18 { call(&app, "POST", "/v1/auth/email/start", None, json!({"email": format!("u{i}@example.com")})).await; }
    assert_eq!(call(&app, "POST", "/v1/auth/email/start", None, json!({"email": "late@example.com"})).await.0, 429);
}

#[tokio::test]
async fn forwarded_for_is_ignored_unless_a_proxy_is_trusted() {
    let spoof = |ip: &str| Request::builder().method("POST").uri("/v1/auth/email/start").header("content-type", "application/json").header("x-forwarded-for", format!("1.2.3.4, {ip}"))
        .body(Body::from(json!({"email": format!("{ip}@example.com")}).to_string())).unwrap();
    // not trusted: every request counts against the same (unknown) client, so rotating the header does not help
    let app = kochukunj_account::router(Account::open(":memory:", Arc::new(Mail::default())).unwrap());
    let mut blocked = 0;
    for i in 0..25 { if app.clone().oneshot(spoof(&format!("9.9.9.{i}"))).await.unwrap().status() == 429 { blocked += 1; } }
    assert!(blocked >= 5, "header rotation must not dodge the limit, blocked {blocked}");
    // trusted proxy: the last entry (added by the proxy) identifies the client
    let app = kochukunj_account::router(Account::open_with(":memory:", Arc::new(Mail::default()), Options { trust_proxy: true, ..Default::default() }).unwrap());
    let mut blocked = 0;
    for i in 0..25 { if app.clone().oneshot(spoof(&format!("9.9.9.{i}"))).await.unwrap().status() == 429 { blocked += 1; } }
    assert_eq!(blocked, 0, "different clients behind the proxy are limited separately");
}

async fn sign_in(app: &axum::Router, mail: &Mail, email: &str) -> String {
    call(app, "POST", "/v1/auth/email/start", None, json!({"email": email})).await;
    let code = mail.0.lock().unwrap().iter().rev().find(|(e, _)| e == email).unwrap().1.clone();
    call(app, "POST", "/v1/auth/email/verify", None, json!({"email": email, "code": code})).await.1["session"].as_str().unwrap().into()
}

/// Sign in, register a host, pair one phone; returns (host session, device id).
async fn pair_one(app: &axum::Router, mail: &Mail) -> (String, String) {
    let s = sign_in(app, mail, "me@example.com").await;
    let host = call(app, "POST", "/v1/hosts", Some(&s), json!({"host_pub": B64.encode([7u8; 32])})).await.1;
    let q = call(app, "POST", "/v1/pair/code", Some(&s), json!({"host_id": host["host_id"]})).await.1;
    let r = call(app, "POST", "/v1/pair/redeem", None, json!({"code": q["code"], "device_pub": B64.encode([8u8; 32]), "device_name": "Pixel"})).await.1;
    (s, r["device_id"].as_str().unwrap().into())
}

#[tokio::test]
async fn internal_revoked_list_needs_the_shared_secret() {
    let token = "x".repeat(40);
    let mail = Arc::new(Mail::default());
    let app = kochukunj_account::router(Account::open_with(":memory:", mail.clone(), Options { internal_token: Some(token.clone()), ..Default::default() }).unwrap());
    assert_eq!(call(&app, "GET", "/internal/revoked", None, json!(null)).await.0, 401);
    assert_eq!(call(&app, "GET", "/internal/revoked", Some("wrong"), json!(null)).await.0, 401);
    let (s, dev) = pair_one(&app, &mail).await;
    assert_eq!(call(&app, "GET", "/internal/revoked", Some(&token), json!(null)).await.1["revoked"], json!([]));
    assert_eq!(call(&app, "DELETE", &format!("/v1/devices/{dev}"), Some(&s), json!(null)).await.0, 204);
    assert_eq!(call(&app, "GET", "/internal/revoked", Some(&token), json!(null)).await.1["revoked"], json!([dev]));
    // the user's own session is not enough
    assert_eq!(call(&app, "GET", "/internal/revoked", Some(&s), json!(null)).await.0, 401);
    // with no secret configured the endpoint does not exist
    let open = kochukunj_account::router(Account::open(":memory:", Arc::new(Mail::default())).unwrap());
    assert_eq!(call(&open, "GET", "/internal/revoked", Some(&token), json!(null)).await.0, 404);
}

/// A one-shot HTTP server that records the request and answers 200.
async fn capture() -> (String, tokio::sync::oneshot::Receiver<String>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = s.read(&mut chunk).await.unwrap();
            buf.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&buf).to_string();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                if body.len() >= len { break; }
            }
            if n == 0 { break; }
        }
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}").await;
        let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
    });
    (url, rx)
}

#[tokio::test]
async fn the_mail_request_carries_the_code_and_the_key() {
    let (url, got) = capture().await;
    ResendMailer::with_base(&url, "re_test_key", "KochuKunj <login@example.com>").send_code("me@example.com", "123456");
    let req = tokio::time::timeout(std::time::Duration::from_secs(5), got).await.unwrap().unwrap();
    assert!(req.starts_with("POST /emails "), "{req}");
    assert!(req.to_ascii_lowercase().contains("authorization: bearer re_test_key"));
    let body: Value = serde_json::from_str(req.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["to"], json!(["me@example.com"]));
    assert_eq!(body["from"], "KochuKunj <login@example.com>");
    assert!(body["text"].as_str().unwrap().contains("123456"));
}

#[tokio::test]
async fn revoking_a_phone_tells_signal_with_the_shared_secret() {
    let (url, got) = capture().await;
    let token = "t".repeat(40);
    let mail = Arc::new(Mail::default());
    let app = kochukunj_account::router(Account::open_with(":memory:", mail.clone(), Options { internal_token: Some(token.clone()), signal_url: Some(url), trust_proxy: false, pusher: None }).unwrap());
    let (s, dev) = pair_one(&app, &mail).await;
    call(&app, "DELETE", &format!("/v1/devices/{dev}"), Some(&s), json!(null)).await;
    let req = tokio::time::timeout(std::time::Duration::from_secs(5), got).await.unwrap().unwrap();
    assert!(req.starts_with("POST /internal/revoke "), "{req}");
    assert!(req.to_ascii_lowercase().contains(&format!("authorization: bearer {token}")));
    assert_eq!(serde_json::from_str::<Value>(req.split_once("\r\n\r\n").unwrap().1).unwrap()["sub"], dev.as_str());
}
