//! A phone, as the app does it: Signal, mutual authentication, the encrypted channel, RPC.
#![allow(dead_code)]
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ente_remote::auth::*;
use ente_remote::frame::{Channel, Decoder, Frame};
use ente_remote::identity::Identity;
use ente_remote::rpc::{EventEnvelope, RpcRequest, RpcResponse};
use ente_remote::secure::{Channel as Secure, Ephemeral};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

pub type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
pub struct Phone { pub ws: Ws, pub chan: Secure, pub next: u64, pub events: Vec<EventEnvelope>, pub relay: bool, pub signal: Option<Ws> }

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
    Ok(Phone { ws, chan, next: 0, events: vec![], relay: false, signal: None })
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
        let m = if self.relay { Message::Binary(rec.into()) } else { Message::Text(json!({"type": "msg", "data": {"t": "rec", "d": B64.encode(rec)}}).to_string().into()) };
        self.ws.send(m).await.unwrap();
    }
    pub async fn frame(&mut self) -> Frame {
        let rec = if self.relay {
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
    Ok(Phone { ws, chan, next: 0, events: vec![], relay: true, signal: Some(sig) })
}
