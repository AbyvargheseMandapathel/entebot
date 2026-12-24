//! End-to-end encryption between phone and host, on top of whatever carries the bytes
//! (Signal's relay today, the WebSocket relay or a data channel later).
//!
//! Each side makes a fresh X25519 key. The two public keys are the `Binding` that the
//! authentication transcript signs, so a relay that swaps a key fails authentication.
//! HKDF-SHA256 turns the shared secret into two 32-byte keys (client->host, host->client);
//! every record is ChaCha20-Poly1305 with a 12-byte nonce of four zero bytes plus the record
//! counter. Counters must arrive in order: a replayed, dropped or reordered record is an error.
use chacha20poly1305::{ChaCha20Poly1305, Key, KeyInit, Nonce, aead::Aead};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SecureError {
    #[error("bad peer key")]
    BadKey,
    #[error("record failed authentication, was replayed or out of order")]
    BadRecord,
    #[error("too many records on one key")]
    Exhausted,
}

pub struct Ephemeral { secret: StaticSecret, public: [u8; 32] }
impl Ephemeral {
    pub fn generate() -> Self {
        Self::from_seed(StaticSecret::random_from_rng(OsRng).to_bytes())
    }
    /// Fixed key, for cross-language test vectors only. Never use a fixed seed for a real session.
    pub fn from_seed(seed: [u8; 32]) -> Self {
        let secret = StaticSecret::from(seed);
        let public = PublicKey::from(&secret).to_bytes();
        Ephemeral { secret, public }
    }
    pub fn public(&self) -> [u8; 32] { self.public }

    /// `is_client` picks which derived key sends and which receives.
    pub fn establish(self, peer: &[u8; 32], client_pub: &[u8; 32], host_pub: &[u8; 32], is_client: bool) -> Result<Channel, SecureError> {
        let shared = self.secret.diffie_hellman(&PublicKey::from(*peer));
        if !shared.was_contributory() { return Err(SecureError::BadKey); } // low-order point
        let mut info = b"kochukunj-remote-e2e-v1".to_vec();
        info.extend_from_slice(client_pub);
        info.extend_from_slice(host_pub);
        let mut okm = [0u8; 64];
        Hkdf::<Sha256>::new(None, shared.as_bytes()).expand(&info, &mut okm).expect("64 bytes is a valid length");
        let (c2h, h2c) = (Key::from_slice(&okm[..32]), Key::from_slice(&okm[32..]));
        let (send, recv) = if is_client { (c2h, h2c) } else { (h2c, c2h) };
        Ok(Channel { send: ChaCha20Poly1305::new(send), recv: ChaCha20Poly1305::new(recv), send_n: 0, recv_n: 0 })
    }
}

pub struct Channel { send: ChaCha20Poly1305, recv: ChaCha20Poly1305, send_n: u64, recv_n: u64 }

fn nonce(n: u64) -> Nonce {
    let mut b = [0u8; 12];
    b[4..].copy_from_slice(&n.to_be_bytes());
    *Nonce::from_slice(&b)
}

impl Channel {
    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, SecureError> {
        if self.send_n == u64::MAX { return Err(SecureError::Exhausted); }
        let ct = self.send.encrypt(&nonce(self.send_n), plaintext).map_err(|_| SecureError::BadRecord)?;
        self.send_n += 1;
        Ok(ct)
    }
    pub fn open(&mut self, record: &[u8]) -> Result<Vec<u8>, SecureError> {
        let pt = self.recv.decrypt(&nonce(self.recv_n), record).map_err(|_| SecureError::BadRecord)?;
        self.recv_n += 1; // only advances on success, so a bad record never desynchronises
        Ok(pt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair() -> (Channel, Channel) {
        let (c, h) = (Ephemeral::generate(), Ephemeral::generate());
        let (cp, hp) = (c.public(), h.public());
        (c.establish(&hp, &cp, &hp, true).unwrap(), h.establish(&cp, &cp, &hp, false).unwrap())
    }
    #[test]
    fn both_directions_roundtrip() {
        let (mut c, mut h) = pair();
        for i in 0..3u8 {
            assert_eq!(h.open(&c.seal(&[i; 5]).unwrap()).unwrap(), vec![i; 5]);
            assert_eq!(c.open(&h.seal(b"back").unwrap()).unwrap(), b"back");
        }
    }
    #[test]
    fn replay_reorder_tamper_and_wrong_direction_fail() {
        let (mut c, mut h) = pair();
        let (r0, r1) = (c.seal(b"a").unwrap(), c.seal(b"b").unwrap());
        assert!(h.open(&r1).is_err(), "out of order");
        assert_eq!(h.open(&r0).unwrap(), b"a");
        assert!(h.open(&r0).is_err(), "replay");
        let mut bad = r1.clone(); bad[0] ^= 1;
        assert!(h.open(&bad).is_err(), "tamper");
        assert_eq!(h.open(&r1).unwrap(), b"b", "still in sync after rejected records");
        let mine = h.seal(b"x").unwrap();
        assert!(h.open(&mine).is_err(), "own record is not valid for receiving");
    }
    #[test]
    fn a_relay_swapping_keys_derives_different_keys() {
        let (c, h, m) = (Ephemeral::generate(), Ephemeral::generate(), Ephemeral::generate());
        let (cp, hp, mp) = (c.public(), h.public(), m.public());
        let mut cc = c.establish(&mp, &cp, &hp, true).unwrap(); // phone was given the middleman's key
        let mut hc = h.establish(&cp, &cp, &hp, false).unwrap();
        assert!(hc.open(&cc.seal(b"secret").unwrap()).is_err());
    }
    #[test]
    fn low_order_peer_key_is_refused() {
        let e = Ephemeral::generate();
        let p = e.public();
        assert_eq!(e.establish(&[0u8; 32], &p, &p, true).err(), Some(SecureError::BadKey));
    }
}
