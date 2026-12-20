//! One phone's authenticated, end-to-end encrypted session, independent of what carries the bytes
//! (Signal's relay socket or a WebRTC data channel). The carrier hands over text and binary messages
//! and takes them back; liveness (pings, idle limits) is the carrier's job and it ends the session by
//! closing the channels. The handshake is JSON text; every record after it is one binary message.
use crate::{dispatch, handshake};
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
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub enum Msg { Text(String), Binary(Vec<u8>) }

pub struct Ctx { pub device: String, pub host_id: String, pub identity: Identity, pub verifier: Arc<TicketVerifier>, pub rt: Arc<Runtime>, pub api: Router }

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
