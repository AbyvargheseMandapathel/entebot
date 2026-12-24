//! The desktop's connection to Signal. Signal introduces phones; each phone then talks to us over one of three
//! paths, all running the same session (`session::run_session`):
//! - Signal's own path: records wrapped in Signal messages (`{"t":"rec","d":base64}`), handled here;
//! - the encrypted relay (`relay`), when the phone asks Signal for one;
//! - a direct WebRTC channel (`rtc`), when the phone sends an offer.
use crate::{Config, LinkStatus, Status, Timing, relay, rtc, session::{Ctx, Msg, run_session}, set, tls};
use anyhow::{Result, anyhow, bail};
use axum::Router;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_core::runtime::Runtime;
use kochukunj_remote::ticket::{Jwks, TicketVerifier};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
use tokio::{sync::mpsc, task::{AbortHandle, JoinSet}};
use tokio_tungstenite::tungstenite::Message;

/// Messages queued towards one phone's session before it counts as stuck and is dropped.
const INBOX: usize = 64;

/// Sessions on Signal's own path, one per phone. Dropping this ends them all.
#[derive(Default)]
struct Sessions { set: JoinSet<()>, by_device: HashMap<String, (mpsc::Sender<Msg>, AbortHandle)> }

impl Sessions {
    /// A phone joined: start its session, which opens with the challenge. A newer join replaces an older session.
    fn start(&mut self, ctx: Ctx, out: mpsc::UnboundedSender<(String, Msg)>) {
        while self.set.try_join_next().is_some() {}
        self.stop(&ctx.device);
        let device = ctx.device.clone();
        let (in_tx, in_rx) = mpsc::channel(INBOX);
        let (o_tx, mut o_rx) = mpsc::channel::<Msg>(INBOX);
        let d = device.clone();
        let h = self.set.spawn(async move {
            // join, not select: what the session sends last (a refusal) still reaches the phone
            let forward = async { while let Some(m) = o_rx.recv().await { if out.send((d.clone(), m)).is_err() { break; } } };
            let (r, ()) = tokio::join!(run_session(ctx, in_rx, o_tx), forward);
            if let Err(e) = r { eprintln!("remote: phone {d}: {e:#}"); }
        });
        self.by_device.insert(device, (in_tx, h));
    }

    fn stop(&mut self, device: &str) { if let Some((_, h)) = self.by_device.remove(device) { h.abort(); } }

    /// A message from the phone. A session that has ended or cannot keep up is dropped; the phone reconnects.
    fn deliver(&mut self, device: &str, data: &Value) {
        let Some((tx, _)) = self.by_device.get(device) else { return };
        let msg = match (data["t"].as_str(), data["d"].as_str()) {
            (Some("rec"), Some(d)) => match B64.decode(d) { Ok(b) => Msg::Binary(b), Err(_) => { self.stop(device); return; } },
            _ => Msg::Text(data.to_string()),
        };
        if tx.try_send(msg).is_err() { self.stop(device); }
    }
}

fn to_phone(device: &str, m: Msg) -> Message {
    let data = match m {
        Msg::Text(t) => serde_json::from_str(&t).unwrap_or(Value::String(t)),
        Msg::Binary(b) => json!({"t": "rec", "d": B64.encode(b)}),
    };
    Message::Text(json!({"type": "msg", "to": device, "data": data}).to_string().into())
}

/// One connection to Signal, until it drops.
pub(crate) async fn connect(cfg: &Config, rt: &Arc<Runtime>, api: &Router, status: &Status, timing: Timing) -> Result<()> {
    let http = crate::account::http_client();
    let identity = cfg.identity()?;
    tls::check_secure(&cfg.account_url, "http")?;
    let jwks: Jwks = http.get(format!("{}/.well-known/jwks.json", cfg.account_url)).send().await?.error_for_status()?.json().await?;
    let verifier = Arc::new(TicketVerifier::from_jwks(&jwks).map_err(|e| anyhow!("{e}"))?);
    let t: Value = http.post(format!("{}/v1/ticket", cfg.account_url)).bearer_auth(&cfg.session).json(&json!({"host_id": cfg.host_id})).send().await?.error_for_status()?.json().await?;
    let ws = tls::connect(&cfg.signal_url).await?;
    let (mut sink, mut stream) = ws.split();
    sink.send(Message::Text(json!({"type": "hello", "ticket": t["ticket"]}).to_string().into())).await?;
    // `ready` carries TURN credentials when Signal has a TURN server; fresh ones arrive as `turn` before these run out.
    let mut turn: Option<Value> = match stream.next().await {
        Some(Ok(Message::Text(m))) => {
            let v: Value = serde_json::from_str(&m)?;
            if v["type"] != "ready" { bail!("signal refused the host: {v}"); }
            v.get("turn").filter(|t| t.is_object()).cloned()
        }
        other => bail!("signal refused the host: {other:?}"),
    };
    set(status, LinkStatus::Online);

    let ctx = |device: &str| Ctx { device: device.into(), host_id: cfg.host_id.clone(), identity: identity.clone(), verifier: verifier.clone(), rt: rt.clone(), api: api.clone() };
    // Each set ends its sessions when dropped, so they all end with this connection.
    let mut phones = Sessions::default();
    let mut directs = rtc::Sessions::default();
    let mut relays = relay::Sessions::default();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<(String, Msg)>(); // from sessions on Signal's path
    let (sig_tx, mut sig_rx) = mpsc::unbounded_channel::<(String, Value)>(); // answers from direct-path setup
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + timing.ping, timing.ping);
    let mut last_seen = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if last_seen.elapsed() > timing.idle { bail!("the connection to the relay went silent"); }
                sink.send(Message::Ping(Vec::new().into())).await?;
            }
            m = stream.next() => {
                let Some(Ok(m)) = m else { return Ok(()) };
                last_seen = tokio::time::Instant::now(); // any frame, a pong included, proves the relay is there
                let Message::Text(m) = m else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&m) else { continue };
                match v["type"].as_str() {
                    Some("peer") => {
                        let Some(d) = v["device"].as_str() else { continue };
                        if v["state"] == "joined" { phones.start(ctx(d), out_tx.clone()); } else { phones.stop(d); directs.stop(d); }
                    }
                    Some("turn") => turn = Some(v),
                    Some("relay_offer") => {
                        // A phone could not reach us directly. One path per session: it will not authenticate over Signal.
                        let (Some(d), Some(grant)) = (v["device"].as_str(), v["grant"].as_str()) else { continue };
                        phones.stop(d);
                        relays.start(relay::Job { ctx: ctx(d), url: relay::relay_url(&cfg.signal_url), grant: grant.into(), timing });
                    }
                    Some("msg") => {
                        let Some(d) = v["from"].as_str() else { continue };
                        if v["data"]["t"] == "rtc_offer" {
                            // The phone wants the direct path. One path per session: it will not authenticate over Signal.
                            phones.stop(d);
                            directs.start(rtc::Job { ctx: ctx(d), offer: v["data"]["sdp"].clone(), cfg: cfg.rtc.clone(), turn: turn.clone(), signal: sig_tx.clone() });
                        } else {
                            phones.deliver(d, &v["data"]);
                        }
                    }
                    _ => {}
                }
            }
            o = out_rx.recv() => {
                let Some((d, m)) = o else { continue };
                sink.send(to_phone(&d, m)).await?;
            }
            a = sig_rx.recv() => {
                let Some((d, data)) = a else { continue };
                sink.send(Message::Text(json!({"type": "msg", "to": d, "data": data}).to_string().into())).await?;
            }
        }
    }
}
