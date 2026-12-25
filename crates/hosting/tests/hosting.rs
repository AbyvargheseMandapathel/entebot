//! The whole service against the real account service, a pretend Stripe and pretend containers.
use axum::{Json, Router, body::{Body, to_bytes}, extract::{Path, State}, http::{Request, StatusCode}, routing::{get, post}};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_account::{Account, Mailer, Options};
use kochukunj_hosting::{Config, Hosting, Plan, backup::{Backups, Kind, Snapshot}, docker::{Activity, Containers, Fut, Seen}, now, plans, store::{Server, Store}, stripe::{Stripe, sign}};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Arc, Mutex}, time::Duration};
use tower::ServiceExt;

const TOKEN: &str = "hosting-secret-hosting-secret-hosting-secret";
const WHSEC: &str = "whsec_test";

#[derive(Default)] struct Mail(Mutex<Vec<(String, String)>>);
impl Mailer for Mail { fn send_code(&self, e: &str, c: &str) { self.0.lock().unwrap().push((e.into(), c.into())); } }

/// Containers that exist only in memory, and a log of what was asked.
#[derive(Default)]
struct Boxes { up: Mutex<HashMap<String, (Seen, String, Option<String>)>>, data: Mutex<Vec<String>>, says: Mutex<Activity>, silent: Mutex<bool>, open_network: Mutex<bool>, log: Mutex<Vec<String>> }
impl Boxes {
    fn note(&self, s: String) { self.log.lock().unwrap().push(s); }
    fn count(&self, what: &str) -> usize { self.log.lock().unwrap().iter().filter(|l| l.starts_with(what)).count() }
    fn claim(&self, id: &str) -> Option<String> { self.up.lock().unwrap().get(id).and_then(|c| c.2.clone()) }
    fn say(&self, f: impl FnOnce(&mut Activity)) { f(&mut self.says.lock().unwrap()) }
    fn running(&self, id: &str) -> bool { self.up.lock().unwrap().get(id).is_some_and(|c| c.0 == Seen::Running) }
}
impl Containers for Boxes {
    fn seen<'a>(&'a self, id: &'a str) -> Fut<'a, Seen> { Box::pin(async move { Ok(self.up.lock().unwrap().get(id).map(|c| c.0).unwrap_or(Seen::Missing)) }) }
    fn run<'a>(&'a self, id: &'a str, p: &'a Plan, claim: Option<&'a str>) -> Fut<'a, ()> { Box::pin(async move {
        self.note(format!("run {id} {}", p.id));
        self.up.lock().unwrap().insert(id.into(), (Seen::Running, p.id.clone(), claim.map(String::from)));
        if !self.data.lock().unwrap().iter().any(|d| d == id) { self.data.lock().unwrap().push(id.into()); }
        Ok(())
    }) }
    fn stop<'a>(&'a self, id: &'a str) -> Fut<'a, ()> { Box::pin(async move { self.note(format!("stop {id}")); self.up.lock().unwrap().remove(id); Ok(()) }) }
    fn pause<'a>(&'a self, id: &'a str, on: bool) -> Fut<'a, ()> { Box::pin(async move { self.note(format!("{} {id}", if on { "pause" } else { "unpause" })); Ok(()) }) }
    fn destroy<'a>(&'a self, id: &'a str) -> Fut<'a, ()> { Box::pin(async move { self.note(format!("destroy {id}")); self.up.lock().unwrap().remove(id); self.data.lock().unwrap().retain(|d| d != id); Ok(()) }) }
    fn resize<'a>(&'a self, id: &'a str, p: &'a Plan) -> Fut<'a, ()> { Box::pin(async move { self.note(format!("resize {id} {}", p.id)); Ok(()) }) }
    fn activity<'a>(&'a self, _: &'a str) -> Fut<'a, Activity> { Box::pin(async move { if *self.silent.lock().unwrap() { anyhow::bail!("silent") } Ok(self.says.lock().unwrap().clone()) }) }
    fn set_key<'a>(&'a self, id: &'a str, p: &'a str, k: &'a str) -> Fut<'a, String> { Box::pin(async move { self.note(format!("key {id} {p} {k}")); Ok(String::new()) }) }
    fn check_network(&self) -> Fut<'_, ()> { Box::pin(async move { if *self.open_network.lock().unwrap() { anyhow::bail!("the firewall is not in place") } Ok(()) }) }
}

/// Backups held in memory. What was asked goes into the containers' log, so that the order can be checked.
struct Copies { boxes: Arc<Boxes>, all: Mutex<Vec<Snapshot>>, db: Mutex<Vec<u8>>, broken: Mutex<bool> }
impl Copies {
    fn add(&self, server: &str, tag: &str) { let mut a = self.all.lock().unwrap(); let n = a.len(); a.push(Snapshot { id: format!("{n:08}ffff"), time: format!("{n:04}"), server: server.into(), tags: vec![tag.into()] }); }
    fn ok(&self) -> anyhow::Result<()> { if *self.broken.lock().unwrap() { anyhow::bail!("unreachable") } Ok(()) }
}
impl Backups for Copies {
    fn init(&self) -> Fut<'_, ()> { Box::pin(async { Ok(()) }) }
    fn save<'a>(&'a self, id: &'a str, _: &'a Plan, kind: Kind) -> Fut<'a, bool> { Box::pin(async move {
        self.boxes.note(format!("save {kind:?} {id}")); self.ok()?;
        if !self.boxes.data.lock().unwrap().iter().any(|d| d == id) { return Ok(false); }
        self.add(id, match kind { Kind::Warm => "warm", Kind::Whole => "whole", Kind::BeforeRestore => "before-restore" });
        Ok(true)
    }) }
    fn list(&self) -> Fut<'_, Vec<Snapshot>> { Box::pin(async move { Ok(self.all.lock().unwrap().clone()) }) }
    fn restore<'a>(&'a self, id: &'a str, _: &'a Plan, snapshot: &'a str) -> Fut<'a, ()> { Box::pin(async move { self.boxes.note(format!("restore {id} {snapshot}")); self.ok() }) }
    fn save_db(&self, file: Vec<u8>) -> Fut<'_, ()> { Box::pin(async move { *self.db.lock().unwrap() = file; self.add("hosting", "whole"); Ok(()) }) }
    fn load_db<'a>(&'a self, _: &'a str) -> Fut<'a, Vec<u8>> { Box::pin(async move { Ok(self.db.lock().unwrap().clone()) }) }
    fn tidy<'a>(&'a self, erase: &'a [String]) -> Fut<'a, ()> { Box::pin(async move { self.all.lock().unwrap().retain(|s| !erase.contains(&s.server)); Ok(()) }) }
    fn clean(&self) -> Fut<'_, ()> { Box::pin(async { Ok(()) }) }
}

/// Just enough Stripe: checkouts and subscriptions held in memory.
#[derive(Default)] struct Fake { subs: HashMap<String, Value>, checkouts: HashMap<String, Value>, n: usize }
type F = Arc<Mutex<Fake>>;
fn form(b: &str) -> HashMap<String, String> {
    let dec = |s: &str| { let b = s.as_bytes(); let (mut o, mut i) = (vec![], 0); while i < b.len() { if b[i] == b'%' { o.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap()); i += 3; } else { o.push(b[i]); i += 1; } } String::from_utf8(o).unwrap() };
    b.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (dec(k), dec(v))).collect()
}
fn found(v: Option<&Value>) -> (StatusCode, Json<Value>) { match v { Some(v) => (StatusCode::OK, Json(v.clone())), None => (StatusCode::NOT_FOUND, Json(json!({}))) } }
fn stripe_router(f: F) -> Router {
    Router::new()
        .route("/v1/checkout/sessions", post(|State(f): State<F>, b: String| async move {
            let mut s = f.lock().unwrap(); s.n += 1; let id = format!("cs_{}", s.n);
            let v = json!({"id": id, "url": format!("https://pay.example/{id}"), "status": "open", "subscription": null, "form": form(&b)});
            s.checkouts.insert(id, v.clone()); Json(v)
        }))
        .route("/v1/checkout/sessions/{id}", get(|State(f): State<F>, Path(id): Path<String>| async move { found(f.lock().unwrap().checkouts.get(&id)) }))
        .route("/v1/checkout/sessions/{id}/expire", post(|State(f): State<F>, Path(id): Path<String>| async move { let mut s = f.lock().unwrap(); let c = s.checkouts.get_mut(&id).unwrap(); c["status"] = json!("expired"); Json(c.clone()) }))
        .route("/v1/subscriptions/{id}", get(|State(f): State<F>, Path(id): Path<String>| async move { found(f.lock().unwrap().subs.get(&id)) })
            .delete(|State(f): State<F>, Path(id): Path<String>| async move { let mut s = f.lock().unwrap(); let c = s.subs.get_mut(&id).unwrap(); c["status"] = json!("canceled"); Json(c.clone()) }))
        .with_state(f)
}

struct T { copies: Arc<Copies>, h: Arc<Hosting>, app: Router, account: Router, acct_url: String, boxes: Arc<Boxes>, stripe: F, mail: Arc<Mail> }

async fn call(app: &Router, method: &str, path: &str, token: Option<&str>, body: Value) -> (u16, Value) {
    let mut r = Request::builder().method(method).uri(path).header("content-type", "application/json");
    if let Some(t) = token { r = r.header("authorization", format!("Bearer {t}")); }
    let resp = app.clone().oneshot(r.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let st = resp.status().as_u16();
    let b = to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (st, serde_json::from_slice(&b).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&b).into())))
}

async fn setup() -> T { setup_with(true).await }
async fn setup_with(payments: bool) -> T {
    let (hl, al, sl) = (tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(), tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(), tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    let u = |l: &tokio::net::TcpListener| format!("http://{}", l.local_addr().unwrap());
    let (hosting_url, acct_url, stripe_url) = (u(&hl), u(&al), u(&sl));
    let mail = Arc::new(Mail::default());
    let account = kochukunj_account::router(Account::open_with(":memory:", mail.clone(), Options { hosting_token: Some(TOKEN.into()), hosting_url: Some(hosting_url.clone()), web_origin: Some("https://cloud.example.com".into()), ..Default::default() }).unwrap());
    let stripe: F = Default::default();
    let boxes = Arc::new(Boxes::default());
    let copies = Arc::new(Copies { boxes: boxes.clone(), all: Default::default(), db: Default::default(), broken: Default::default() });
    let p = |id: &str, mem: u64| json!({"id": id, "name": id, "price": format!("price_{id}"), "price_label": "x", "cpus": 1, "memory_mb": mem, "disk_gb": 10});
    let cfg = Config { plans: plans(&json!([p("small", 2048), p("big", 4096)]).to_string()).unwrap(), public_url: "https://cloud.example.com".into(), account_url: acct_url.clone(), signal_url: "wss://signal.example.com/signal".into(),
        account_internal_url: acct_url.clone(), token: TOKEN.into(), capacity_mb: 8192, contact: Some("mailto:hi@example.com".into()), max_per_account: 3, idle: 900, keep: 14 * 86400, backup_hour: 3 };
    let h = Hosting::new(cfg, Store::open(":memory:").unwrap(), boxes.clone(), if payments { Stripe::with_base(&stripe_url, "sk", WHSEC) } else { Stripe::off() }, Some(copies.clone()));
    let app = kochukunj_hosting::router(h.clone());
    let (a2, h2, s2) = (account.clone(), app.clone(), stripe_router(stripe.clone()));
    tokio::spawn(async move { axum::serve(al, a2).await.unwrap() });
    tokio::spawn(async move { axum::serve(hl, h2).await.unwrap() });
    tokio::spawn(async move { axum::serve(sl, s2).await.unwrap() });
    T { copies, h, app, account, acct_url, boxes, stripe, mail }
}

impl T {
    async fn sign_in(&self, email: &str) -> String {
        call(&self.account, "POST", "/v1/auth/email/start", None, json!({"email": email})).await;
        let code = self.mail.0.lock().unwrap().iter().rev().find(|(e, _)| e == email).unwrap().1.clone();
        call(&self.account, "POST", "/v1/auth/email/verify", None, json!({"email": email, "code": code})).await.1["session"].as_str().unwrap().into()
    }
    fn server(&self, id: &str) -> Server { self.h.db.get(id).unwrap().expect("server") }
    /// Webhooks and wake-ups act in the background; wait for what they should cause.
    async fn until(&self, what: &str, f: impl Fn() -> bool) {
        for _ in 0..200 { if f() { return; } tokio::time::sleep(Duration::from_millis(20)).await; }
        panic!("never happened: {what}; {:?}", self.boxes.log.lock().unwrap());
    }
    async fn hook(&self, kind: &str, object: Value) -> u16 {
        let body = json!({"type": kind, "data": {"object": object}}).to_string();
        let r = Request::builder().method("POST").uri("/stripe/webhook").header("stripe-signature", sign(WHSEC, body.as_bytes(), now())).body(Body::from(body)).unwrap();
        self.app.clone().oneshot(r).await.unwrap().status().as_u16()
    }
    async fn sub(&self, id: &str, status: &str) -> u16 {
        self.stripe.lock().unwrap().subs.get_mut(id).unwrap()["status"] = json!(status);
        self.hook("customer.subscription.updated", json!({"id": id, "status": "whatever the event says"})).await
    }
    /// The customer pays on Stripe's page.
    async fn pay(&self, server: &str, sub: &str, price: &str) {
        {
            let mut s = self.stripe.lock().unwrap();
            let ck = self.server(server).checkout;
            let c = s.checkouts.get_mut(&ck).unwrap();
            assert_eq!(c["status"], "open");
            assert_eq!(c["form"]["subscription_data[metadata][server_id]"], server);
            c["status"] = json!("complete"); c["subscription"] = json!(sub);
            s.subs.insert(sub.into(), json!({"id": sub, "status": "active", "customer": "cus_1", "items": {"data": [{"price": {"id": price}}]}, "metadata": {"app": "kochukunj-hosting", "server_id": server}, "cancel_at_period_end": false, "current_period_end": now() + 86400}));
        }
        assert_eq!(self.hook("checkout.session.completed", json!({"id": "cs", "subscription": sub})).await, 200);
    }
    /// Buy, pay, and let the new container sign in the way `kochukunj serve` does. Returns the server and its session.
    async fn bought(&self, who: &str, sub: &str) -> (String, String) {
        let (st, v) = call(&self.app, "POST", "/v1/servers", Some(who), json!({"name": "Mine", "plan": "small"})).await;
        assert_eq!(st, 200, "{v}");
        let id = v["id"].as_str().unwrap().to_string();
        self.pay(&id, sub, "price_small").await;
        self.until("the container starts", || self.boxes.running(&id)).await;
        let (st, r) = call(&self.account, "POST", "/v1/hosts/claim", None, json!({"claim": self.boxes.claim(&id).expect("a claim"), "host_pub": B64.encode(key(&id))})).await;
        assert_eq!(st, 200, "{r}");
        self.boxes.say(|a| a.signed_in = true);
        self.h.step(&id, true).await;
        assert_eq!(self.server(&id).state, "running");
        (id, r["session"].as_str().unwrap().into())
    }
    fn idle_for(&self, id: &str, secs: i64) { self.h.db.exec("UPDATE servers SET last_active=?2 WHERE id=?1", (id, now() - secs)).unwrap(); }
    async fn phone(&self, who: &str, id: &str) -> String {
        let (st, p) = call(&self.app, "POST", &format!("/v1/servers/{id}/pair"), Some(who), json!({})).await;
        assert_eq!(st, 200, "{p}");
        assert!(p["svg"].as_str().unwrap().contains("<svg"));
        let code = p["url"].as_str().unwrap().split("&c=").nth(1).unwrap().split('&').next().unwrap().to_string();
        let mut k = key(id); k[31] ^= 1;
        call(&self.account, "POST", "/v1/pair/redeem", None, json!({"code": code, "device_pub": B64.encode(k), "device_name": "Pixel"})).await.1["session"].as_str().unwrap().into()
    }
}
fn key(id: &str) -> [u8; 32] { let mut k = [0u8; 32]; k[..16].copy_from_slice(id.as_bytes()); k }

#[tokio::test]
async fn nothing_runs_before_payment_and_then_it_signs_itself_in() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (_, v) = call(&t.app, "POST", "/v1/servers", Some(&me), json!({"name": "Mine", "plan": "small"})).await;
    let id = v["id"].as_str().unwrap();
    assert!(v["url"].as_str().unwrap().starts_with("https://pay.example/"));
    t.h.tick().await;
    assert_eq!(t.boxes.count("run"), 0);
    assert_eq!(call(&t.app, "POST", &format!("/v1/servers/{id}/wake"), Some(&me), json!({})).await.0, 402, "asking nicely is not paying");
    // a forged webhook changes nothing
    let r = Request::builder().method("POST").uri("/stripe/webhook").header("stripe-signature", "t=1,v1=00").body(Body::from("{}")).unwrap();
    assert_eq!(t.app.clone().oneshot(r).await.unwrap().status(), 400);

    // choosing again closes the first payment page, so nobody pays twice
    let (_, v2) = call(&t.app, "POST", "/v1/servers", Some(&me), json!({"name": "Mine", "plan": "big"})).await;
    assert!(t.h.db.get(id).unwrap().is_none());
    assert_eq!(t.stripe.lock().unwrap().checkouts["cs_1"]["status"], "expired");
    t.pay(v2["id"].as_str().unwrap(), "sub_1", "price_big").await;
    let id = v2["id"].as_str().unwrap();
    t.until("it starts", || t.boxes.running(id)).await;
    assert_eq!(t.boxes.count(&format!("run {id} big")), 1);
    assert_eq!(call(&t.app, "POST", &format!("/v1/servers/{id}/pair"), Some(&me), json!({})).await.0, 409, "not signed in yet");
}

#[tokio::test]
async fn a_hosted_session_reaches_only_its_own_server() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, box_session) = t.bought(&me, "sub_1").await;
    let host = t.server(&id).host_id;
    let own_pc = call(&t.account, "POST", "/v1/hosts", Some(&me), json!({"host_pub": B64.encode([9u8; 32])})).await.1["host_id"].clone();
    assert_eq!(call(&t.account, "POST", "/v1/ticket", Some(&box_session), json!({"host_id": host})).await.0, 200);
    assert_eq!(call(&t.account, "POST", "/v1/ticket", Some(&box_session), json!({"host_id": own_pc})).await.0, 404, "not the owner's PC");
    assert_eq!(call(&t.account, "POST", "/v1/pair/code", Some(&box_session), json!({"host_id": own_pc})).await.0, 404);
    assert_eq!(call(&t.account, "GET", &format!("/v1/devices?host_id={}", own_pc.as_str().unwrap()), Some(&box_session), json!(null)).await.0, 404);
    assert_eq!(call(&t.account, "POST", "/v1/hosts", Some(&box_session), json!({"host_pub": B64.encode([8u8; 32])})).await.0, 403);
    assert_eq!(call(&t.app, "GET", "/v1/servers", Some(&box_session), json!(null)).await.0, 401, "nor the customer's page");
    // the claim works once
    let claim = t.boxes.claim(&id).unwrap();
    assert_eq!(call(&t.account, "POST", "/v1/hosts/claim", None, json!({"claim": claim, "host_pub": B64.encode([1u8; 32])})).await.0, 401);
    // the hosting secret cannot remove somebody's own computer
    assert_eq!(call(&t.account, "POST", "/internal/hosting/remove", Some(TOKEN), json!({"host_id": own_pc})).await.0, 403);
    assert_eq!(call(&t.account, "POST", "/internal/hosting/whoami", Some(&me), json!({"session": me})).await.0, 401, "internal routes need the secret");

    // another customer sees none of it
    let other = t.sign_in("other@example.com").await;
    assert_eq!(call(&t.app, "GET", "/v1/servers", Some(&other), json!(null)).await.1, json!([]));
    for (m, p) in [("POST", "wake"), ("POST", "pair"), ("POST", "checkout"), ("POST", "billing")] { assert_eq!(call(&t.app, m, &format!("/v1/servers/{id}/{p}"), Some(&other), json!({})).await.0, 404, "{p}"); }
    assert_eq!(call(&t.app, "POST", &format!("/v1/servers/{id}/key"), Some(&other), json!({"provider": "openai", "key": "k"})).await.0, 404);
    assert_eq!(call(&t.app, "DELETE", &format!("/v1/servers/{id}"), Some(&other), json!({"name": "Mine"})).await.0, 404);
    assert_eq!(call(&t.app, "GET", "/v1/servers", None, json!(null)).await.0, 401);
}

#[tokio::test]
async fn sleeps_when_idle_and_wakes_when_the_phone_asks() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, _) = t.bought(&me, "sub_1").await;
    let phone = t.phone(&me, &id).await;

    // use keeps it on
    for f in [|a: &mut Activity| a.busy = true, |a: &mut Activity| a.phones = 1, |a: &mut Activity| a.next_run = Some((now() + 300) * 1000)] {
        t.boxes.say(|a| { *a = Activity { signed_in: true, ..Default::default() }; f(a) });
        t.idle_for(&id, 5000);
        t.h.tick().await;
        assert!(t.boxes.running(&id));
    }
    t.boxes.say(|a| *a = Activity { signed_in: true, ..Default::default() });
    t.idle_for(&id, 800);
    t.h.tick().await;
    assert!(t.boxes.running(&id), "not idle long enough");
    t.idle_for(&id, 901);
    t.h.tick().await;
    assert!(!t.boxes.running(&id));
    assert_eq!(t.server(&id).state, "asleep");
    assert_eq!(t.boxes.data.lock().unwrap().len(), 1, "the data stays");
    t.h.tick().await;
    assert!(!t.boxes.running(&id), "and it stays asleep");

    // the phone app only asks the account service for a ticket, as it always does
    let host = t.server(&id).host_id;
    assert_eq!(call(&t.account, "POST", "/v1/ticket", Some(&phone), json!({"host_id": host})).await.0, 200);
    t.until("the phone wakes it", || t.boxes.running(&id)).await;
    assert_eq!(t.boxes.claim(&id), None, "it is signed in already, so it gets no new claim");
    // nobody else can wake it
    assert_eq!(call(&t.app, "POST", "/internal/wake", Some("wrong"), json!({"host_id": host})).await.0, 401);
}

#[tokio::test]
async fn wakes_for_a_scheduled_task_and_only_once() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, _) = t.bought(&me, "sub_1").await;
    t.boxes.say(|a| a.next_run = Some((now() + 7200) * 1000));
    t.idle_for(&id, 1000);
    t.h.tick().await;
    assert!(!t.boxes.running(&id), "the task is hours away");
    t.h.db.exec("UPDATE servers SET next_run=?2 WHERE id=?1", (&id, now() + 60)).unwrap();
    t.h.tick().await;
    assert!(t.boxes.running(&id));
    // it never answers again: back to sleep, and not woken for the same task
    *t.boxes.silent.lock().unwrap() = true;
    t.idle_for(&id, 1000);
    t.h.tick().await;
    assert!(!t.boxes.running(&id));
    t.h.tick().await;
    assert!(!t.boxes.running(&id));
}

#[tokio::test]
async fn money_decides_whether_it_runs() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, _) = t.bought(&me, "sub_1").await;
    let phone = t.phone(&me, &id).await;

    assert_eq!(t.sub("sub_1", "past_due").await, 200);
    t.h.tick().await;
    assert!(t.boxes.running(&id), "Stripe is still trying the card");
    // another plan, bought on Stripe's page
    t.stripe.lock().unwrap().subs.get_mut("sub_1").unwrap()["items"]["data"][0]["price"]["id"] = json!("price_big");
    t.sub("sub_1", "active").await;
    t.until("new limits", || t.boxes.count(&format!("resize {id} big")) == 1).await;

    t.sub("sub_1", "canceled").await;
    t.until("it stops", || !t.boxes.running(&id)).await;
    t.until("shown", || t.server(&id).state == "suspended").await;
    let host = t.server(&id).host_id;
    call(&t.account, "POST", "/v1/ticket", Some(&phone), json!({"host_id": host})).await;
    assert_eq!(call(&t.app, "POST", &format!("/v1/servers/{id}/wake"), Some(&me), json!({})).await.0, 402);
    tokio::time::sleep(Duration::from_millis(200)).await;
    t.h.tick().await;
    assert!(!t.boxes.running(&id), "an unpaid server cannot be woken by its phone");
    assert_eq!(t.boxes.data.lock().unwrap().len(), 1);

    // subscribing again brings the same server back; the old subscription's late news changes nothing
    assert_eq!(call(&t.app, "POST", &format!("/v1/servers/{id}/checkout"), Some(&me), json!({})).await.0, 200);
    t.pay(&id, "sub_2", "price_small").await;
    t.until("it is back", || t.boxes.running(&id)).await;
    t.hook("customer.subscription.deleted", json!({"id": "sub_1"})).await;
    t.h.tick().await;
    assert!(t.boxes.running(&id));
    assert_eq!(call(&t.app, "POST", &format!("/v1/servers/{id}/checkout"), Some(&me), json!({})).await.0, 409, "already subscribed");

    // unpaid for longer than we keep data: gone, everywhere
    t.sub("sub_2", "canceled").await;
    t.h.db.exec("UPDATE servers SET suspended_at=?2 WHERE id=?1", (&id, now() - 15 * 86400)).unwrap();
    t.until("suspended", || !t.boxes.running(&id)).await;
    for _ in 0..3 { t.h.tick().await; }
    assert!(t.h.db.get(&id).unwrap().is_none());
    assert!(t.boxes.data.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_missed_webhook_is_caught_up() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let id = call(&t.app, "POST", "/v1/servers", Some(&me), json!({"name": "Mine", "plan": "small"})).await.1["id"].as_str().unwrap().to_string();
    {
        let mut s = t.stripe.lock().unwrap();
        let c = s.checkouts.get_mut("cs_1").unwrap(); c["status"] = json!("complete"); c["subscription"] = json!("sub_1");
        s.subs.insert("sub_1".into(), json!({"id": "sub_1", "status": "active", "customer": "cus_1", "items": {"data": [{"price": {"id": "price_small"}}]}, "metadata": {"app": "kochukunj-hosting", "server_id": id}}));
    }
    t.h.tick().await;
    t.h.tick().await;
    assert!(t.boxes.running(&id));
    // a subscription of some other product in the same Stripe account is ignored
    t.stripe.lock().unwrap().subs.insert("sub_x".into(), json!({"id": "sub_x", "status": "canceled", "metadata": {"server_id": id}}));
    assert_eq!(t.hook("customer.subscription.deleted", json!({"id": "sub_x"})).await, 200);
    assert_eq!(t.server(&id).subscription, "sub_1");
}

#[tokio::test]
async fn deleting_ends_the_payments_and_erases_everything() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, box_session) = t.bought(&me, "sub_1").await;
    let phone = t.phone(&me, &id).await;
    let host = t.server(&id).host_id;
    assert_eq!(call(&t.app, "DELETE", &format!("/v1/servers/{id}"), Some(&me), json!({"name": "Other"})).await.0, 400);
    assert_eq!(call(&t.app, "DELETE", &format!("/v1/servers/{id}"), Some(&me), json!({"name": "Mine"})).await.0, 202);
    t.until("deleted", || t.h.db.get(&id).unwrap().is_none()).await;
    assert_eq!(t.stripe.lock().unwrap().subs["sub_1"]["status"], "canceled");
    assert!(t.boxes.data.lock().unwrap().is_empty());
    for s in [&box_session, &phone] { assert_eq!(call(&t.account, "POST", "/v1/ticket", Some(s), json!({"host_id": host})).await.0, 401); }
    assert_eq!(call(&t.account, "GET", &format!("/v1/devices?host_id={host}"), Some(&me), json!(null)).await.1, json!([]));
}

#[tokio::test]
async fn no_firewall_no_start_and_crashes_are_retried_more_slowly() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    *t.boxes.open_network.lock().unwrap() = true;
    let id = call(&t.app, "POST", "/v1/servers", Some(&me), json!({"name": "Mine", "plan": "small"})).await.1["id"].as_str().unwrap().to_string();
    t.pay(&id, "sub_1", "price_small").await;
    t.until("it reports trouble", || t.server(&id).state == "error").await;
    assert_eq!(t.boxes.count("run"), 0);
    *t.boxes.open_network.lock().unwrap() = false;
    t.h.db.exec("UPDATE servers SET retry_at=0 WHERE id=?1", [&id]).unwrap();
    t.h.tick().await;
    assert!(t.boxes.running(&id));
    // it dies
    t.boxes.up.lock().unwrap().get_mut(&id).unwrap().0 = Seen::Stopped;
    t.h.tick().await;
    let s = t.server(&id);
    assert!(!t.boxes.running(&id) && s.retry_at > now() + 20, "{s:?}");
    t.h.tick().await;
    assert!(!t.boxes.running(&id), "waits its turn");
}

#[tokio::test]
async fn sales_stop_when_the_machine_is_full_and_keys_go_straight_in() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, _) = t.bought(&me, "sub_1").await; // 2048 of 8192 MB
    let k = |key: &str| json!({"provider": "anthropic", "key": key});
    assert_eq!(call(&t.app, "POST", &format!("/v1/servers/{id}/key"), Some(&me), k("sk-1")).await.0, 200);
    assert_eq!(t.boxes.count(&format!("key {id} anthropic sk-1")), 1);
    for bad in ["", "a b", "a\nb"] { assert_eq!(call(&t.app, "POST", &format!("/v1/servers/{id}/key"), Some(&me), k(bad)).await.0, 400); }
    assert_eq!(call(&t.app, "POST", &format!("/v1/servers/{id}/key"), Some(&me), json!({"provider": "--help", "key": "k"})).await.0, 400);

    let two = t.sign_in("two@example.com").await;
    let three = t.sign_in("three@example.com").await;
    assert_eq!(call(&t.app, "POST", "/v1/servers", Some(&two), json!({"name": "B", "plan": "big"})).await.0, 200);
    assert_eq!(call(&t.app, "POST", "/v1/servers", Some(&three), json!({"name": "C", "plan": "big"})).await.0, 409);
    assert_eq!(call(&t.app, "POST", "/v1/servers", Some(&three), json!({"name": "C", "plan": "small"})).await.0, 200);
}

#[tokio::test]
async fn only_the_hosting_page_may_sign_in_from_a_browser() {
    let t = setup().await;
    let http = reqwest::Client::new();
    let ask = |origin: &'static str, path: &str| http.request(reqwest::Method::OPTIONS, format!("{}{path}", t.acct_url)).header("origin", origin).send();
    let ok = ask("https://cloud.example.com", "/v1/auth/email/start").await.unwrap();
    assert_eq!((ok.status().as_u16(), ok.headers()["access-control-allow-origin"].to_str().unwrap()), (204, "https://cloud.example.com"));
    for (o, p) in [("https://evil.example", "/v1/auth/email/start"), ("https://cloud.example.com", "/v1/ticket")] { assert!(!ask(o, p).await.unwrap().headers().contains_key("access-control-allow-origin"), "{o} {p}"); }
    let page = t.app.clone().oneshot(Request::get("/").body(Body::empty()).unwrap()).await.unwrap();
    assert!(page.headers()["content-security-policy"].to_str().unwrap().contains(&format!("connect-src 'self' {}", t.acct_url)));
}

#[tokio::test]
async fn without_payments_the_operator_hands_out_servers() {
    let t = setup_with(false).await;
    let c = call(&t.app, "GET", "/v1/config", None, json!(null)).await.1;
    assert_eq!((c["payments"].as_bool(), c["contact"].as_str()), (Some(false), Some("mailto:hi@example.com")));
    let me = t.sign_in("me@example.com").await;
    let (st, m) = call(&t.app, "POST", "/v1/servers", Some(&me), json!({"name": "Mine", "plan": "small"})).await;
    assert_eq!(st, 409);
    assert!(m.as_str().unwrap().contains("coming soon"));
    assert_eq!(t.hook("customer.subscription.updated", json!({"id": "sub_1"})).await, 400, "no webhook is believed");

    assert!(t.h.grant("me@example.com", "huge", "X").is_err());
    let id = t.h.grant(" Me@Example.com ", "small", "Gift").unwrap();
    t.h.tick().await;
    assert_eq!(t.boxes.count("run"), 0, "waits for its owner");
    let other = t.sign_in("other@example.com").await;
    assert_eq!(call(&t.app, "GET", "/v1/servers", Some(&other), json!(null)).await.1, json!([]));
    assert_eq!(call(&t.app, "GET", "/v1/servers", Some(&me), json!(null)).await.1[0]["name"], "Gift");
    t.until("it starts for its owner", || t.boxes.running(&id)).await;
    call(&t.app, "GET", "/v1/servers", Some(&me), json!(null)).await;
    assert_eq!(t.boxes.count("run"), 1);

    t.h.end(&id).unwrap();
    t.h.tick().await;
    assert!(!t.boxes.running(&id));
    assert_eq!(t.boxes.data.lock().unwrap().len(), 1, "kept for a while");
    // one that nobody picked up just goes away
    let id = t.h.grant("late@example.com", "small", "X").unwrap();
    t.h.end(&id).unwrap();
    assert!(t.h.db.get(&id).unwrap().is_none());
}

impl T {
    async fn back_up(&self) -> anyhow::Result<()> { self.h.db.set_meta("backup_asked", "1")?; self.h.backup_tick().await }
    fn steps(&self, id: &str) -> Vec<String> { self.boxes.log.lock().unwrap().drain(..).filter(|l| l.contains(id)).map(|l| l.replace(&format!(" {id}"), "")).collect() }
    fn copies_of(&self, id: &str) -> usize { self.copies.all.lock().unwrap().iter().filter(|s| s.server == id && s.is(Kind::Whole)).count() }
}

#[tokio::test]
async fn backs_up_every_night_and_only_what_ran() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, _) = t.bought(&me, "sub_1").await;
    t.steps(&id);
    t.h.backup_tick().await.unwrap();
    assert_eq!(t.steps(&id), ["save Warm", "pause", "save Whole", "unpause"]);
    t.h.backup_tick().await.unwrap();
    assert!(t.steps(&id).is_empty(), "once a night");

    // asleep: copied once more without a pause, then not again until it has run
    t.idle_for(&id, 1000);
    t.h.tick().await;
    t.steps(&id);
    t.back_up().await.unwrap();
    assert_eq!(t.steps(&id), ["save Warm", "save Whole"]);
    t.back_up().await.unwrap();
    assert!(t.steps(&id).is_empty());
    let s = t.server(&id);
    t.h.wake(&s).unwrap();
    t.until("awake", || t.boxes.running(&id)).await;

    // trouble: the server goes on, the operator is told, and the next night's run comes an hour later
    t.steps(&id);
    *t.copies.broken.lock().unwrap() = true;
    assert!(t.back_up().await.is_err());
    assert!(t.h.db.meta("backup_result").unwrap().contains(&id));
    assert!(t.server(&id).dirty);
    *t.copies.broken.lock().unwrap() = false;
    t.h.db.set_meta("backup_done", "0").unwrap();
    t.h.db.exec("UPDATE servers SET backed_up=0", []).unwrap();
    t.steps(&id);
    t.h.backup_tick().await.unwrap();
    assert!(t.steps(&id).is_empty(), "not at once");
    t.h.db.set_meta("backup_retry", "1").unwrap();
    t.h.backup_tick().await.unwrap();
    assert_eq!(t.steps(&id).len(), 4);
}

#[tokio::test]
async fn a_failed_copy_never_leaves_a_server_paused() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, _) = t.bought(&me, "sub_1").await;
    let c = t.copies.clone();
    // breaks between the two copies
    let b = t.boxes.clone();
    let breaker = tokio::spawn(async move { while b.count("pause") == 0 { tokio::task::yield_now().await; } *c.broken.lock().unwrap() = true; });
    let _ = t.back_up().await;
    breaker.await.unwrap();
    assert_eq!(t.boxes.count("pause"), 1);
    assert_eq!(t.boxes.count("unpause"), 1, "{id}");
}

#[tokio::test]
async fn restores_with_the_server_off_and_can_be_undone() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, _) = t.bought(&me, "sub_1").await;
    assert!(t.h.ask_restore(&id, None).await.is_err(), "no backup yet");
    t.back_up().await.unwrap();
    t.copies.add("ffffffffffffffff", "whole");
    let theirs = t.copies.all.lock().unwrap().last().unwrap().id.clone();
    assert!(t.h.ask_restore(&id, Some(&theirs)).await.is_err(), "never another customer's data");
    let warm = t.copies.all.lock().unwrap().iter().find(|s| s.is(Kind::Warm)).unwrap().id.clone();
    assert!(t.h.ask_restore(&id, Some(&warm)).await.is_err(), "nor a torn copy");

    let snap = t.h.ask_restore(&id, None).await.unwrap();
    t.steps(&id);
    *t.copies.broken.lock().unwrap() = true;
    t.h.tick().await;
    assert_eq!(t.steps(&id), ["stop", "save BeforeRestore"], "nothing is replaced before the old data is safe");
    *t.copies.broken.lock().unwrap() = false;
    t.h.db.exec("UPDATE servers SET retry_at=0", []).unwrap();
    t.h.tick().await;
    assert_eq!(t.steps(&id), ["save BeforeRestore".to_string(), format!("restore {}", snap.id)]);
    t.h.tick().await;
    assert!(t.boxes.running(&id), "and it is back on");
    let undo = t.copies.all.lock().unwrap().iter().find(|s| s.is(Kind::BeforeRestore)).unwrap().id.clone();
    assert_eq!(t.h.ask_restore(&id, None).await.unwrap().id, snap.id, "the newest nightly one, not what was replaced");
    assert_eq!(t.h.ask_restore(&id, Some(&undo)).await.unwrap().id, undo);

    // it fails halfway: off until it works, and the half-replaced data is not kept as a copy
    t.h.db.exec("UPDATE servers SET replacing=1", []).unwrap();
    *t.copies.broken.lock().unwrap() = true;
    t.h.tick().await;
    t.h.tick().await;
    assert!(!t.boxes.running(&id));
    *t.copies.broken.lock().unwrap() = false;
    t.h.db.exec("UPDATE servers SET retry_at=0", []).unwrap();
    t.steps(&id);
    t.h.tick().await;
    assert_eq!(t.steps(&id), [format!("restore {undo}")]);
}

#[tokio::test]
async fn a_new_machine_takes_everything_over() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, _) = t.bought(&me, "sub_1").await;
    t.back_up().await.unwrap();
    assert!(t.h.recover().await.is_err(), "never over servers that are there");

    let n = setup().await;
    *n.copies.db.lock().unwrap() = t.copies.db.lock().unwrap().clone();
    *n.copies.all.lock().unwrap() = t.copies.all.lock().unwrap().clone();
    let got = n.h.recover().await.unwrap();
    assert!(got.len() == 1 && got[0].1);
    let (old, new) = (t.server(&id), n.server(&id));
    assert_eq!((&new.host_id, &new.subscription, new.claimed), (&old.host_id, &old.subscription, true));
    n.h.step(&id, true).await;
    n.h.step(&id, true).await;
    let steps = n.steps(&id);
    assert!(steps[0].starts_with("restore ") && steps[1] == "run small", "{steps:?}");
}

#[tokio::test]
async fn deleting_a_server_deletes_its_backups() {
    let t = setup().await;
    let me = t.sign_in("me@example.com").await;
    let (id, _) = t.bought(&me, "sub_1").await;
    t.back_up().await.unwrap();
    assert_eq!(t.copies_of(&id), 1);
    call(&t.app, "DELETE", &format!("/v1/servers/{id}"), Some(&me), json!({"name": "Mine"})).await;
    t.until("deleted", || t.h.db.get(&id).unwrap().is_none()).await;
    t.back_up().await.unwrap();
    assert_eq!(t.copies_of(&id), 0);
    assert!(t.h.db.erased().unwrap().is_empty());
}

#[test]
fn a_list_of_servers_from_before_backups_still_opens() {
    let p = std::env::temp_dir().join(format!("kk-old-{}.db", std::process::id()));
    let f = p.to_str().unwrap();
    {
        let s = Store::open(f).unwrap();
        s.add("0123456789abcdef", "a", "e", "n", "small", 1).unwrap();
        for c in ["backed_up", "dirty", "restore", "replacing"] { s.exec(&format!("ALTER TABLE servers DROP COLUMN {c}"), []).unwrap(); }
    }
    let s = Store::open(f).unwrap().get("0123456789abcdef").unwrap().unwrap();
    assert!(s.dirty && s.backed_up == 0 && s.restore.is_empty());
    for e in ["", "-wal", "-shm"] { let _ = std::fs::remove_file(format!("{f}{e}")); }
}
