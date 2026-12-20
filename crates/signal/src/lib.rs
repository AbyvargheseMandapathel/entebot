//! Signaling. A host and its phones each open `/signal` and send `{"type":"hello","ticket":..}`.
//! Signal verifies the ticket locally, then forwards opaque `msg` payloads between the host
//! and a phone (WebRTC offers and answers, or the auth handshake in tests). It keeps nothing
//! on disk and cannot read what the peers authenticate to each other.
use axum::{Router, extract::{State, WebSocketUpgrade, ws::{Message, WebSocket}}, response::Response, routing::get};
use ente_remote::ticket::{EpochSource, TicketClaims, TicketVerifier};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}, time::Duration};
use tokio::sync::mpsc::{UnboundedSender as Tx, unbounded_channel};

const MAX_MESSAGE: usize = 64 * 1024;
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

enum Out { Text(String), Close }
struct Peer { conn: u64, tx: Tx<Out> }
#[derive(Default)]
struct Room { host: Option<Peer>, devices: HashMap<String, Peer> }

pub struct Signal { verifier: TicketVerifier, epochs: Arc<dyn EpochSource>, rooms: Mutex<HashMap<String, Room>>, next: AtomicU64 }
pub type App = Arc<Signal>;

impl Signal {
    pub fn new(verifier: TicketVerifier, epochs: Arc<dyn EpochSource>) -> App {
        Arc::new(Signal { verifier, epochs, rooms: Mutex::new(HashMap::new()), next: AtomicU64::new(1) })
    }
    /// Close a phone's live connection now (called when the account service revokes it).
    pub fn kick(&self, device_id: &str) {
        for room in self.rooms.lock().unwrap().values() {
            if let Some(p) = room.devices.get(device_id) { let _ = p.tx.send(Out::Close); }
        }
    }
}

pub fn router(s: App) -> Router { Router::new().route("/signal", get(upgrade)).with_state(s) }

async fn upgrade(State(s): State<App>, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(MAX_MESSAGE).on_upgrade(move |sock| handle(s, sock))
}

fn err(code: &str) -> String { json!({"type": "error", "code": code}).to_string() }

async fn handle(s: App, sock: WebSocket) {
    let (mut sink, mut stream) = sock.split();
    let (tx, mut rx) = unbounded_channel::<Out>();
    let writer = tokio::spawn(async move {
        while let Some(o) = rx.recv().await {
            match o {
                Out::Text(t) => { if sink.send(Message::Text(t.into())).await.is_err() { break; } }
                Out::Close => { let _ = sink.send(Message::Close(None)).await; break; }
            }
        }
    });
    let hello = tokio::time::timeout(HELLO_TIMEOUT, async {
        while let Some(Ok(m)) = stream.next().await { if let Message::Text(t) = m { return Some(t.to_string()); } }
        None
    }).await.ok().flatten();
    let claims = hello.and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(|v| v["type"] == "hello")
        .and_then(|v| v["ticket"].as_str().map(String::from))
        .and_then(|t| s.verifier.verify(&t, s.epochs.as_ref()).ok());
    let Some(c) = claims else { let _ = tx.send(Out::Text(err("bad_ticket"))); let _ = tx.send(Out::Close); let _ = writer.await; return; };

    let conn = s.next.fetch_add(1, Ordering::Relaxed);
    let is_host = c.role == "host";
    let admitted = {
        let mut rooms = s.rooms.lock().unwrap();
        if is_host {
            let room = rooms.entry(c.host.clone()).or_default();
            if let Some(old) = room.host.replace(Peer { conn, tx: tx.clone() }) { let _ = old.tx.send(Out::Close); } // newest host connection wins
            true
        } else if let Some(h) = rooms.get_mut(&c.host).filter(|r| r.host.is_some()) {
            if let Some(old) = h.devices.insert(c.sub.clone(), Peer { conn, tx: tx.clone() }) { let _ = old.tx.send(Out::Close); }
            let _ = h.host.as_ref().unwrap().tx.send(Out::Text(json!({"type": "peer", "device": c.sub, "state": "joined"}).to_string()));
            true
        } else { false }
    };
    if !admitted { let _ = tx.send(Out::Text(err("host_unavailable"))); let _ = tx.send(Out::Close); let _ = writer.await; return; }
    let _ = tx.send(Out::Text(json!({"type": "ready", "role": c.role}).to_string()));

    while let Some(Ok(m)) = stream.next().await {
        let Message::Text(t) = m else { continue };
        // revocation takes effect on the next message
        if !still_valid(&s, &c) { break; }
        let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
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
