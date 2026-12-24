//! Loopback test client: a host and a phone talk over an in-memory pipe using the real
//! framing and authentication, with no sockets.
use kochukunj_remote::auth::*;
use kochukunj_remote::frame::{Channel, Decoder, Frame, FrameError, MAX_PAYLOAD};
use kochukunj_remote::identity::{Identity, b64, fingerprint};
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

struct Table(HashMap<String, Claims>);
impl TicketCheck for Table {
    fn check(&self, t: &str) -> Result<Claims, AuthError> { self.0.get(t).cloned().ok_or(AuthError::Ticket("unknown".into())) }
}

struct Pipe { io: DuplexStream, dec: Decoder }
impl Pipe {
    fn new(io: DuplexStream) -> Self { Pipe { io, dec: Decoder::default() } }
    async fn send<T: serde::Serialize>(&mut self, ch: Channel, m: &T) {
        let f = Frame::new(ch, serde_json::to_vec(m).unwrap());
        self.io.write_all(&f.encode().unwrap()).await.unwrap();
    }
    async fn recv(&mut self) -> Frame {
        loop {
            if let Some(f) = self.dec.next_frame().unwrap() { return f; }
            let mut b = [0u8; 7]; // tiny reads prove partial frames are handled
            let n = self.io.read(&mut b).await.unwrap();
            assert!(n > 0, "pipe closed");
            self.dec.push(&b[..n]);
        }
    }
    async fn recv_json<T: serde::de::DeserializeOwned>(&mut self) -> T { serde_json::from_slice(&self.recv().await.payload).unwrap() }
}

struct World { host: Identity, device: Identity, host_id: String, ticket: String, claims: Claims, bind: Binding }
fn world() -> World {
    let host = Identity::generate();
    let device = Identity::generate();
    let host_id = "host-1".to_string();
    let ticket = "ticket-abc".to_string();
    let claims = Claims { host: host_id.clone(), role: "full".into(), epoch: 1, device_fp: b64(&device.fingerprint()) };
    World { host, device, host_id, ticket, claims, bind: Binding { client: [7; 32], host: [9; 32] } }
}

/// Runs both sides; returns (host result, phone result).
async fn run(w: &World, ticket_table: HashMap<String, Claims>, phone_bind: Binding, pin: [u8; 32])
    -> (Result<Claims, AuthError>, Result<(), AuthError>) {
    let (a, b) = tokio::io::duplex(64);
    let (mut hp, mut cp) = (Pipe::new(a), Pipe::new(b));
    let checker = Table(ticket_table);
    let host = async {
        let (ch, nonce) = host_challenge(&w.bind.host);
        hp.send(Channel::Rpc, &ch).await;
        let msg: ClientAuth = hp.recv_json().await;
        match host_respond(&w.host, &w.host_id, &nonce, &w.bind, &checker, &msg) {
            Ok((reply, claims)) => { hp.send(Channel::Rpc, &reply).await; Ok(claims) }
            Err(e) => Err(e),
        }
    };
    let phone = async {
        let ch: Challenge = cp.recv_json().await;
        let msg = client_auth(&w.device, &w.ticket, &ch, &phone_bind).unwrap();
        cp.send(Channel::Rpc, &msg).await;
        // the host may refuse and close without answering
        let reply = tokio::time::timeout(std::time::Duration::from_millis(200), cp.recv_json::<HostAuth>()).await;
        match reply { Ok(r) => client_finish(&pin, &ch, &w.ticket, &phone_bind, &r), Err(_) => Err(AuthError::Malformed) }
    };
    tokio::join!(host, phone)
}

fn table(w: &World) -> HashMap<String, Claims> { HashMap::from([(w.ticket.clone(), w.claims.clone())]) }

#[tokio::test]
async fn handshake_succeeds() {
    let w = world();
    let (h, p) = run(&w, table(&w), w.bind, w.host.fingerprint()).await;
    assert_eq!(h.unwrap(), w.claims);
    p.unwrap();
}

#[tokio::test]
async fn wrong_pinned_host_key_is_refused_by_phone() {
    let w = world();
    let (_, p) = run(&w, table(&w), w.bind, Identity::generate().fingerprint()).await;
    assert_eq!(p, Err(AuthError::PinMismatch));
}

#[tokio::test]
async fn middleman_changing_transport_fingerprint_fails() {
    let w = world();
    // the phone saw a different host DTLS fingerprint than the host did
    let (h, p) = run(&w, table(&w), Binding { client: w.bind.client, host: [1; 32] }, w.host.fingerprint()).await;
    assert_eq!(h, Err(AuthError::BadSignature));
    assert!(p.is_err());
}

#[tokio::test]
async fn unknown_or_revoked_ticket_is_refused() {
    let w = world();
    let (h, _) = run(&w, HashMap::new(), w.bind, w.host.fingerprint()).await;
    assert!(matches!(h, Err(AuthError::Ticket(_))));
}

#[tokio::test]
async fn ticket_for_another_host_is_refused() {
    let w = world();
    let mut t = table(&w);
    t.get_mut(&w.ticket).unwrap().host = "other-host".into();
    let (h, _) = run(&w, t, w.bind, w.host.fingerprint()).await;
    assert_eq!(h, Err(AuthError::HostMismatch));
}

#[tokio::test]
async fn stolen_ticket_used_by_another_device_is_refused() {
    let mut w = world();
    w.device = Identity::generate(); // ticket was issued to a different device key
    let (h, _) = run(&w, { let mut t = table(&w); t.get_mut(&w.ticket).unwrap().device_fp = b64(&fingerprint(&[3; 32])); t }, w.bind, w.host.fingerprint()).await;
    assert_eq!(h, Err(AuthError::DeviceMismatch));
}

#[test]
fn host_and_client_signatures_are_not_interchangeable() {
    // a client signature over the transcript must not verify as the host's reply
    let w = world();
    let (ch, nonce) = host_challenge(&w.bind.host);
    let msg = client_auth(&w.device, &w.ticket, &ch, &w.bind).unwrap();
    let forged = HostAuth { host_pub: b64(&w.device.public_bytes()), sig: msg.sig };
    assert_eq!(client_finish(&w.device.fingerprint(), &ch, &w.ticket, &w.bind, &forged), Err(AuthError::BadSignature));
    let _ = nonce;
}

#[test]
fn frames_roundtrip_split_and_batched() {
    let a = Frame::new(Channel::Events, b"hello".to_vec());
    let b = Frame::new(Channel::Files, vec![1u8; 70_000]);
    let mut bytes = a.encode().unwrap();
    bytes.extend(b.encode().unwrap());
    let mut d = Decoder::default();
    let mut out = vec![];
    for chunk in bytes.chunks(3) { d.push(chunk); while let Some(f) = d.next_frame().unwrap() { out.push(f); } }
    assert_eq!(out, vec![a, b]);
}

#[test]
fn bad_channel_and_oversize_are_errors() {
    let mut d = Decoder::default();
    d.push(&[9, 0, 0, 0, 1, 0]);
    assert_eq!(d.next_frame(), Err(FrameError::BadChannel(9)));
    let mut d = Decoder::default();
    d.push(&[0, 0xff, 0xff, 0xff, 0xff]);
    assert!(matches!(d.next_frame(), Err(FrameError::TooLarge(_))));
    assert!(Frame::new(Channel::Rpc, vec![0; MAX_PAYLOAD + 1]).encode().is_err());
}
