//! Prints fixed test vectors so other implementations (the Dart app) can be checked against Rust.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use kochukunj_remote::{auth::*, frame::{Channel, Frame}, identity::Identity, secure::Ephemeral};
fn main() {
    let device = Identity::from_secret(&[1u8; 32]).unwrap();
    let (ch, _nonce) = { let (mut c, n) = host_challenge(&[2u8; 32]); c.nonce = B64.encode([3u8; 32]); let _ = n; (c, [3u8; 32]) };
    let b = Binding { client: [4u8; 32], host: [2u8; 32] };
    let a = client_auth(&device, "ticket.abc.def", &ch, &b).unwrap();
    let frame = Frame::new(Channel::Rpc, b"{\"id\":1}".to_vec()).encode().unwrap();
    println!("{}", serde_json::json!({
        "device_secret": B64.encode([1u8; 32]), "device_public": B64.encode(device.public_bytes()),
        "device_fp": B64.encode(device.fingerprint()),
        "challenge": ch, "binding_client": B64.encode(b.client), "binding_host": B64.encode(b.host),
        "ticket": "ticket.abc.def", "client_sig": a.sig, "frame_hex": frame.iter().map(|x| format!("{x:02x}")).collect::<String>(),
    }));
    let (c, h) = (Ephemeral::from_seed([5; 32]), Ephemeral::from_seed([6; 32]));
    let (cp, hp) = (c.public(), h.public());
    let mut cc = c.establish(&hp, &cp, &hp, true).unwrap();
    let mut hc = h.establish(&cp, &cp, &hp, false).unwrap();
    println!("{}", serde_json::json!({
        "e2e_client_pub": B64.encode(cp), "e2e_host_pub": B64.encode(hp),
        "e2e_from_host": B64.encode(hc.seal(b"hello from host").unwrap()), "e2e_from_host_2": B64.encode(hc.seal(b"second").unwrap()),
        "e2e_from_client": B64.encode(cc.seal(b"hello from phone").unwrap()),
    }));
}
