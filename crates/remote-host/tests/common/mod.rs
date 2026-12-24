//! A phone, as the app does it: Signal, mutual authentication, the encrypted channel, RPC.
#![allow(dead_code)]
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_remote::auth::*;
use kochukunj_remote::frame::{Channel, Decoder, Frame};
use kochukunj_remote::identity::Identity;
use kochukunj_remote::rpc::{EventEnvelope, RpcRequest, RpcResponse};
use kochukunj_remote::secure::{Channel as Secure, Ephemeral};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

pub type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
pub struct Phone { pub ws: Ws, pub chan: Secure, pub next: u64, pub events: Vec<EventEnvelope>, pub relay: bool, pub signal: Option<Ws>, pub rtc: Option<Rtc> }

pub async fn next_json(ws: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(5), ws.next()).await.expect("timed out") {
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).unwrap(),
            Some(Ok(_)) => {}
            _ => return json!({"type": "closed"}),
        }
    }
}

/// Connect to Signal and authenticate to the host. Err if Signal says the host is not there.
pub async fn handshake(signal_url: &str, ticket: &str, device: &Identity, pinned: [u8; 32]) -> Result<Phone, String> {
    let (mut ws, _) = connect_async(signal_url).await.map_err(|e| e.to_string())?;
    ws.send(Message::Text(json!({"type": "hello", "ticket": ticket}).to_string().into())).await.unwrap();
    let first = next_json(&mut ws).await;
    if first["type"] != "ready" { return Err(first.to_string()); }
    let m = next_json(&mut ws).await;
    if m["data"]["t"] != "challenge" { return Err(m.to_string()); }
    let ch: Challenge = serde_json::from_value(m["data"]["c"].clone()).unwrap();
    let eph = Ephemeral::generate();
    let host_pub: [u8; 32] = B64.decode(&ch.eph).unwrap().try_into().unwrap();
    let bind = Binding { client: eph.public(), host: host_pub };
    ws.send(Message::Text(json!({"type": "msg", "data": {"t": "auth", "a": client_auth(device, ticket, &ch, &bind).unwrap()}}).to_string().into())).await.unwrap();
    let m = next_json(&mut ws).await;
    let reply: HostAuth = serde_json::from_value(m["data"]["a"].clone()).map_err(|_| m.to_string())?;
    client_finish(&pinned, &ch, ticket, &bind, &reply).map_err(|e| e.to_string())?;
    let chan = eph.establish(&host_pub, &bind.client, &host_pub, true).unwrap();
    Ok(Phone { ws, chan, next: 0, events: vec![], relay: false, signal: None, rtc: None })
}

impl Phone {
    pub async fn rpc(&mut self, method: &str, path: &str, body: Option<Value>) -> RpcResponse {
        self.next += 1;
        let req = RpcRequest { id: self.next, method: method.into(), path: path.into(), body };
        let rec = self.chan.seal(&Frame::new(Channel::Rpc, serde_json::to_vec(&req).unwrap()).encode().unwrap()).unwrap();
        self.send_rec(rec).await;
        loop {
            let f = self.frame().await;
            match f.channel {
                Channel::Rpc => { let r: RpcResponse = serde_json::from_slice(&f.payload).unwrap(); assert_eq!(r.id, self.next); return r; }
                Channel::Events => self.events.push(serde_json::from_slice(&f.payload).unwrap()),
                _ => {}
            }
        }
    }
    pub async fn send_rec(&mut self, rec: Vec<u8>) {
        if let Some(r) = &self.rtc { r.out.send((false, rec)).await.unwrap(); return; }
        let m = if self.relay { Message::Binary(rec.into()) } else { Message::Text(json!({"type": "msg", "data": {"t": "rec", "d": B64.encode(rec)}}).to_string().into()) };
        self.ws.send(m).await.unwrap();
    }
    pub async fn frame(&mut self) -> Frame {
        let rec = if let Some(r) = &mut self.rtc {
            loop {
                let (text, b) = tokio::time::timeout(std::time::Duration::from_secs(5), r.inbox.recv()).await.expect("timed out").expect("direct channel closed");
                if !text { break b; }
            }
        } else if self.relay {
            loop {
                match tokio::time::timeout(std::time::Duration::from_secs(5), self.ws.next()).await.expect("timed out") {
                    Some(Ok(Message::Binary(b))) => break b.to_vec(),
                    Some(Ok(_)) => {}
                    other => panic!("relay closed: {other:?}"),
                }
            }
        } else {
            let m = next_json(&mut self.ws).await;
            B64.decode(m["data"]["d"].as_str().expect("record")).unwrap()
        };
        let mut d = Decoder::default();
        d.push(&self.chan.open(&rec).unwrap());
        d.next_frame().unwrap().unwrap()
    }
}

/// Same, through the relay: ask Signal for a grant, open `/relay`, and authenticate over it.
pub async fn handshake_relay(signal_url: &str, ticket: &str, device: &Identity, pinned: [u8; 32]) -> Result<Phone, String> {
    let (mut sig, _) = connect_async(signal_url).await.map_err(|e| e.to_string())?;
    sig.send(Message::Text(json!({"type": "hello", "ticket": ticket}).to_string().into())).await.unwrap();
    let first = next_json(&mut sig).await;
    if first["type"] != "ready" { return Err(first.to_string()); }
    sig.send(Message::Text(json!({"type": "relay_request"}).to_string().into())).await.unwrap();
    let grant = loop {
        let m = next_json(&mut sig).await;
        match m["type"].as_str() { Some("relay_grant") => break m, Some("error") | Some("closed") => return Err(m.to_string()), _ => {} } // the host's challenge over Signal is ignored
    };
    let (mut ws, _) = connect_async(signal_url.replace("/signal", "/relay")).await.map_err(|e| e.to_string())?;
    ws.send(Message::Text(json!({"grant": grant["grant"]}).to_string().into())).await.unwrap();
    let ready = next_json(&mut ws).await;
    if ready["type"] != "ready" { return Err(ready.to_string()); }
    let m = next_json(&mut ws).await;
    if m["t"] != "challenge" { return Err(m.to_string()); }
    let ch: Challenge = serde_json::from_value(m["c"].clone()).unwrap();
    let eph = Ephemeral::generate();
    let host_pub: [u8; 32] = B64.decode(&ch.eph).unwrap().try_into().unwrap();
    let bind = Binding { client: eph.public(), host: host_pub };
    ws.send(Message::Text(json!({"t": "auth", "a": client_auth(device, ticket, &ch, &bind).unwrap()}).to_string().into())).await.unwrap();
    let m = next_json(&mut ws).await;
    let reply: HostAuth = serde_json::from_value(m["a"].clone()).map_err(|_| m.to_string())?;
    client_finish(&pinned, &ch, ticket, &bind, &reply).map_err(|e| e.to_string())?;
    let chan = eph.establish(&host_pub, &bind.client, &host_pub, true).unwrap();
    Ok(Phone { ws, chan, next: 0, events: vec![], relay: true, signal: Some(sig), rtc: None })
}

pub struct Rtc { pub out: tokio::sync::mpsc::Sender<(bool, Vec<u8>)>, pub inbox: tokio::sync::mpsc::Receiver<(bool, Vec<u8>)>, pub pc: Box<dyn std::any::Any + Send> }

struct H { g: tokio::sync::mpsc::UnboundedSender<()> }
#[async_trait::async_trait]
impl webrtc::peer_connection::PeerConnectionEventHandler for H {
    async fn on_ice_gathering_state_change(&self, s: webrtc::peer_connection::RTCIceGatheringState) {
        if s == webrtc::peer_connection::RTCIceGatheringState::Complete { let _ = self.g.send(()); }
    }
}

/// Same, over a WebRTC data channel: Signal carries the offer and answer, then the bytes go direct.
pub async fn handshake_rtc(signal_url: &str, ticket: &str, device: &Identity, pinned: [u8; 32]) -> Result<Phone, String> {
    use webrtc::data_channel::DataChannelEvent;
    use webrtc::peer_connection::*;
    let (mut sig, _) = connect_async(signal_url).await.map_err(|e| e.to_string())?;
    sig.send(Message::Text(json!({"type": "hello", "ticket": ticket}).to_string().into())).await.unwrap();
    let first = next_json(&mut sig).await;
    if first["type"] != "ready" { return Err(first.to_string()); }

    let (g_tx, mut g_rx) = tokio::sync::mpsc::unbounded_channel();
    let pc = PeerConnectionBuilder::new()
        .with_handler(std::sync::Arc::new(H { g: g_tx }))
        .with_runtime(webrtc::runtime::default_runtime().unwrap())
        .with_udp_addrs(vec!["127.0.0.1:0"])
        .build().await.map_err(|e| e.to_string())?;
    let dc = pc.create_data_channel("kochukunj", None).await.map_err(|e| e.to_string())?;
    let offer = pc.create_offer(None).await.map_err(|e| e.to_string())?;
    pc.set_local_description(offer).await.map_err(|e| e.to_string())?;
    tokio::time::timeout(std::time::Duration::from_secs(5), g_rx.recv()).await.map_err(|_| "gathering".to_string())?;
    let local = pc.local_description().await.unwrap();
    sig.send(Message::Text(json!({"type": "msg", "data": {"t": "rtc_offer", "sdp": local}}).to_string().into())).await.unwrap();
    let answer = loop {
        let m = next_json(&mut sig).await;
        match m["data"]["t"].as_str() { Some("rtc_answer") => break m, _ if m["type"] == "closed" || m["type"] == "error" => return Err(m.to_string()), _ => {} }
    };
    let answer: RTCSessionDescription = serde_json::from_value(answer["data"]["sdp"].clone()).map_err(|e| e.to_string())?;
    pc.set_remote_description(answer).await.map_err(|e| e.to_string())?;

    let (in_tx, in_rx) = tokio::sync::mpsc::channel::<(bool, Vec<u8>)>(64);
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<(bool, Vec<u8>)>(64);
    tokio::spawn(async move {
        let mut opened = false;
        loop {
            tokio::select! {
                ev = dc.poll() => match ev {
                    Some(DataChannelEvent::OnOpen) => opened = true,
                    Some(DataChannelEvent::OnMessage(m)) => { if in_tx.send((m.is_string, m.data.to_vec())).await.is_err() { break; } }
                    Some(DataChannelEvent::OnClose) | None => break,
                    _ => {}
                },
                o = out_rx.recv(), if opened => {
                    let Some((text, b)) = o else { break };
                    let _ = if text { dc.send_text(&String::from_utf8(b).unwrap()).await } else { dc.send(bytes::BytesMut::from(&b[..])).await };
                }
            }
        }
    });
    let mut link = Rtc { out: out_tx, inbox: in_rx, pc: Box::new(pc) };
    let text = async |l: &mut Rtc| -> Result<Value, String> {
        loop {
            let (is_text, b) = tokio::time::timeout(std::time::Duration::from_secs(8), l.inbox.recv()).await.map_err(|_| "timed out".to_string())?.ok_or("closed")?;
            if is_text { return serde_json::from_slice(&b).map_err(|e| e.to_string()); }
        }
    };
    let m = text(&mut link).await?;
    if m["t"] != "challenge" { return Err(m.to_string()); }
    let ch: Challenge = serde_json::from_value(m["c"].clone()).unwrap();
    let eph = Ephemeral::generate();
    let host_pub: [u8; 32] = B64.decode(&ch.eph).unwrap().try_into().unwrap();
    let bind = Binding { client: eph.public(), host: host_pub };
    link.out.send((true, json!({"t": "auth", "a": client_auth(device, ticket, &ch, &bind).unwrap()}).to_string().into_bytes())).await.unwrap();
    let m = text(&mut link).await?;
    let reply: HostAuth = serde_json::from_value(m["a"].clone()).map_err(|_| m.to_string())?;
    client_finish(&pinned, &ch, ticket, &bind, &reply).map_err(|e| e.to_string())?;
    let chan = eph.establish(&host_pub, &bind.client, &host_pub, true).unwrap();
    Ok(Phone { ws: sig, chan, next: 0, events: vec![], relay: false, signal: None, rtc: Some(link) })
}
