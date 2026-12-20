//! A phone that cannot reach this computer directly asks Signal for a relay; Signal tells us with a grant.
//! We open `/relay`, and the phone and this computer run the same mutual authentication and end-to-end
//! encryption as on every other path. Signal forwards ciphertext and cannot read or alter it undetected.
//! Records travel as binary frames; the handshake is JSON text.
use crate::{session::{Ctx, Msg, run_session}, tls, Timing};
use anyhow::{Result, anyhow, bail};
use axum::Router;
use ente_core::runtime::Runtime;
use ente_remote::{identity::Identity, ticket::TicketVerifier};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{sync::mpsc, task::{AbortHandle, JoinSet}};
use tokio_tungstenite::tungstenite::Message;

const MAX_SESSIONS: usize = 32;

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

/// Carry the session's messages over the relay socket, pinging it and giving up when it goes silent.
async fn pump(mut ws: tls::Ws, inbox: mpsc::Sender<Msg>, mut out: mpsc::Receiver<Msg>, timing: Timing) -> Result<()> {
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + timing.ping, timing.ping);
    let mut last_seen = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if last_seen.elapsed() > timing.idle { bail!("the relay went silent"); }
                ws.send(Message::Ping(Vec::new().into())).await?;
            }
            m = ws.next() => {
                let Some(m) = m else { return Ok(()) };
                last_seen = tokio::time::Instant::now();
                match m? {
                    Message::Text(t) => { if inbox.send(Msg::Text(t.to_string())).await.is_err() { return Ok(()); } }
                    Message::Binary(b) => { if inbox.send(Msg::Binary(b.to_vec())).await.is_err() { return Ok(()); } }
                    Message::Close(_) => return Ok(()),
                    _ => {}
                }
            }
            o = out.recv() => {
                let Some(o) = o else { return Ok(()) };
                ws.send(match o { Msg::Text(t) => Message::Text(t.into()), Msg::Binary(b) => Message::Binary(b.into()) }).await?;
            }
        }
    }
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

    let (in_tx, in_rx) = mpsc::channel(64);
    let (out_tx, out_rx) = mpsc::channel(64);
    let ctx = Ctx { device: j.device, host_id: j.host_id, identity: j.identity, verifier: j.verifier, rt: j.rt, api: j.api };
    tokio::select! {
        r = run_session(ctx, in_rx, out_tx) => r,
        r = pump(ws, in_tx, out_rx, j.timing) => r,
    }
}
