//! Signaling. A host and its phones each open `/signal` and send `{"type":"hello","ticket":..}`.
//! Signal verifies the ticket locally, then forwards opaque `msg` payloads between the host
//! and a phone (WebRTC offers and answers, or the auth handshake in tests). It keeps nothing
//! on disk and cannot read what the peers authenticate to each other.
use axum::{Json, Router, extract::{State, WebSocketUpgrade, ws::{Message, WebSocket}}, http::{HeaderMap, StatusCode}, response::Response, routing::{get, post}};
use sha2::{Digest, Sha256};
pub mod sync;
pub mod relay;
pub mod turn;
use ente_remote::ticket::{EpochSource, Jwks, TicketClaims, TicketVerifier};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, sync::{Arc, Mutex, RwLock, atomic::{AtomicU64, Ordering}}, time::Duration};
use tokio::sync::mpsc::{UnboundedSender as Tx, unbounded_channel};

const MAX_MESSAGE: usize = 64 * 1024;
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

enum Out { Text(String), Close, Ping }

/// How often Signal pings each peer, and how long it waits for any sign of life before dropping it.
/// A phone that changed networks or lost power never says goodbye; without this its place in a room would
/// stay taken until the operating system gave up on the connection, which can take hours.
#[derive(Clone, Copy)]
pub struct Timing { pub ping: Duration, pub idle: Duration }
impl Default for Timing { fn default() -> Self { Timing { ping: Duration::from_secs(20), idle: Duration::from_secs(50) } } }
struct Peer { conn: u64, tx: Tx<Out> }
#[derive(Default)]
struct Room { host: Option<Peer>, devices: HashMap<String, Peer> }

/// Phones the account service has revoked, as Signal learned of them (pushed, or pulled on a timer).
#[derive(Default)]
pub struct RevocationList { revoked: RwLock<HashSet<String>> }
impl EpochSource for RevocationList {
    fn min_epoch(&self, sub: &str) -> Option<u64> { if self.revoked.read().unwrap().contains(sub) { None } else { Some(0) } }
}

struct Internal { token: String, list: Arc<RevocationList> }

pub struct Signal { timing: RwLock<Timing>, verifier: RwLock<TicketVerifier>, epochs: Arc<dyn EpochSource>, internal: Option<Internal>, rooms: Mutex<HashMap<String, Room>>, next: AtomicU64, pub relay: relay::Relay, turn: RwLock<Option<turn::Turn>> }
pub type App = Arc<Signal>;

impl Signal {
    /// Shares revocation state with the caller (tests run the account service in the same process).
    pub fn new(verifier: TicketVerifier, epochs: Arc<dyn EpochSource>) -> App {
        Arc::new(Signal { timing: RwLock::new(Timing::default()), verifier: RwLock::new(verifier), epochs, internal: None, rooms: Mutex::new(HashMap::new()), next: AtomicU64::new(1), relay: relay::Relay::default(), turn: RwLock::new(None) })
    }

    /// A separate process: keeps its own revocation list, fed through `/internal/revoke` and `sync`.
    /// `token` is the secret shared with the account service.
    pub fn standalone(verifier: TicketVerifier, token: &str) -> App {
        let list = Arc::new(RevocationList::default());
        Arc::new(Signal { timing: RwLock::new(Timing::default()), verifier: RwLock::new(verifier), epochs: list.clone(), internal: Some(Internal { token: token.into(), list }), rooms: Mutex::new(HashMap::new()), next: AtomicU64::new(1), relay: relay::Relay::default(), turn: RwLock::new(None) })
    }

    /// False in private mode: no relay grants are issued.
    pub fn set_relay_enabled(&self, on: bool) { self.relay.set_enabled(on); }

    fn device_valid(&self, sub: &str, epoch: u64) -> bool { matches!(self.epochs.min_epoch(sub), Some(min) if epoch >= min) }

    /// Hand out TURN credentials to every peer (in `ready`, and again before they run out).
    pub fn set_turn(&self, t: Option<turn::Turn>) { *self.turn.write().unwrap() = t; }
    fn turn_msg(&self) -> Option<(String, Duration)> {
        let t = self.turn.read().unwrap();
        let t = t.as_ref()?;
        let mut v = t.issue();
        v["type"] = json!("turn");
        Some((v.to_string(), t.ttl()))
    }

    pub fn set_timing(&self, t: Timing) { *self.timing.write().unwrap() = t; }

    /// Replace the keys tickets are checked with (the account service published new ones).
    pub fn set_keys(&self, jwks: &Jwks) -> Result<(), ente_remote::auth::AuthError> {
        *self.verifier.write().unwrap() = TicketVerifier::from_jwks(jwks)?;
        Ok(())
    }

    /// Mark phones revoked and close any live connection of theirs.
    pub fn revoke_all(&self, subs: impl IntoIterator<Item = String>) {
        let Some(i) = &self.internal else { return };
        let subs: Vec<String> = subs.into_iter().collect();
        i.list.revoked.write().unwrap().extend(subs.iter().cloned());
        for s in &subs { self.kick(s); }
    }

    /// Close a phone's live connection now (called when the account service revokes it).
    pub fn kick(&self, device_id: &str) {
        self.relay.kick(device_id);
        for room in self.rooms.lock().unwrap().values() {
            if let Some(p) = room.devices.get(device_id) { let _ = p.tx.send(Out::Close); }
        }
    }
}

pub fn router(s: App) -> Router {
    Router::new().route("/signal", get(upgrade)).route("/relay", get(relay_upgrade)).route("/healthz", get(|| async { "ok" })).route("/internal/revoke", post(revoke)).with_state(s)
}

#[derive(serde::Deserialize)] struct Revoke { sub: String }
async fn revoke(State(s): State<App>, h: HeaderMap, Json(b): Json<Revoke>) -> StatusCode {
    let Some(i) = &s.internal else { return StatusCode::NOT_FOUND };
    let got = h.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    if Sha256::digest(got.as_bytes()) != Sha256::digest(i.token.as_bytes()) { return StatusCode::UNAUTHORIZED; }
    if b.sub.is_empty() || b.sub.len() > 128 { return StatusCode::BAD_REQUEST; }
    s.revoke_all([b.sub]);
    StatusCode::NO_CONTENT
}

async fn relay_upgrade(State(s): State<App>, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(relay::MAX_FRAME).on_upgrade(move |sock| relay::handle(s, sock))
}

/// A phone wants a relay: give each side a grant. The host hears of it as `relay_offer` and opens `/relay` too.
fn relay_request(s: &Signal, c: &TicketClaims, tx: &Tx<Out>) {
    if !s.relay.enabled() { let _ = tx.send(Out::Text(err("relay_disabled"))); return; }
    let host_tx = s.rooms.lock().unwrap().get(&c.host).and_then(|r| r.host.as_ref().map(|h| h.tx.clone()));
    let Some(host_tx) = host_tx else { let _ = tx.send(Out::Text(err("host_unavailable"))); return };
    match s.relay.issue(&c.sub, c.epoch) {
        Ok(g) => {
            let _ = host_tx.send(Out::Text(json!({"type": "relay_offer", "device": c.sub, "conn": g.conn, "grant": g.host}).to_string()));
            let _ = tx.send(Out::Text(json!({"type": "relay_grant", "conn": g.conn, "grant": g.phone}).to_string()));
        }
        Err(code) => { let _ = tx.send(Out::Text(err(code))); }
    }
}

async fn upgrade(State(s): State<App>, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(MAX_MESSAGE).on_upgrade(move |sock| handle(s, sock))
}

fn err(code: &str) -> String { json!({"type": "error", "code": code}).to_string() }

async fn handle(s: App, sock: WebSocket) {
    let (mut sink, mut stream) = sock.split();
    let (tx, mut rx) = unbounded_channel::<Out>();
    // `closed` fires when the writer is done (we sent a Close, or the socket broke), so the reader
    // stops at once instead of waiting for the other side to finish the closing handshake.
    let (closed_tx, mut closed) = tokio::sync::oneshot::channel::<()>();
    let writer = tokio::spawn(async move {
        while let Some(o) = rx.recv().await {
            match o {
                Out::Text(t) => { if sink.send(Message::Text(t.into())).await.is_err() { break; } }
                Out::Ping => { if sink.send(Message::Ping(Vec::new().into())).await.is_err() { break; } }
                Out::Close => { let _ = sink.send(Message::Close(None)).await; break; }
            }
        }
        let _ = closed_tx.send(());
    });
    let hello = tokio::time::timeout(HELLO_TIMEOUT, async {
        while let Some(Ok(m)) = stream.next().await { if let Message::Text(t) = m { return Some(t.to_string()); } }
        None
    }).await.ok().flatten();
    let claims = hello.and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(|v| v["type"] == "hello")
        .and_then(|v| v["ticket"].as_str().map(String::from))
        .and_then(|t| s.verifier.read().unwrap().verify(&t, s.epochs.as_ref()).ok());
    let Some(c) = claims else { let _ = tx.send(Out::Text(err("bad_ticket"))); let _ = tx.send(Out::Close); let _ = writer.await; return; };

    let conn = s.next.fetch_add(1, Ordering::Relaxed);
    let is_host = c.role == "host";
    let admitted = {
        let mut rooms = s.rooms.lock().unwrap();
        if is_host {
            let room = rooms.entry(c.host.clone()).or_default();
            if let Some(old) = room.host.replace(Peer { conn, tx: tx.clone() }) { // newest host connection wins
                let _ = old.tx.send(Out::Close);
                // The new host connection knows none of the phones in the room (their encryption keys lived in the old
                // one), so they would hang. Send them away to reconnect and authenticate afresh.
                for (_, d) in room.devices.drain() { let _ = d.tx.send(Out::Text(err("host_unavailable"))); let _ = d.tx.send(Out::Close); }
            }
            true
        } else if let Some(h) = rooms.get_mut(&c.host).filter(|r| r.host.is_some()) {
            if let Some(old) = h.devices.insert(c.sub.clone(), Peer { conn, tx: tx.clone() }) { let _ = old.tx.send(Out::Close); }
            let _ = h.host.as_ref().unwrap().tx.send(Out::Text(json!({"type": "peer", "device": c.sub, "state": "joined"}).to_string()));
            true
        } else { false }
    };
    if !admitted { let _ = tx.send(Out::Text(err("host_unavailable"))); let _ = tx.send(Out::Close); let _ = writer.await; return; }
    let mut ready = json!({"type": "ready", "role": c.role});
    let mut next_turn = None;
    if let Some((m, ttl)) = s.turn_msg() {
        ready["turn"] = serde_json::from_str::<Value>(&m).unwrap_or(Value::Null);
        next_turn = Some(tokio::time::Instant::now() + ttl / 2); // renew halfway, so a long connection never holds expired credentials
    }
    let _ = tx.send(Out::Text(ready.to_string()));

    let timing = *s.timing.read().unwrap();
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + timing.ping, timing.ping);
    let mut last_seen = tokio::time::Instant::now();
    loop {
        let m = tokio::select! {
            m = stream.next() => m,
            _ = &mut closed => break,
            _ = tick.tick() => {
                if last_seen.elapsed() > timing.idle { break; } // nothing, not even a pong: the link is dead
                if next_turn.is_some_and(|at| tokio::time::Instant::now() >= at) {
                    if let Some((m, ttl)) = s.turn_msg() { let _ = tx.send(Out::Text(m)); next_turn = Some(tokio::time::Instant::now() + ttl / 2); } else { next_turn = None; }
                }
                let _ = tx.send(Out::Ping);
                continue;
            }
        };
        let Some(Ok(m)) = m else { break };
        last_seen = tokio::time::Instant::now(); // any frame, including a pong, proves the peer is there
        let Message::Text(t) = m else { continue };
        // revocation also takes effect on the next message, in case a push was missed
        if !still_valid(&s, &c) { break; }
        let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
        if v["type"] == "relay_request" && !is_host { relay_request(&s, &c, &tx); continue; }
        if v["type"] != "msg" { continue; }
        if !forward(&s, &c, is_host, &v) { break; }
    }

    cleanup(&s, &c, conn, is_host);
    let _ = tx.send(Out::Close);
    let _ = writer.await;
}

fn still_valid(s: &Signal, c: &TicketClaims) -> bool { matches!(s.epochs.min_epoch(&c.sub), Some(min) if c.epoch >= min) }

/// Pass one message along. Synchronous, so no lock is ever held across an await.
fn forward(s: &Signal, c: &TicketClaims, is_host: bool, v: &Value) -> bool {
    let rooms = s.rooms.lock().unwrap();
    let Some(room) = rooms.get(&c.host) else { return false };
    if is_host {
        if let Some(to) = v["to"].as_str().and_then(|d| room.devices.get(d)) {
            let _ = to.tx.send(Out::Text(json!({"type": "msg", "data": v["data"]}).to_string()));
        }
        true
    } else if let Some(h) = &room.host {
        // `from` is set here, so a phone cannot pose as another
        let _ = h.tx.send(Out::Text(json!({"type": "msg", "from": c.sub, "data": v["data"]}).to_string()));
        true
    } else { false }
}

fn cleanup(s: &Signal, c: &TicketClaims, conn: u64, is_host: bool) {
    let mut rooms = s.rooms.lock().unwrap();
    if is_host {
        if rooms.get(&c.host).and_then(|r| r.host.as_ref()).is_some_and(|p| p.conn == conn) {
            if let Some(room) = rooms.remove(&c.host) {
                for (_, d) in room.devices { let _ = d.tx.send(Out::Text(err("host_unavailable"))); let _ = d.tx.send(Out::Close); }
            }
        }
    } else if let Some(room) = rooms.get_mut(&c.host) {
        if room.devices.get(&c.sub).is_some_and(|p| p.conn == conn) {
            room.devices.remove(&c.sub);
            if let Some(h) = &room.host { let _ = h.tx.send(Out::Text(json!({"type": "peer", "device": c.sub, "state": "left"}).to_string())); }
        }
    }
}
