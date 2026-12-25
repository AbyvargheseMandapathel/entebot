//! The customer's page and its routes, Stripe's webhook, and the wake-up call from the account service.
//! The page sends the account session as a bearer token (no cookies), so other sites cannot act for a customer.
use crate::{Hosting, Person, now, store::{Billing, Server}, stripe::over};
use axum::{Json, Router, body::Bytes, extract::{FromRequestParts, Path, State}, http::{HeaderMap, StatusCode, header, request::Parts}, response::{IntoResponse, Response}, routing::{get, post}};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

type App = Arc<Hosting>;
type Res<T> = Result<T, (StatusCode, String)>;
fn fail<T>(c: StatusCode, m: &str) -> Res<T> { Err((c, m.into())) }
/// Details go to the log, not to the customer.
fn oops(e: impl std::fmt::Display) -> (StatusCode, String) { eprintln!("hosting: {e:#}"); (StatusCode::BAD_GATEWAY, "Something went wrong on our side. Try again in a moment.".into()) }

struct Customer { who: Person, session: String }
impl FromRequestParts<App> for Customer {
    type Rejection = (StatusCode, String);
    async fn from_request_parts(p: &mut Parts, h: &App) -> Result<Self, Self::Rejection> {
        let t = p.headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).filter(|t| t.len() <= 200).map(String::from);
        let Some(session) = t else { return fail(StatusCode::UNAUTHORIZED, "Sign in first.") };
        match h.account.whoami(&session).await.map_err(oops)? { Some(who) => Ok(Customer { who, session }), None => fail(StatusCode::UNAUTHORIZED, "Sign in first.") }
    }
}

/// The customer's own server. Someone else's looks the same as one that does not exist.
fn mine(h: &Hosting, c: &Customer, id: &str) -> Res<Server> {
    match h.db.get(id).map_err(oops)? { Some(s) if s.account_id == c.who.id && !s.deleting => Ok(s), _ => fail(StatusCode::NOT_FOUND, "No such server.") }
}

fn view(h: &Hosting, s: &Server) -> Value {
    let plan = h.plan(&s.plan);
    json!({"id": s.id, "name": s.name, "plan": plan.map(|p| p.name.as_str()).unwrap_or(&s.plan), "billing": s.billing, "state": if s.deleting { "deleting" } else { &s.state }, "error": s.error,
        "ready": s.claimed, "ends_at": s.ends_at, "delete_at": if s.suspended_at > 0 { s.suspended_at + h.cfg.keep } else { 0 }, "can_renew": over(&s.sub_status), "has_billing": !s.customer.is_empty()})
}

pub fn router(h: App) -> Router {
    Router::new()
        .route("/", get(page)).route("/app.js", get(script)).route("/app.css", get(style))
        .route("/v1/config", get(config))
        .route("/v1/servers", get(list).post(create))
        .route("/v1/servers/{id}", axum::routing::delete(remove))
        .route("/v1/servers/{id}/checkout", post(checkout))
        .route("/v1/servers/{id}/wake", post(wake))
        .route("/v1/servers/{id}/pair", post(pair))
        .route("/v1/servers/{id}/key", post(key))
        .route("/v1/servers/{id}/billing", post(billing))
        .route("/stripe/webhook", post(webhook))
        .route("/internal/wake", post(internal_wake))
        .route("/healthz", get(|| async { "ok" }))
        .with_state(h)
}

async fn page(State(h): State<App>) -> Response {
    let account = h.cfg.account_url.split('/').take(3).collect::<Vec<_>>().join("/");
    let csp = format!("default-src 'none'; script-src 'self'; style-src 'self'; img-src data:; connect-src 'self' {account}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'");
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8".to_string()), (header::CONTENT_SECURITY_POLICY, csp), (header::REFERRER_POLICY, "no-referrer".into())], include_str!("web/index.html")).into_response()
}
async fn script() -> impl IntoResponse { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], include_str!("web/app.js")) }
async fn style() -> impl IntoResponse { ([(header::CONTENT_TYPE, "text/css; charset=utf-8"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], include_str!("web/app.css")) }

async fn config(State(h): State<App>) -> Json<Value> {
    let plans: Vec<Value> = h.cfg.plans.iter().map(|p| json!({"id": p.id, "name": p.name, "price": p.price_label, "cpus": p.cpus, "memory_mb": p.memory_mb, "disk_gb": p.disk_gb})).collect();
    Json(json!({"account_url": h.cfg.account_url, "plans": plans, "payments": h.stripe.on(), "contact": h.cfg.contact, "idle_minutes": h.cfg.idle / 60, "keep_days": h.cfg.keep / 86400}))
}

async fn list(State(h): State<App>, c: Customer) -> Res<Json<Value>> {
    h.adopt(&c.who).map_err(oops)?;
    Ok(Json(h.db.of_account(&c.who.id).map_err(oops)?.iter().map(|s| view(&h, s)).collect()))
}

#[derive(Deserialize)] struct New { name: String, plan: String }
/// Makes a server that waits for its payment, and Stripe's page to pay on. Nothing runs until Stripe says it is paid.
async fn create(State(h): State<App>, c: Customer, Json(b): Json<New>) -> Res<Json<Value>> {
    payments(&h)?;
    let name = b.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) { return fail(StatusCode::BAD_REQUEST, "Give the server a name of up to 40 characters."); }
    let Some(plan) = h.plan(&b.plan) else { return fail(StatusCode::BAD_REQUEST, "Choose a plan.") };
    let _one = h.buying.lock().await;
    // One unpaid server at a time: a new choice replaces the old one, whose payment page is closed first.
    for old in h.db.of_account(&c.who.id).map_err(oops)?.into_iter().filter(|s| s.billing == Billing::Awaiting && !s.deleting) {
        let paid = if old.checkout.is_empty() { None } else { h.stripe.close_checkout(&old.checkout).await.map_err(oops)? };
        if let Some(sub) = paid && !over(&old.sub_status) {
            if let Some(id) = h.apply_subscription(&sub).await.map_err(oops)? { h.poke(&id); }
            return fail(StatusCode::CONFLICT, "Your last payment is still being processed. Reload the page in a moment.");
        }
        h.db.exec("DELETE FROM servers WHERE id=?1 AND billing='awaiting'", [&old.id]).map_err(oops)?;
    }
    let all = h.db.all().map_err(oops)?;
    if all.iter().filter(|s| s.account_id == c.who.id).count() >= h.cfg.max_per_account { return fail(StatusCode::CONFLICT, "You have reached the number of servers one account can have."); }
    if !h.has_room(plan).map_err(oops)? { eprintln!("hosting: sold out: no room for `{}` in {} MB", plan.id, h.cfg.capacity_mb); return fail(StatusCode::CONFLICT, "We are out of room for this plan right now. Try a smaller one, or come back later."); }
    let customer = all.iter().rev().find(|s| s.account_id == c.who.id && !s.customer.is_empty()).map(|s| s.customer.clone()).unwrap_or_default();
    let id = crate::new_id();
    h.db.add(&id, &c.who.id, &c.who.email, &name, &plan.id, now()).map_err(oops)?;
    match h.stripe.checkout(&id, &plan.price, &customer, &c.who.email, &h.cfg.public_url).await {
        Ok((ck, url)) => { h.db.exec("UPDATE servers SET checkout=?2 WHERE id=?1", params![id, ck]).map_err(oops)?; Ok(Json(json!({"id": id, "url": url}))) }
        Err(e) => { let _ = h.db.exec("DELETE FROM servers WHERE id=?1", [&id]); Err(oops(e)) }
    }
}

fn payments(h: &Hosting) -> Res<()> { if h.stripe.on() { Ok(()) } else { fail(StatusCode::CONFLICT, "Payments are coming soon. Contact us to get a server.") } }

/// A new payment page: for a server never paid for, or one whose subscription has ended (its data is still here).
async fn checkout(State(h): State<App>, c: Customer, Path(id): Path<String>) -> Res<Json<Value>> {
    payments(&h)?;
    let _one = h.buying.lock().await;
    let s = mine(&h, &c, &id)?;
    if !(s.billing == Billing::Awaiting || s.billing == Billing::Suspended && over(&s.sub_status)) { return fail(StatusCode::CONFLICT, "This server already has a subscription. Use Billing to change it."); }
    let Some(plan) = h.plan(&s.plan) else { return fail(StatusCode::CONFLICT, "This plan is no longer sold.") };
    if !s.checkout.is_empty() && let Some(sub) = h.stripe.close_checkout(&s.checkout).await.map_err(oops)? && sub != s.subscription {
        if let Some(id) = h.apply_subscription(&sub).await.map_err(oops)? { h.poke(&id); }
        return fail(StatusCode::CONFLICT, "Your payment is still being processed. Reload the page in a moment.");
    }
    let (ck, url) = h.stripe.checkout(&s.id, &plan.price, &s.customer, &c.who.email, &h.cfg.public_url).await.map_err(oops)?;
    h.db.exec("UPDATE servers SET checkout=?2 WHERE id=?1", params![s.id, ck]).map_err(oops)?;
    Ok(Json(json!({"id": s.id, "url": url})))
}

async fn billing(State(h): State<App>, c: Customer, Path(id): Path<String>) -> Res<Json<Value>> {
    let s = mine(&h, &c, &id)?;
    if s.customer.is_empty() { return fail(StatusCode::CONFLICT, "Nothing has been paid for this server yet."); }
    Ok(Json(json!({"url": h.stripe.portal(&s.customer, &h.cfg.public_url).await.map_err(oops)?})))
}

fn start(h: &App, s: &Server) -> Res<()> {
    if h.wake(s).map_err(oops)? { Ok(()) } else { fail(StatusCode::PAYMENT_REQUIRED, "This server is not paid for.") }
}
async fn wake(State(h): State<App>, c: Customer, Path(id): Path<String>) -> Res<StatusCode> {
    start(&h, &mine(&h, &c, &id)?)?;
    Ok(StatusCode::ACCEPTED)
}

/// Percent-encodes a value for the pairing link.
fn enc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

/// The QR code the phone scans. Also starts the server, because the phone will connect right after.
async fn pair(State(h): State<App>, c: Customer, Path(id): Path<String>) -> Res<Json<Value>> {
    let s = mine(&h, &c, &id)?;
    start(&h, &s)?;
    let Some(v) = (if s.claimed { h.account.pair(&c.session, &s.host_id).await.map_err(oops)? } else { None }) else { return fail(StatusCode::CONFLICT, "The server is still starting. Try again in a moment.") };
    let f = |k: &str| enc(v[k].as_str().unwrap_or_default());
    let url = format!("kochukunj://pair?a={}&s={}&c={}&h={}&f={}", enc(&h.cfg.account_url), enc(&h.cfg.signal_url), f("code"), f("host_id"), f("host_fp"));
    let svg = qrcode::QrCode::new(url.as_bytes()).map_err(oops)?.render::<qrcode::render::svg::Color>().min_dimensions(240, 240).quiet_zone(true).build();
    Ok(Json(json!({"url": url, "svg": svg, "expires_in": v["expires_in"]})))
}

#[derive(Deserialize)] struct Key { provider: String, key: String }
/// A model provider's key goes straight into the server's own encrypted vault. It is not stored or logged here.
async fn key(State(h): State<App>, c: Customer, Path(id): Path<String>, Json(b): Json<Key>) -> Res<Json<Value>> {
    let s = mine(&h, &c, &id)?;
    let k = b.key.trim();
    if k.is_empty() || k.len() > 1000 || k.chars().any(|c| c.is_control() || c.is_whitespace()) { return fail(StatusCode::BAD_REQUEST, "That does not look like a key."); }
    if !["anthropic", "openai", "gemini", "openrouter", "groq", "mistral", "deepseek", "xai", "together"].contains(&b.provider.as_str()) { return fail(StatusCode::BAD_REQUEST, "Choose a provider."); }
    start(&h, &s)?;
    if s.state != "running" { return fail(StatusCode::CONFLICT, "The server is starting. Try again in a moment."); }
    match h.boxes.set_key(&s.id, &b.provider, k).await {
        Ok(_) => Ok(Json(json!({"ok": true}))),
        Err(e) => { eprintln!("hosting: {}: could not save a key: {}", s.id, format!("{e:#}").replace(k, "***")); fail(StatusCode::BAD_GATEWAY, "The server did not accept the key. Try again in a moment.") }
    }
}

#[derive(Deserialize)] struct Confirm { name: String }
/// Ends the subscription now and erases the data. The name must be typed, as a second check.
async fn remove(State(h): State<App>, c: Customer, Path(id): Path<String>, Json(b): Json<Confirm>) -> Res<StatusCode> {
    let s = mine(&h, &c, &id)?;
    if b.name.trim() != s.name { return fail(StatusCode::BAD_REQUEST, "The name does not match."); }
    h.db.exec("UPDATE servers SET deleting=1, awake=0 WHERE id=?1", [&s.id]).map_err(oops)?;
    h.poke(&s.id);
    Ok(StatusCode::ACCEPTED)
}

async fn webhook(State(h): State<App>, headers: HeaderMap, body: Bytes) -> Res<StatusCode> {
    let sig = headers.get("stripe-signature").and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !h.stripe.signed(sig, &body, now()) { return fail(StatusCode::BAD_REQUEST, "bad signature"); }
    let Ok(ev) = serde_json::from_slice::<Value>(&body) else { return fail(StatusCode::BAD_REQUEST, "bad body") };
    let o = &ev["data"]["object"];
    let sub = match ev["type"].as_str().unwrap_or_default() {
        t if t.starts_with("customer.subscription.") => o["id"].as_str(),
        "checkout.session.completed" | "checkout.session.async_payment_succeeded" => o["subscription"].as_str(),
        _ => None,
    };
    // An error answer makes Stripe send the event again later.
    if let Some(sub) = sub && let Some(id) = h.apply_subscription(sub).await.map_err(oops)? { h.poke(&id); }
    Ok(StatusCode::OK)
}

#[derive(Deserialize)] struct Wake { host_id: String }
/// The account service: a phone of this host wants to connect.
async fn internal_wake(State(h): State<App>, headers: HeaderMap, Json(b): Json<Wake>) -> Res<StatusCode> {
    if !kochukunj_remote::secret::bearer_matches(headers.get("authorization").and_then(|v| v.to_str().ok()), &h.cfg.token) { return fail(StatusCode::UNAUTHORIZED, "unauthorized"); }
    if let Some(s) = h.db.by_host(&b.host_id).map_err(oops)? { h.wake(&s).map_err(oops)?; }
    Ok(StatusCode::NO_CONTENT)
}
