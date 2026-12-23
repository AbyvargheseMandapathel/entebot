//! Desktop side of Ente Remote. One outbound connection to Signal; for each phone that joins:
//! mutual authentication, an end-to-end encrypted channel, then allowlisted RPC into the local
//! API and a stream of runtime events. Nothing listens on the network.
pub mod policy;
pub mod tls;
mod relay;
pub mod push;
mod session;
pub mod rtc;

use anyhow::{Context, Result, anyhow, bail};
use axum::{Router, body::{Body, to_bytes}, http::Request};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ente_core::runtime::Runtime;
use ente_remote::{
    auth::{Binding, ClientAuth, host_challenge, host_respond},
    frame::{Channel, Decoder, Frame},
    identity::Identity,
    rpc::{EventEnvelope, RpcRequest, RpcResponse},
    secure::{Channel as Secure, Ephemeral},
    ticket::{EpochSource, HostTicketCheck, Jwks, TicketVerifier},
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

/// What the desktop UI shows about the link to Signal.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LinkStatus { Connecting, Online, Offline { error: String } }
pub type Status = Arc<std::sync::Mutex<LinkStatus>>;
pub fn new_status() -> Status { Arc::new(std::sync::Mutex::new(LinkStatus::Offline { error: String::new() })) }
fn set(s: &Status, v: LinkStatus) { *s.lock().unwrap() = v; }

fn http_client() -> reqwest::Client { tls::http_client() }

pub async fn email_start(account_url: &str, email: &str) -> Result<()> {
    tls::check_secure(account_url, "http")?;
    http_client().post(format!("{account_url}/v1/auth/email/start")).json(&json!({"email": email})).send().await?.error_for_status()?;
    Ok(())
}
/// Returns the account session on success.
pub async fn email_verify(account_url: &str, email: &str, code: &str) -> Result<String> {
    tls::check_secure(account_url, "http")?;
    let r = http_client().post(format!("{account_url}/v1/auth/email/verify")).json(&json!({"email": email, "code": code})).send().await?;
    if r.status() == 401 { bail!("That code is wrong or has expired."); }
    let v: Value = r.error_for_status()?.json().await?;
    Ok(v["session"].as_str().context("no session")?.into())
}
pub async fn devices(cfg: &Config) -> Result<Value> {
    Ok(http_client().get(format!("{}/v1/devices?host_id={}", cfg.account_url, enc(&cfg.host_id))).bearer_auth(&cfg.session).send().await?.error_for_status()?.json().await?)
}
pub async fn revoke_device(cfg: &Config, id: &str) -> Result<()> {
    http_client().delete(format!("{}/v1/devices/{id}", cfg.account_url)).bearer_auth(&cfg.session).send().await?.error_for_status()?;
    Ok(())
}

/// How often the desktop pings Signal, and how long without any sign of life before it calls the link dead and
/// reconnects. After Wi-Fi changes or a sleep, the old connection dies without a word; this finds out.
#[derive(Clone, Copy)]
pub struct Timing { pub ping: Duration, pub idle: Duration, pub max_retry: Duration }
impl Default for Timing { fn default() -> Self { Timing { ping: Duration::from_secs(15), idle: Duration::from_secs(40), max_retry: Duration::from_secs(30) } } }

const MAX_RPC_BODY: usize = 256 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub account_url: String,
    pub signal_url: String,
    pub host_id: String,
    /// account session of the signed-in desktop
    pub session: String,
    /// base64url Ed25519 secret. TODO: move to the OS credential store.
    pub identity_secret: String,
    /// direct path settings; the environment fills them in at enrolment
    #[serde(default)]
    pub rtc: rtc::RtcConfig,
}

impl Config {
    pub fn identity(&self) -> Result<Identity> {
        Identity::from_secret(&B64.decode(&self.identity_secret)?).map_err(|e| anyhow!("{e}"))
    }
    pub fn load(path: &std::path::Path) -> Result<Self> { Ok(serde_json::from_slice(&std::fs::read(path)?)?) }
    pub fn save(&self, path: &std::path::Path) -> Result<()> { Ok(std::fs::write(path, serde_json::to_vec_pretty(self)?)?) }
}

/// First run: create the host key and register it with the account service.
pub async fn enroll(account_url: &str, signal_url: &str, session: &str) -> Result<Config> {
    enroll_as(account_url, signal_url, session, Identity::generate()).await
}

/// Same, keeping an existing host key (signing in again keeps the same host and its paired phones).
pub async fn enroll_as(account_url: &str, signal_url: &str, session: &str, id: Identity) -> Result<Config> {
    tls::check_secure(account_url, "http")?;
    tls::check_secure(signal_url, "ws")?;
    let r: Value = http_client().post(format!("{account_url}/v1/hosts")).bearer_auth(session)
        .json(&json!({"host_pub": B64.encode(id.public_bytes())})).send().await?.error_for_status()?.json().await?;
    Ok(Config { account_url: account_url.into(), signal_url: signal_url.into(), session: session.into(),
        host_id: r["host_id"].as_str().context("no host_id")?.into(), identity_secret: B64.encode(id.secret_bytes()), rtc: rtc::RtcConfig::from_env() })
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The text of the QR code the desktop shows. The code is one-use and lasts two minutes.
pub async fn pairing_url(cfg: &Config) -> Result<String> { pairing_url_as(cfg, &cfg.account_url, &cfg.signal_url).await }

/// Same, when the phone reaches the services at different addresses than the desktop does
/// (development: the emulator sees this PC as 10.0.2.2).
pub async fn pairing_url_as(cfg: &Config, phone_account_url: &str, phone_signal_url: &str) -> Result<String> {
    let r: Value = http_client().post(format!("{}/v1/pair/code", cfg.account_url)).bearer_auth(&cfg.session)
        .json(&json!({"host_id": cfg.host_id})).send().await?.error_for_status()?.json().await?;
    Ok(format!("ente://pair?a={}&s={}&c={}&h={}&f={}", enc(phone_account_url), enc(phone_signal_url),
        enc(r["code"].as_str().context("no code")?), enc(&cfg.host_id), enc(r["host_fp"].as_str().context("no fp")?)))
}

/// Signal already checks revocation on every message; the host relies on that and on the
/// five-minute ticket life.
pub(crate) struct TrustSignal;
impl EpochSource for TrustSignal { fn min_epoch(&self, _: &str) -> Option<u64> { Some(0) } }

enum Dev {
    Challenged { nonce: [u8; 32], eph: Ephemeral },
    Secure { chan: Secure, seq: u64 },
}

type Sink = futures_util::stream::SplitSink<tls::Ws, Message>;
async fn to_dev(sink: &mut Sink, dev: &str, data: Value) -> Result<()> {
    sink.send(Message::Text(json!({"type": "msg", "to": dev, "data": data}).to_string().into())).await?;
    Ok(())
}
async fn send_frame(sink: &mut Sink, dev: &str, chan: &mut Secure, f: Frame) -> Result<()> {
    let rec = chan.seal(&f.encode()?)?;
    to_dev(sink, dev, json!({"t": "rec", "d": B64.encode(rec)})).await
}

/// Run forever, reconnecting with backoff.
pub async fn run(cfg: Config, rt: Arc<Runtime>, api: Router, status: Status) { run_timed(cfg, rt, api, status, Timing::default()).await }

pub async fn run_timed(cfg: Config, rt: Arc<Runtime>, api: Router, status: Status, timing: Timing) {
    // Ends with this task: aborting remote access stops the pushes too.
    struct Abort(tokio::task::JoinHandle<()>);
    impl Drop for Abort { fn drop(&mut self) { self.0.abort(); } }
    let _push = Abort(tokio::spawn(push::watch(cfg.clone(), rt.clone())));
    let mut wait = 1u64;
    loop {
        let started = std::time::Instant::now();
        set(&status, LinkStatus::Connecting);
        let end = connect_with(&cfg, &rt, &api, &status, timing).await;
        let error = match end { Ok(()) => "Disconnected from the relay.".to_string(), Err(e) => { eprintln!("remote: {e:#}"); e.to_string() } };
        set(&status, LinkStatus::Offline { error });
        if started.elapsed() > Duration::from_secs(60) { wait = 1; }
        tokio::time::sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(timing.max_retry.as_secs().max(1));
    }
}

/// One connection to Signal, until it drops.
pub async fn connect_once(cfg: &Config, rt: &Arc<Runtime>, api: &Router) -> Result<()> {
    connect_with(cfg, rt, api, &new_status(), Timing::default()).await
}

/// Like `connect_once` with explicit timing (tests use short intervals).
pub async fn connect_timed(cfg: &Config, rt: &Arc<Runtime>, api: &Router, timing: Timing) -> Result<()> {
    connect_with(cfg, rt, api, &new_status(), timing).await
}

async fn connect_with(cfg: &Config, rt: &Arc<Runtime>, api: &Router, status: &Status, timing: Timing) -> Result<()> {
    let http = http_client();
    let identity = cfg.identity()?;
    let jwks: Jwks = http.get(format!("{}/.well-known/jwks.json", cfg.account_url)).send().await?.error_for_status()?.json().await?;
    let verifier = Arc::new(TicketVerifier::from_jwks(&jwks).map_err(|e| anyhow!("{e}"))?);
    let t: Value = http.post(format!("{}/v1/ticket", cfg.account_url)).bearer_auth(&cfg.session).json(&json!({"host_id": cfg.host_id})).send().await?.error_for_status()?.json().await?;
    tls::check_secure(&cfg.account_url, "http")?;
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

    let mut events = rt.events.subscribe();
    let (rpc_tx, mut rpc_rx) = mpsc::unbounded_channel::<(String, RpcResponse)>();
    let mut devs: HashMap<String, Dev> = HashMap::new();
    let mut directs = rtc::Sessions::default();
    let (sig_tx, mut sig_rx) = mpsc::unbounded_channel::<(String, Value)>(); // answers from direct-path setup
    let mut relays = relay::Sessions::default(); // dropped with this connection, which ends them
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
                        if v["state"] == "joined" {
                            let eph = Ephemeral::generate();
                            let (ch, nonce) = host_challenge(&eph.public());
                            devs.insert(d.into(), Dev::Challenged { nonce, eph });
                            to_dev(&mut sink, d, json!({"t": "challenge", "c": ch})).await?;
                        } else { devs.remove(d); directs.stop(d); }
                    }
                    Some("turn") => turn = Some(v.clone()),
                    Some("relay_offer") => {
                        // A phone could not reach us directly. One path per session: it will not authenticate over Signal.
                        let (Some(d), Some(grant)) = (v["device"].as_str(), v["grant"].as_str()) else { continue };
                        devs.remove(d);
                        relays.start(relay::Job { url: relay::relay_url(&cfg.signal_url), grant: grant.into(), device: d.into(), host_id: cfg.host_id.clone(),
                            identity: cfg.identity()?, verifier: verifier.clone(), rt: rt.clone(), api: api.clone(), timing });
                    }
                    Some("msg") if v["data"]["t"] == "rtc_offer" => {
                        // The phone wants the direct path. One path per session: it will not authenticate over Signal.
                        let Some(d) = v["from"].as_str() else { continue };
                        devs.remove(d);
                        directs.start(rtc::Job { offer: v["data"]["sdp"].clone(), device: d.into(), host_id: cfg.host_id.clone(), identity: cfg.identity()?,
                            verifier: verifier.clone(), rt: rt.clone(), api: api.clone(), cfg: cfg.rtc.clone(), turn: turn.clone(), signal: sig_tx.clone() });
                    }
                    Some("msg") => {
                        let Some(d) = v["from"].as_str() else { continue };
                        let data = &v["data"];
                        match (devs.remove(d), data["t"].as_str()) {
                            (Some(Dev::Challenged { nonce, eph }), Some("auth")) => {
                                match handshake(&identity, &cfg.host_id, &verifier, nonce, eph, data) {
                                    Ok((reply, chan)) => {
                                        devs.insert(d.into(), Dev::Secure { chan, seq: 0 });
                                        to_dev(&mut sink, d, json!({"t": "host_auth", "a": reply})).await?;
                                    }
                                    Err(e) => { eprintln!("remote: phone {d} refused: {e}"); to_dev(&mut sink, d, json!({"t": "refused"})).await?; }
                                }
                            }
                            (Some(Dev::Secure { mut chan, seq }), Some("rec")) => {
                                match open_frame(&mut chan, data) {
                                    Ok(f) if f.channel == Channel::Rpc => {
                                        devs.insert(d.into(), Dev::Secure { chan, seq });
                                        let (api, tx, dev) = (api.clone(), rpc_tx.clone(), d.to_string());
                                        tokio::spawn(async move {
                                            let resp = match serde_json::from_slice::<RpcRequest>(&f.payload) {
                                                Ok(r) => dispatch(&api, r).await,
                                                Err(_) => RpcResponse { id: 0, status: 400, body: json!("bad request") },
                                            };
                                            let _ = tx.send((dev, resp));
                                        });
                                    }
                                    Ok(_) => { devs.insert(d.into(), Dev::Secure { chan, seq }); } // other channels: not used in v1
                                    Err(e) => eprintln!("remote: dropped phone {d}: {e}"), // key stays removed: it must reconnect
                                }
                            }
                            (other, _) => { if let Some(o) = other { devs.insert(d.into(), o); } }
                        }
                    }
                    _ => {}
                }
            }
            a = sig_rx.recv() => {
                let Some((d, data)) = a else { continue };
                to_dev(&mut sink, &d, data).await?;
            }
            r = rpc_rx.recv() => {
                let Some((d, resp)) = r else { continue };
                if let Some(Dev::Secure { chan, .. }) = devs.get_mut(&d) {
                    send_frame(&mut sink, &d, chan, Frame::new(Channel::Rpc, serde_json::to_vec(&resp)?)).await?;
                }
            }
            ev = events.recv() => {
                let Ok(ev) = ev else { continue }; // lagged: the phone refetches on its own
                let Ok(event) = serde_json::to_value(&ev) else { continue };
                for (d, dev) in devs.iter_mut() {
                    if let Dev::Secure { chan, seq } = dev {
                        *seq += 1;
                        let env = EventEnvelope { seq: *seq, event: event.clone() };
                        send_frame(&mut sink, d, chan, Frame::new(Channel::Events, serde_json::to_vec(&env)?)).await?;
                    }
                }
            }
        }
    }
}

pub(crate) fn handshake(id: &Identity, host_id: &str, verifier: &TicketVerifier, nonce: [u8; 32], eph: Ephemeral, data: &Value)
    -> Result<(ente_remote::auth::HostAuth, Secure)> {
    let msg: ClientAuth = serde_json::from_value(data["a"].clone())?;
    let client_pub: [u8; 32] = B64.decode(&msg.eph)?.try_into().map_err(|_| anyhow!("bad key"))?;
    let host_pub = eph.public();
    let bind = Binding { client: client_pub, host: host_pub };
    let check = HostTicketCheck { verifier, epochs: &TrustSignal };
    let (reply, _claims) = host_respond(id, host_id, &nonce, &bind, &check, &msg).map_err(|e| anyhow!("{e}"))?;
    let chan = eph.establish(&client_pub, &client_pub, &host_pub, false).map_err(|e| anyhow!("{e}"))?;
    Ok((reply, chan))
}

fn open_frame(chan: &mut Secure, data: &Value) -> Result<Frame> {
    let rec = B64.decode(data["d"].as_str().context("no record")?)?;
    let mut dec = Decoder::default();
    dec.push(&chan.open(&rec).map_err(|e| anyhow!("{e}"))?);
    dec.next_frame().map_err(|e| anyhow!("{e}"))?.context("short frame")
}

/// Run one allowlisted request against the local API, in process.
pub async fn dispatch(api: &Router, r: RpcRequest) -> RpcResponse {
    let fail = |status, m: &str| RpcResponse { id: r.id, status, body: json!(m) };
    if !policy::allowed(&r.method, &r.path) { return fail(403, "not available from a phone"); }
    push::note_phone_request(&r.method, &r.path);
    let body = match &r.body { Some(b) => serde_json::to_vec(b).unwrap_or_default(), None => vec![] };
    if body.len() > MAX_RPC_BODY { return fail(413, "too large"); }
    let Ok(req) = Request::builder().method(r.method.as_str()).uri(&r.path).header("content-type", "application/json").body(Body::from(body)) else { return fail(400, "bad request") };
    let resp = api.clone().oneshot(req).await.unwrap_or_else(|e| match e {}); // the router cannot fail
    let status = resp.status().as_u16();
    let bytes = to_bytes(resp.into_body(), 8 * 1024 * 1024).await.unwrap_or_default();
    let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()));
    RpcResponse { id: r.id, status, body }
}
