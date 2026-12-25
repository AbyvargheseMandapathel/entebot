//! One phone's authenticated, end-to-end encrypted session, independent of what carries the bytes
//! (Signal's relay socket or a WebRTC data channel). The carrier hands over text and binary messages
//! and takes them back; liveness (pings, idle limits) is the carrier's job and it ends the session by
//! closing the channels. The handshake is JSON text; every record after it is one binary message.
use crate::{policy, push};
use anyhow::{Context, Result, anyhow, bail};
use axum::{Router, body::{Body, to_bytes}, http::Request};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_core::runtime::Runtime;
use kochukunj_remote::{
    auth::{Binding, ClientAuth, HostAuth, host_challenge, host_respond},
    ticket::{EpochSource, HostTicketCheck},
    frame::{Channel, Decoder, Frame},
    identity::Identity,
    rpc::{EventEnvelope, RpcRequest, RpcResponse},
    secure::{Channel as Secure, Ephemeral},
    ticket::TicketVerifier,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub enum Msg { Text(String), Binary(Vec<u8>) }

pub struct Ctx { pub device: String, pub host_id: String, pub identity: Identity, pub verifier: Arc<TicketVerifier>, pub rt: Arc<Runtime>, pub api: Router }

static PHONES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// How many phones have an authenticated session right now, on any path.
pub fn phones_connected() -> usize { PHONES.load(std::sync::atomic::Ordering::Relaxed) }
struct Counted;
impl Counted { fn new() -> Self { PHONES.fetch_add(1, std::sync::atomic::Ordering::Relaxed); Counted } }
impl Drop for Counted { fn drop(&mut self) { PHONES.fetch_sub(1, std::sync::atomic::Ordering::Relaxed); } }

const STEP: Duration = Duration::from_secs(10);

fn text(v: Value) -> Msg { Msg::Text(v.to_string()) }

async fn next_text(inbox: &mut mpsc::Receiver<Msg>, what: &str) -> Result<Value> {
    tokio::time::timeout(STEP, async {
        while let Some(m) = inbox.recv().await {
            if let Msg::Text(t) = m { return Ok(serde_json::from_str(&t)?); }
        }
        bail!("closed while waiting for {what}")
    }).await.map_err(|_| anyhow!("timed out waiting for {what}"))?
}

pub async fn run_session(c: Ctx, mut inbox: mpsc::Receiver<Msg>, out: mpsc::Sender<Msg>) -> Result<()> {
    let closed = || anyhow!("the connection closed");
    let eph = Ephemeral::generate();
    let (ch, nonce) = host_challenge(&eph.public());
    out.send(text(json!({"t": "challenge", "c": ch}))).await.map_err(|_| closed())?;
    let auth = next_text(&mut inbox, "the phone's authentication").await?;
    if auth["t"] != "auth" { bail!("expected authentication, got {}", auth["t"]); }
    let mut chan = match handshake(&c.identity, &c.host_id, &c.verifier, nonce, eph, &auth) {
        Ok((reply, chan)) => { out.send(text(json!({"t": "host_auth", "a": reply}))).await.map_err(|_| closed())?; chan }
        Err(e) => { let _ = out.send(text(json!({"t": "refused"}))).await; bail!("phone {} refused: {e}", c.device); }
    };

    let _counted = Counted::new(); // until this session ends, however it ends
    let mut events = c.rt.events.subscribe();
    let (tx, mut rx) = mpsc::unbounded_channel::<RpcResponse>();
    let mut seq = 0u64;
    loop {
        tokio::select! {
            m = inbox.recv() => {
                let Some(m) = m else { return Ok(()) };
                let Msg::Binary(rec) = m else { continue };
                let mut dec = Decoder::default();
                dec.push(&chan.open(&rec).map_err(|e| anyhow!("{e}"))?); // a bad record ends the session; the phone reconnects
                let f = dec.next_frame().map_err(|e| anyhow!("{e}"))?.context("short frame")?;
                if f.channel == Channel::Rpc {
                    let (api, tx) = (c.api.clone(), tx.clone());
                    tokio::spawn(async move {
                        let resp = match serde_json::from_slice::<RpcRequest>(&f.payload) {
                            Ok(r) => dispatch(&api, r).await,
                            Err(_) => RpcResponse { id: 0, status: 400, body: json!("bad request") },
                        };
                        let _ = tx.send(resp);
                    });
                }
            }
            r = rx.recv() => {
                let Some(resp) = r else { continue };
                send(&out, &mut chan, Frame::new(Channel::Rpc, serde_json::to_vec(&resp)?)).await?;
            }
            ev = events.recv() => {
                let Ok(ev) = ev else { continue };
                let Ok(event) = serde_json::to_value(&ev) else { continue };
                seq += 1;
                send(&out, &mut chan, Frame::new(Channel::Events, serde_json::to_vec(&EventEnvelope { seq, event })?)).await?;
            }
        }
    }
}

async fn send(out: &mpsc::Sender<Msg>, chan: &mut Secure, f: Frame) -> Result<()> {
    let rec = chan.seal(&f.encode()?).map_err(|e| anyhow!("{e}"))?;
    out.send(Msg::Binary(rec)).await.map_err(|_| anyhow!("the connection closed"))
}

/// Signal already checks revocation on every message; the host relies on that and on the
/// five-minute ticket life.
struct TrustSignal;
impl EpochSource for TrustSignal { fn min_epoch(&self, _: &str) -> Option<u64> { Some(0) } }

/// Check the phone's ticket and signature, sign our side, and derive the encrypted channel.
fn handshake(id: &Identity, host_id: &str, verifier: &TicketVerifier, nonce: [u8; 32], eph: Ephemeral, data: &Value) -> Result<(HostAuth, Secure)> {
    let msg: ClientAuth = serde_json::from_value(data["a"].clone())?;
    let client_pub: [u8; 32] = B64.decode(&msg.eph)?.try_into().map_err(|_| anyhow!("bad key"))?;
    let host_pub = eph.public();
    let bind = Binding { client: client_pub, host: host_pub };
    let check = HostTicketCheck { verifier, epochs: &TrustSignal };
    let (reply, _claims) = host_respond(id, host_id, &nonce, &bind, &check, &msg).map_err(|e| anyhow!("{e}"))?;
    let chan = eph.establish(&client_pub, &client_pub, &host_pub, false).map_err(|e| anyhow!("{e}"))?;
    Ok((reply, chan))
}

const MAX_RPC_BODY: usize = 256 * 1024;

/// Run one allowlisted request against the local API, in process.
pub async fn dispatch(api: &Router, r: RpcRequest) -> RpcResponse {
    let fail = |status, m: &str| RpcResponse { id: r.id, status, body: json!(m) };
    if !policy::allowed(&r.method, &r.path) { return fail(403, "not available from a phone"); }
    push::note_phone_request(&r.method, &r.path);
    let body = match &r.body { Some(b) => serde_json::to_vec(b).unwrap_or_default(), None => vec![] };
    if body.len() > MAX_RPC_BODY { return fail(413, "too large"); }
    let Ok(req) = Request::builder().method(r.method.as_str()).uri(&r.path).header("content-type", "application/json").body(Body::from(body)) else { return fail(400, "bad request") };
    let resp = tower::ServiceExt::oneshot(api.clone(), req).await.unwrap_or_else(|e| match e {}); // the router cannot fail
    let status = resp.status().as_u16();
    let bytes = to_bytes(resp.into_body(), 8 * 1024 * 1024).await.unwrap_or_default();
    let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()));
    RpcResponse { id: r.id, status, body }
}
