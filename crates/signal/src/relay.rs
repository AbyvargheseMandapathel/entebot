//! Encrypted relay fallback. When no direct path works, a phone asks Signal (over its authenticated `/signal`
//! connection) for a relay. Signal issues one single-use grant to each side, valid 20 seconds. Both open
//! `/relay`, present their grant in the first frame, and Signal then forwards frames between the two. It
//! never looks inside them: the peers run the same end-to-end handshake and encryption as on every other
//! path, so the relay sees only ciphertext and keeps nothing.
use crate::Signal;
use axum::extract::ws::{Message, WebSocket};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Mutex, atomic::{AtomicBool, AtomicU64, Ordering}}, sync::Arc, time::{Duration, Instant}};
use tokio::sync::{Notify, mpsc, oneshot};

pub const GRANT_TTL: Duration = Duration::from_secs(20);
/// A Team API frame is at most 1 MiB; the rest is the encryption overhead and framing.
pub const MAX_FRAME: usize = (1 << 20) + 1024;
const MAX_PENDING_PER_DEVICE: usize = 4;
const MAX_PENDING_TOTAL: usize = 10_000;
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);
/// Frames queued towards a slow peer before the sender is made to wait.
const QUEUE: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side { Phone, Host }

struct Grant { conn: String, side: Side, device: String, epoch: u64, expires: Instant }
struct Waiting { side: Side, tx: mpsc::Sender<Message>, peer: oneshot::Sender<mpsc::Sender<Message>> }

pub struct Issued { pub conn: String, pub phone: String, pub host: String }

#[derive(Default)]
pub struct Relay {
    disabled: AtomicBool,
    grants: Mutex<HashMap<String, Grant>>,
    waiting: Mutex<HashMap<String, Waiting>>,
    live: Mutex<HashMap<u64, (String, Arc<Notify>)>>,
    next: AtomicU64,
}

fn token() -> String { use rand::RngCore; let mut b = [0u8; 32]; rand::rngs::OsRng.fill_bytes(&mut b); B64.encode(b) }

impl Relay {
    /// Private mode: no relay at all.
    pub fn set_enabled(&self, on: bool) { self.disabled.store(!on, Ordering::Relaxed); }
    pub fn enabled(&self) -> bool { !self.disabled.load(Ordering::Relaxed) }

    /// One grant per side for a new connection. Refuses when this phone already has several waiting.
    pub fn issue(&self, device: &str, epoch: u64) -> Result<Issued, &'static str> {
        let now = Instant::now();
        let mut g = self.grants.lock().unwrap();
        g.retain(|_, x| x.expires > now);
        if g.len() >= MAX_PENDING_TOTAL { return Err("busy"); }
        if g.values().filter(|x| x.device == device && x.side == Side::Phone).count() >= MAX_PENDING_PER_DEVICE { return Err("too_many_relays"); }
        let (conn, phone, hostg) = (token(), token(), token());
        for (t, side) in [(&phone, Side::Phone), (&hostg, Side::Host)] {
            g.insert(t.clone(), Grant { conn: conn.clone(), side, device: device.into(), epoch, expires: now + GRANT_TTL });
        }
        Ok(Issued { conn, phone, host: hostg })
    }

    fn take(&self, grant: &str) -> Option<Grant> {
        let g = self.grants.lock().unwrap().remove(grant)?; // single use
        (g.expires > Instant::now()).then_some(g)
    }

    /// Close this phone's relays now (revocation).
    pub fn kick(&self, device: &str) {
        for (d, n) in self.live.lock().unwrap().values() { if d == device { n.notify_one(); } }
    }
}

fn say(v: Value) -> Message { Message::Text(v.to_string().into()) }

pub async fn handle(s: Arc<Signal>, sock: WebSocket) {
    let (mut sink, mut stream) = sock.split();
    let first = tokio::time::timeout(FIRST_FRAME_TIMEOUT, async {
        while let Some(Ok(m)) = stream.next().await { if let Message::Text(t) = m { return Some(t.to_string()); } }
        None
    }).await.ok().flatten();
    let grant = first.and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["grant"].as_str().map(String::from)).and_then(|g| s.relay.take(&g));
    let Some(g) = grant else {
        let _ = sink.send(say(json!({"type": "error", "code": "bad_grant"}))).await;
        let _ = sink.send(Message::Close(None)).await;
        return;
    };
    if !s.relay.enabled() || !s.device_valid(&g.device, g.epoch) {
        let _ = sink.send(say(json!({"type": "error", "code": "refused"}))).await;
        let _ = sink.send(Message::Close(None)).await;
        return;
    }

    // Meet the other side. Whoever arrives first waits (until its grant would have expired) for the second.
    let (tx, mut rx) = mpsc::channel::<Message>(QUEUE);
    enum Meet { Joined(mpsc::Sender<Message>), Wait(oneshot::Receiver<mpsc::Sender<Message>>), Clash }
    let meet = {
        let mut w = s.relay.waiting.lock().unwrap();
        match w.remove(&g.conn) {
            Some(o) if o.side != g.side => { let _ = o.peer.send(tx.clone()); Meet::Joined(o.tx) }
            Some(_) => Meet::Clash,
            None => { let (ptx, prx) = oneshot::channel(); w.insert(g.conn.clone(), Waiting { side: g.side, tx: tx.clone(), peer: ptx }); Meet::Wait(prx) }
        }
    };
    let peer = match meet {
        Meet::Joined(p) => Some(p),
        Meet::Wait(rx) => {
            let got = tokio::time::timeout(GRANT_TTL, rx).await.ok().and_then(|r| r.ok());
            if got.is_none() { s.relay.waiting.lock().unwrap().remove(&g.conn); }
            got
        }
        Meet::Clash => None,
    };
    let Some(peer) = peer else {
        let _ = sink.send(say(json!({"type": "error", "code": "peer_timeout"}))).await;
        let _ = sink.send(Message::Close(None)).await;
        return;
    };
    if sink.send(say(json!({"type": "ready"}))).await.is_err() { let _ = peer.try_send(Message::Close(None)); return; }

    let id = s.relay.next.fetch_add(1, Ordering::Relaxed);
    let kill = Arc::new(Notify::new());
    s.relay.live.lock().unwrap().insert(id, (g.device.clone(), kill.clone()));

    let timing = *s.timing.read().unwrap();
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + timing.ping, timing.ping);
    let mut last_seen = tokio::time::Instant::now();
    loop {
        tokio::select! {
            m = stream.next() => {
                let Some(Ok(m)) = m else { break };
                last_seen = tokio::time::Instant::now();
                match m {
                    Message::Text(_) | Message::Binary(_) => {
                        if !s.device_valid(&g.device, g.epoch) { break; } // revocation also lands on the next frame
                        if peer.send(m).await.is_err() { break; }
                    }
                    Message::Close(_) => break,
                    _ => {} // ping and pong only show the link is alive
                }
            }
            out = rx.recv() => match out {
                Some(Message::Close(_)) | None => break, // the other side left
                Some(m) => { if sink.send(m).await.is_err() { break; } }
            },
            _ = kill.notified() => break,
            _ = tick.tick() => {
                if last_seen.elapsed() > timing.idle { break; }
                if sink.send(Message::Ping(Vec::new().into())).await.is_err() { break; }
            }
        }
    }
    s.relay.live.lock().unwrap().remove(&id);
    let _ = peer.try_send(Message::Close(None)); // tell the other side; a stuck peer falls to its idle timeout
    let _ = sink.send(Message::Close(None)).await;
}
