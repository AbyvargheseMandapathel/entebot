//! The direct path: a WebRTC data channel between the phone and this computer. Signal only carries the
//! offer and answer; after that the bytes go straight between the two (or through TURN, later) and never touch
//! Signal. The phone opens one data channel; on it runs the same mutual authentication and end-to-end
//! encryption as every other path (see `session`), so the transport is not trusted for anything.
//!
//! Setup is one offer and one answer, each carrying all its ICE candidates (no trickling), to keep the
//! Signal exchange to two messages.
use crate::session::{Ctx, Msg, run_session};
use anyhow::{Result, anyhow, bail};
use axum::Router;
use bytes::BytesMut;
use ente_core::runtime::Runtime;
use ente_remote::{identity::Identity, ticket::TicketVerifier};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{sync::mpsc, task::{AbortHandle, JoinSet}};
use webrtc::data_channel::{DataChannel, DataChannelEvent};
use webrtc::peer_connection::{
    PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder, RTCIceGatheringState, RTCIceServer,
    RTCPeerConnectionState, RTCSessionDescription,
};

const MAX_SESSIONS: usize = 32;
const SETUP: Duration = Duration::from_secs(20);

/// Where to listen for the direct path, and which STUN servers to ask for this computer's public address.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct RtcConfig {
    /// Local addresses to listen on, as `ip:port` (port 0 = any). Empty means this computer's LAN address.
    pub bind: Vec<String>,
    /// For example `stun:stun.example.com:3478`. None by default: nothing is asked of a third party unless set.
    pub stun: Vec<String>,
}

impl RtcConfig {
    pub fn from_env() -> Self {
        let list = |k: &str| std::env::var(k).ok().map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        RtcConfig { bind: list("ENTE_RTC_BIND"), stun: list("ENTE_STUN") }
    }
    fn bind_addrs(&self) -> Vec<String> {
        if !self.bind.is_empty() { return self.bind.clone(); }
        // the address the operating system would use to reach the internet; connecting a UDP socket sends nothing
        let ip = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| { s.connect("192.0.2.1:9")?; s.local_addr() }).map(|a| a.ip().to_string()).unwrap_or_else(|_| "127.0.0.1".into());
        vec![format!("{ip}:0")]
    }
}

pub struct Job {
    pub offer: Value, pub device: String, pub host_id: String, pub identity: Identity, pub verifier: Arc<TicketVerifier>,
    pub rt: Arc<Runtime>, pub api: Router, pub cfg: RtcConfig,
    /// TURN credentials from Signal: `{urls, username, credential}`
    pub turn: Option<Value>,
    /// Where the answer goes: `(device, message)` for Signal.
    pub signal: mpsc::UnboundedSender<(String, Value)>,
}

#[derive(Default)]
pub struct Sessions { set: JoinSet<()>, by_device: HashMap<String, (AbortHandle, tokio::sync::oneshot::Sender<()>)> }
impl Sessions {
    pub fn start(&mut self, job: Job) {
        while self.set.try_join_next().is_some() {}
        self.by_device.retain(|_, (h, _)| !h.is_finished());
        if self.by_device.len() >= MAX_SESSIONS { eprintln!("remote: too many direct sessions, refusing one"); return; }
        let device = job.device.clone();
        if let Some(old) = self.by_device.remove(&device) { let _ = old.1.send(()); }
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        let h = self.set.spawn(async move { if let Err(e) = serve(job, stop_rx).await { eprintln!("remote: direct session: {e:#}"); } });
        self.by_device.insert(device, (h, stop_tx));
    }

    /// The phone's Signal connection ended (it left, or was revoked: Signal closes a revoked phone's connection).
    /// Nothing else tells us, because on this path no bytes pass through Signal. A phone keeps Signal open while connected.
    pub fn stop(&mut self, device: &str) { if let Some((_, s)) = self.by_device.remove(device) { let _ = s.send(()); } } // the session closes its connection, so the phone sees it end
}

struct Handler { dc: mpsc::UnboundedSender<Arc<dyn DataChannel>>, gathered: mpsc::UnboundedSender<()>, state: mpsc::UnboundedSender<RTCPeerConnectionState> }
#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_gathering_state_change(&self, s: RTCIceGatheringState) { if s == RTCIceGatheringState::Complete { let _ = self.gathered.send(()); } }
    async fn on_connection_state_change(&self, s: RTCPeerConnectionState) { let _ = self.state.send(s); }
    async fn on_data_channel(&self, dc: Arc<dyn DataChannel>) { let _ = self.dc.send(dc); }
}

async fn serve(j: Job, mut stop: tokio::sync::oneshot::Receiver<()>) -> Result<()> {
    let runtime = webrtc::runtime::default_runtime().ok_or_else(|| anyhow!("no async runtime for WebRTC"))?;
    let (dc_tx, mut dc_rx) = mpsc::unbounded_channel();
    let (g_tx, mut g_rx) = mpsc::unbounded_channel();
    let (s_tx, mut s_rx) = mpsc::unbounded_channel();
    let mut conf = RTCConfigurationBuilder::new();
    let mut servers = vec![];
    if !j.cfg.stun.is_empty() { servers.push(RTCIceServer { urls: j.cfg.stun.clone(), ..Default::default() }); }
    if let Some(t) = &j.turn {
        let urls: Vec<String> = t["urls"].as_array().map(|a| a.iter().filter_map(|u| u.as_str().map(String::from)).collect()).unwrap_or_default();
        if let (false, Some(u), Some(c)) = (urls.is_empty(), t["username"].as_str(), t["credential"].as_str()) {
            servers.push(RTCIceServer { urls, username: u.into(), credential: c.into(), ..Default::default() });
        }
    }
    if !servers.is_empty() { conf = conf.with_ice_servers(servers); }
    let pc = PeerConnectionBuilder::new()
        .with_configuration(conf.build())
        .with_handler(Arc::new(Handler { dc: dc_tx, gathered: g_tx, state: s_tx }))
        .with_runtime(runtime)
        .with_udp_addrs(j.cfg.bind_addrs())
        .build().await?;

    let offer: RTCSessionDescription = serde_json::from_value(j.offer.clone()).map_err(|e| anyhow!("bad offer: {e}"))?;
    pc.set_remote_description(offer).await?;
    let answer = pc.create_answer(None).await?;
    pc.set_local_description(answer).await?;
    tokio::time::timeout(SETUP, g_rx.recv()).await.map_err(|_| anyhow!("ICE gathering did not finish"))?;
    let local = pc.local_description().await.ok_or_else(|| anyhow!("no local description"))?;
    let _ = j.signal.send((j.device.clone(), json!({"t": "rtc_answer", "sdp": local})));

    let dc = tokio::time::timeout(SETUP, dc_rx.recv()).await.map_err(|_| anyhow!("the phone never opened a channel"))?.ok_or_else(|| anyhow!("closed"))?;
    let (in_tx, in_rx) = mpsc::channel(64);
    let (out_tx, out_rx) = mpsc::channel(64);
    let ctx = Ctx { device: j.device, host_id: j.host_id, identity: j.identity, verifier: j.verifier, rt: j.rt, api: j.api };
    let r = tokio::select! {
        r = run_session(ctx, in_rx, out_tx) => r,
        r = pump(dc, in_tx, out_rx) => r,
        _ = &mut stop => Ok(()),
        r = async { while let Some(s) = s_rx.recv().await { if matches!(s, RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed) { bail!("the direct connection {s}"); } } Ok(()) } => r,
    };
    let _ = pc.close().await;
    r
}

async fn pump(dc: Arc<dyn DataChannel>, inbox: mpsc::Sender<Msg>, mut out: mpsc::Receiver<Msg>) -> Result<()> {
    let mut opened = false;
    loop {
        tokio::select! {
            ev = dc.poll() => match ev {
                Some(DataChannelEvent::OnOpen) => opened = true,
                Some(DataChannelEvent::OnMessage(m)) => {
                    let msg = if m.is_string { Msg::Text(String::from_utf8_lossy(&m.data).into()) } else { Msg::Binary(m.data.to_vec()) };
                    if inbox.send(msg).await.is_err() { return Ok(()); }
                }
                Some(DataChannelEvent::OnClose) | None => return Ok(()),
                _ => {}
            },
            o = out.recv(), if opened => {
                let Some(o) = o else { return Ok(()) };
                match o { Msg::Text(t) => dc.send_text(&t).await?, Msg::Binary(b) => dc.send(BytesMut::from(&b[..])).await? }
            }
        }
    }
}
