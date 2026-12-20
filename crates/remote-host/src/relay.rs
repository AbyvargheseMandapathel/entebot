//! A phone that cannot reach this computer directly asks Signal for a relay; Signal tells us with a grant.
//! We open `/relay`, and the phone and this computer run the same mutual authentication and end-to-end
//! encryption as on every other path. Signal forwards ciphertext and cannot read or alter it undetected.
//! Records travel as binary frames; the handshake is JSON text.
use crate::{Timing, dispatch, handshake, tls};
use anyhow::{Context, Result, anyhow, bail};
use axum::Router;
use ente_core::runtime::Runtime;
use ente_remote::{
    auth::host_challenge,
    frame::{Channel, Decoder, Frame},
    identity::Identity,
    rpc::{EventEnvelope, RpcRequest, RpcResponse},
    secure::{Channel as Secure, Ephemeral},
    ticket::TicketVerifier,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{sync::mpsc, task::{AbortHandle, JoinSet}};
use tokio_tungstenite::tungstenite::Message;

const MAX_SESSIONS: usize = 32;
const STEP: Duration = Duration::from_secs(10);

/// `wss://host/signal` -> `wss://host/relay`
pub fn relay_url(signal_url: &str) -> String {
    match signal_url.strip_suffix("/signal") { Some(base) => format!("{base}/relay"), None => format!("{}/relay", signal_url.trim_end_matches('/')) }
}

pub struct Job {
    pub url: String, pub grant: String, pub device: String, pub host_id: String, pub identity: Identity,
    pub verifier: Arc<TicketVerifier>, pub rt: Arc<Runtime>, pub api: Router, pub timing: Timing,
}

/// Live relay sessions of one Signal connection. Dropping it ends them all.
#[derive(Default)]
pub struct Sessions { set: JoinSet<()>, by_device: HashMap<String, AbortHandle> }
impl Sessions {
    pub fn start(&mut self, job: Job) {
        while self.set.try_join_next().is_some() {}
        self.by_device.retain(|_, h| !h.is_finished());
        if self.by_device.len() >= MAX_SESSIONS { eprintln!("remote: too many relay sessions, refusing one"); return; }
        let device = job.device.clone();
        if let Some(old) = self.by_device.remove(&device) { old.abort(); } // a phone's newer session replaces its older one
        let h = self.set.spawn(async move {
            if let Err(e) = serve(job).await { eprintln!("remote: relay session: {e:#}"); }
        });
        self.by_device.insert(device, h);
    }
}

async fn next_text(ws: &mut tls::Ws, what: &str) -> Result<Value> {
    tokio::time::timeout(STEP, async {
        while let Some(m) = ws.next().await {
            if let Message::Text(t) = m? { return Ok(serde_json::from_str(&t)?); }
        }
        bail!("closed while waiting for {what}")
    }).await.map_err(|_| anyhow!("timed out waiting for {what}"))?
}

async fn serve(j: Job) -> Result<()> {
    let mut ws = tls::connect(&j.url).await?;
    ws.send(Message::Text(json!({"grant": j.grant}).to_string().into())).await?;
    // Signal says `ready` once the phone is there too (it waits up to the grant's 20 s).
    let first = tokio::time::timeout(Duration::from_secs(25), async {
        while let Some(m) = ws.next().await { if let Message::Text(t) = m? { return Ok::<Value, anyhow::Error>(serde_json::from_str(&t)?); } }
        bail!("closed before the phone arrived")
    }).await.map_err(|_| anyhow!("the phone never arrived"))??;
    if first["type"] != "ready" { bail!("relay refused: {first}"); }

    let eph = Ephemeral::generate();
    let (ch, nonce) = host_challenge(&eph.public());
    ws.send(Message::Text(json!({"t": "challenge", "c": ch}).to_string().into())).await?;
    let auth = next_text(&mut ws, "the phone's authentication").await?;
    if auth["t"] != "auth" { bail!("expected authentication, got {}", auth["t"]); }
    let mut chan = match handshake(&j.identity, &j.host_id, &j.verifier, nonce, eph, &auth) {
        Ok((reply, chan)) => { ws.send(Message::Text(json!({"t": "host_auth", "a": reply}).to_string().into())).await?; chan }
        Err(e) => { let _ = ws.send(Message::Text(json!({"t": "refused"}).to_string().into())).await; bail!("phone {} refused: {e}", j.device); }
    };

    let (mut sink, mut stream) = ws.split();
    let mut events = j.rt.events.subscribe();
    let (tx, mut rx) = mpsc::unbounded_channel::<RpcResponse>();
    let mut seq = 0u64;
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + j.timing.ping, j.timing.ping);
    let mut last_seen = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if last_seen.elapsed() > j.timing.idle { bail!("the relay went silent"); }
                sink.send(Message::Ping(Vec::new().into())).await?;
            }
            m = stream.next() => {
                let Some(m) = m else { return Ok(()) };
                last_seen = tokio::time::Instant::now();
                match m? {
                    Message::Binary(rec) => {
                        let mut dec = Decoder::default();
                        dec.push(&chan.open(&rec).map_err(|e| anyhow!("{e}"))?); // a bad record ends the session; the phone reconnects
                        let f = dec.next_frame().map_err(|e| anyhow!("{e}"))?.context("short frame")?;
                        if f.channel == Channel::Rpc {
                            let (api, tx) = (j.api.clone(), tx.clone());
                            tokio::spawn(async move {
                                let resp = match serde_json::from_slice::<RpcRequest>(&f.payload) {
                                    Ok(r) => dispatch(&api, r).await,
                                    Err(_) => RpcResponse { id: 0, status: 400, body: json!("bad request") },
                                };
                                let _ = tx.send(resp);
                            });
                        }
                    }
                    Message::Close(_) => return Ok(()),
                    _ => {}
                }
            }
            r = rx.recv() => {
                let Some(resp) = r else { continue };
                send(&mut sink, &mut chan, Frame::new(Channel::Rpc, serde_json::to_vec(&resp)?)).await?;
            }
            ev = events.recv() => {
                let Ok(ev) = ev else { continue };
                let Ok(event) = serde_json::to_value(&ev) else { continue };
                seq += 1;
                send(&mut sink, &mut chan, Frame::new(Channel::Events, serde_json::to_vec(&EventEnvelope { seq, event })?)).await?;
            }
        }
    }
}

async fn send(sink: &mut futures_util::stream::SplitSink<tls::Ws, Message>, chan: &mut Secure, f: Frame) -> Result<()> {
    let rec = chan.seal(&f.encode()?).map_err(|e| anyhow!("{e}"))?;
    sink.send(Message::Binary(rec.into())).await?;
    Ok(())
}
