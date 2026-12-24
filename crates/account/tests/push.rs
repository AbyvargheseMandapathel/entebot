//! Push notifications: who may register a token and ask for a push, which phones get it, that stale
//! tokens are forgotten, and that the FCM client talks to Google as documented (against a local fake).
use axum::{Json, Router, body::{Body, to_bytes}, extract::State, http::{HeaderMap, Request, StatusCode}, routing::post};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_account::{Account, Mailer, Options, push::{Fcm, Fut, Kind, Pusher, Sent}};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

#[derive(Default)] struct Mail(Mutex<Vec<(String, String)>>);
impl Mailer for Mail { fn send_code(&self, e: &str, c: &str) { self.0.lock().unwrap().push((e.into(), c.into())); } }

/// Records every push; tokens starting with "gone" are reported as uninstalled.
#[derive(Default, Clone)] struct Fake(Arc<Mutex<Vec<(String, Kind)>>>);
impl Pusher for Fake {
    fn send(&self, token: String, kind: Kind) -> Fut {
        self.0.lock().unwrap().push((token.clone(), kind));
        Box::pin(async move { if token.starts_with("gone") { Sent::Gone } else { Sent::Ok } })
    }
}

async fn call(app: &Router, method: &str, path: &str, token: Option<&str>, body: Value) -> (u16, Value) {
    let mut r = Request::builder().method(method).uri(path).header("content-type", "application/json");
    if let Some(t) = token { r = r.header("authorization", format!("Bearer {t}")); }
    let resp = app.clone().oneshot(r.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let st = resp.status().as_u16();
    let b = to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (st, serde_json::from_slice(&b).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&b).into())))
}

async fn sign_in(app: &Router, mail: &Mail, email: &str) -> String {
    call(app, "POST", "/v1/auth/email/start", None, json!({"email": email})).await;
    let code = mail.0.lock().unwrap().iter().rev().find(|(e, _)| e == email).unwrap().1.clone();
    call(app, "POST", "/v1/auth/email/verify", None, json!({"email": email, "code": code})).await.1["session"].as_str().unwrap().into()
}

/// A host with two phones. Returns (host session, host id, [(phone session, device id)]).
async fn setup(app: &Router, mail: &Mail, email: &str, key: u8) -> (String, String, Vec<(String, String)>) {
    let s = sign_in(app, mail, email).await;
    let host = call(app, "POST", "/v1/hosts", Some(&s), json!({"host_pub": B64.encode([key; 32])})).await.1["host_id"].as_str().unwrap().to_string();
    let mut phones = vec![];
    for i in 0..2u8 {
        let q = call(app, "POST", "/v1/pair/code", Some(&s), json!({"host_id": host})).await.1;
        let r = call(app, "POST", "/v1/pair/redeem", None, json!({"code": q["code"], "device_pub": B64.encode([key + 1 + i; 32]), "device_name": "Pixel"})).await.1;
        phones.push((r["session"].as_str().unwrap().to_string(), r["device_id"].as_str().unwrap().to_string()));
    }
    (s, host, phones)
}

async fn settle() { for _ in 0..20 { tokio::task::yield_now().await; } tokio::time::sleep(std::time::Duration::from_millis(30)).await; }

#[tokio::test]
async fn phones_register_tokens_and_the_desktop_pushes_to_its_own_phones_only() {
    let (mail, fake) = (Arc::new(Mail::default()), Fake::default());
    let app = kochukunj_account::router(Account::open_with(":memory:", mail.clone(), Options { pusher: Some(Arc::new(fake.clone())), ..Default::default() }).unwrap());
    let (host_s, host, phones) = setup(&app, &mail, "me@example.com", 10).await;
    let (other_s, other_host, other_phones) = setup(&app, &mail, "you@example.com", 40).await;

    // only a phone session may register a token
    assert_eq!(call(&app, "PUT", "/v1/push/token", Some(&host_s), json!({"token": "t"})).await.0, 403);
    assert_eq!(call(&app, "PUT", "/v1/push/token", None, json!({"token": "t"})).await.0, 401);
    assert_eq!(call(&app, "PUT", "/v1/push/token", Some(&phones[0].0), json!({"token": "x".repeat(5000)})).await.0, 400);
    assert_eq!(call(&app, "PUT", "/v1/push/token", Some(&phones[0].0), json!({"token": "tok-a"})).await.0, 204);
    assert_eq!(call(&app, "PUT", "/v1/push/token", Some(&other_phones[0].0), json!({"token": "tok-other"})).await.0, 204);
    // the second phone has no token yet: nothing is sent to it

    // a phone cannot ask for pushes, nor a desktop for another account's host
    assert_eq!(call(&app, "POST", "/v1/push", Some(&phones[0].0), json!({"host_id": host, "kind": "reply"})).await.0, 403);
    assert_eq!(call(&app, "POST", "/v1/push", Some(&host_s), json!({"host_id": other_host, "kind": "reply"})).await.0, 404);
    assert_eq!(call(&app, "POST", "/v1/push", Some(&host_s), json!({"host_id": host, "kind": "chat text"})).await.0, 400);

    let (st, r) = call(&app, "POST", "/v1/push", Some(&host_s), json!({"host_id": host, "kind": "permission"})).await;
    assert_eq!((st, r["phones"].as_u64()), (200, Some(1)));
    settle().await;
    assert_eq!(*fake.0.lock().unwrap(), vec![("tok-a".to_string(), Kind::Permission)]);
    let _ = other_s;

    // clearing the token stops pushes
    assert_eq!(call(&app, "PUT", "/v1/push/token", Some(&phones[0].0), json!({"token": null})).await.0, 204);
    assert_eq!(call(&app, "POST", "/v1/push", Some(&host_s), json!({"host_id": host, "kind": "reply"})).await.1["phones"], 0);
}

#[tokio::test]
async fn uninstalled_and_revoked_phones_get_nothing() {
    let (mail, fake) = (Arc::new(Mail::default()), Fake::default());
    let app = kochukunj_account::router(Account::open_with(":memory:", mail.clone(), Options { pusher: Some(Arc::new(fake.clone())), ..Default::default() }).unwrap());
    let (host_s, host, phones) = setup(&app, &mail, "me@example.com", 10).await;
    call(&app, "PUT", "/v1/push/token", Some(&phones[0].0), json!({"token": "gone-1"})).await;
    call(&app, "PUT", "/v1/push/token", Some(&phones[1].0), json!({"token": "tok-b"})).await;

    assert_eq!(call(&app, "POST", "/v1/push", Some(&host_s), json!({"host_id": host, "kind": "reply"})).await.1["phones"], 2);
    settle().await;
    // FCM said the first token is gone, so it is forgotten
    assert_eq!(call(&app, "POST", "/v1/push", Some(&host_s), json!({"host_id": host, "kind": "reply"})).await.1["phones"], 1);

    assert_eq!(call(&app, "DELETE", &format!("/v1/devices/{}", phones[1].1), Some(&host_s), json!(null)).await.0, 204);
    assert_eq!(call(&app, "POST", "/v1/push", Some(&host_s), json!({"host_id": host, "kind": "reply"})).await.1["phones"], 0);
}

#[tokio::test]
async fn without_a_pusher_the_desktop_is_told_push_is_off() {
    let mail = Arc::new(Mail::default());
    let app = kochukunj_account::router(Account::open(":memory:", mail.clone()).unwrap());
    let (host_s, host, phones) = setup(&app, &mail, "me@example.com", 10).await;
    assert_eq!(call(&app, "PUT", "/v1/push/token", Some(&phones[0].0), json!({"token": "t"})).await.0, 204, "phones can still register");
    assert_eq!(call(&app, "POST", "/v1/push", Some(&host_s), json!({"host_id": host, "kind": "reply"})).await.0, 404);
}

#[tokio::test]
async fn opening_an_old_database_adds_the_token_column() {
    let p = std::env::temp_dir().join(format!("kochukunj-account-push-migrate-{}", std::process::id()));
    let _ = std::fs::remove_file(&p);
    {
        let db = rusqlite::Connection::open(&p).unwrap();
        db.execute_batch("CREATE TABLE devices(id TEXT PRIMARY KEY, account_id TEXT NOT NULL, host_id TEXT NOT NULL, name TEXT NOT NULL,
            pub TEXT NOT NULL, fp TEXT NOT NULL, epoch INTEGER NOT NULL DEFAULT 0, revoked INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL);
            INSERT INTO devices VALUES('d','a','h','n','p','f',0,0,0);").unwrap();
    }
    let m: Arc<dyn Mailer> = Arc::new(Mail::default());
    Account::open(p.to_str().unwrap(), m.clone()).unwrap();
    Account::open(p.to_str().unwrap(), m).unwrap(); // and a second start leaves it alone
    let db = rusqlite::Connection::open(&p).unwrap();
    assert!(db.query_row("SELECT push_token FROM devices WHERE id='d'", [], |r| r.get::<_, Option<String>>(0)).unwrap().is_none());
}

// --- the FCM client against a local stand-in for Google ---

#[derive(Default)] struct Google { token_calls: Mutex<u32>, sends: Mutex<Vec<(String, Value)>> }

async fn google_token(State(g): State<Arc<Google>>, body: String) -> Json<Value> {
    assert!(body.starts_with("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion="), "{body}");
    let jwt = body.rsplit('=').next().unwrap();
    let claims: Value = serde_json::from_slice(&B64.decode(jwt.split('.').nth(1).unwrap()).unwrap()).unwrap();
    assert_eq!(claims["iss"], "push@test.iam.gserviceaccount.com");
    assert_eq!(claims["scope"], "https://www.googleapis.com/auth/firebase.messaging");
    let header: Value = serde_json::from_slice(&B64.decode(jwt.split('.').next().unwrap()).unwrap()).unwrap();
    assert_eq!(header["alg"], "RS256");
    *g.token_calls.lock().unwrap() += 1;
    Json(json!({"access_token": "ya29.test", "expires_in": 3599, "token_type": "Bearer"}))
}

async fn fcm_send(State(g): State<Arc<Google>>, h: HeaderMap, Json(v): Json<Value>) -> (StatusCode, Json<Value>) {
    let auth = h.get("authorization").unwrap().to_str().unwrap().to_string();
    let token = v["message"]["token"].as_str().unwrap().to_string();
    g.sends.lock().unwrap().push((auth, v));
    if token == "stale" { return (StatusCode::NOT_FOUND, Json(json!({"error": {"status": "NOT_FOUND", "details": [{"errorCode": "UNREGISTERED"}]}}))); }
    if token == "broken" { return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({}))); }
    (StatusCode::OK, Json(json!({"name": "projects/p/messages/1"})))
}

#[tokio::test]
async fn fcm_client_signs_in_once_and_sends_content_free_notifications() {
    let g = Arc::new(Google::default());
    let router = Router::new().route("/token", post(google_token)).route("/v1/projects/kochukunj-test/messages:send", post(fcm_send)).with_state(g.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, router).await.unwrap() });

    let sa = json!({"type": "service_account", "project_id": "kochukunj-test", "client_email": "push@test.iam.gserviceaccount.com",
        "private_key": include_str!("fixtures/test-only-rsa.pem"), "token_uri": format!("{base}/token")}).to_string();
    let fcm = Fcm::with_base(&sa, &base).unwrap();
    assert_eq!(fcm.send("phone-1".into(), Kind::Permission).await, Sent::Ok);
    assert_eq!(fcm.send("phone-1".into(), Kind::Reply).await, Sent::Ok);
    assert_eq!(fcm.send("stale".into(), Kind::Reply).await, Sent::Gone);
    assert_eq!(fcm.send("broken".into(), Kind::Reply).await, Sent::Failed);
    assert_eq!(*g.token_calls.lock().unwrap(), 1, "the access token is reused");

    let sends = g.sends.lock().unwrap();
    assert_eq!(sends[0].0, "Bearer ya29.test");
    let m = &sends[0].1["message"];
    assert_eq!(m["data"]["kind"], "permission");
    assert_eq!(m["android"]["notification"]["title"], "Approval needed");
    assert_eq!(m["android"]["notification"]["channel_id"], "kochukunj_alerts");
    assert_eq!(sends[1].1["message"]["android"]["notification"]["tag"], "reply");

    assert!(Fcm::from_service_account("{}").is_err());
    assert!(Fcm::from_service_account(&json!({"project_id": "p", "client_email": "e", "private_key": "nope", "token_uri": "u"}).to_string()).is_err());
}
