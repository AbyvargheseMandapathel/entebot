//! Mutual authentication on the `rpc` channel, run before anything else is trusted.
//!
//! 1. host   -> client: `Challenge { nonce }`
//! 2. client -> host:   `ClientAuth { ticket, device_pub, sig }`  (device key signs the transcript)
//! 3. host verifies the ticket (account-service signature, epoch, host, device binding)
//! 4. host   -> client: `HostAuth { host_pub, sig }`               (host key signs the transcript)
//! 5. client checks the host key against the fingerprint pinned at pairing.
//!
//! The transcript covers the nonce, the ticket hash and both transport fingerprints (DTLS
//! fingerprints, or relay keys), so a middleman that substitutes either one fails here.
use crate::identity::{self, Identity, b64, fingerprint, unb64};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AuthError {
    #[error("malformed message")]
    Malformed,
    #[error("ticket rejected: {0}")]
    Ticket(String),
    #[error("ticket is not for this device key")]
    DeviceMismatch,
    #[error("ticket is not for this host")]
    HostMismatch,
    #[error("bad signature")]
    BadSignature,
    #[error("host key does not match the pinned fingerprint")]
    PinMismatch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side { Client = 1, Host = 2 }

/// What the account service vouches for in a ticket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claims {
    pub host: String,
    pub role: String,
    pub epoch: u64,
    /// base64url SHA-256 of the device public key the ticket was issued to
    pub device_fp: String,
}

/// Verifies a ticket (ES256 signature, expiry, revocation epoch). The real implementation
/// lives with the account-service keys; tests use a table.
pub trait TicketCheck { fn check(&self, ticket: &str) -> Result<Claims, AuthError>; }

#[derive(Serialize, Deserialize)]
pub struct Challenge { pub nonce: String, /// host's ephemeral X25519 public key
    pub eph: String }
#[derive(Serialize, Deserialize)]
pub struct ClientAuth { pub ticket: String, pub device_pub: String, pub sig: String, /// phone's ephemeral X25519 public key
    pub eph: String }
#[derive(Serialize, Deserialize)]
pub struct HostAuth { pub host_pub: String, pub sig: String }

/// Both transport fingerprints, 32 bytes each.
#[derive(Clone, Copy)]
pub struct Binding { pub client: [u8; 32], pub host: [u8; 32] }

fn transcript(side: Side, nonce: &[u8], ticket: &str, b: &Binding) -> Vec<u8> {
    let mut t = b"kochukunj-remote-auth-v1".to_vec();
    t.push(side as u8); // a signature for one side can never be replayed as the other
    t.extend_from_slice(nonce);
    t.extend_from_slice(&Sha256::digest(ticket.as_bytes()));
    t.extend_from_slice(&b.client);
    t.extend_from_slice(&b.host);
    t
}

pub fn host_challenge(host_eph: &[u8; 32]) -> (Challenge, [u8; 32]) {
    let mut n = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut n);
    (Challenge { nonce: b64(&n), eph: b64(host_eph) }, n)
}

pub fn client_auth(device: &Identity, ticket: &str, ch: &Challenge, b: &Binding) -> Result<ClientAuth, AuthError> {
    let nonce = unb64(&ch.nonce).ok_or(AuthError::Malformed)?;
    let sig = device.sign(&transcript(Side::Client, &nonce, ticket, b));
    Ok(ClientAuth { ticket: ticket.into(), device_pub: b64(&device.public_bytes()), sig: b64(&sig), eph: b64(&b.client) })
}

/// Host side: verify the phone, then answer with the host's own signature.
pub fn host_respond(host: &Identity, host_id: &str, nonce: &[u8; 32], b: &Binding, checker: &dyn TicketCheck, msg: &ClientAuth)
    -> Result<(HostAuth, Claims), AuthError> {
    let claims = checker.check(&msg.ticket)?;
    if claims.host != host_id { return Err(AuthError::HostMismatch); }
    let dev = unb64(&msg.device_pub).ok_or(AuthError::Malformed)?;
    if b64(&fingerprint(&dev)) != claims.device_fp { return Err(AuthError::DeviceMismatch); }
    let sig = unb64(&msg.sig).ok_or(AuthError::Malformed)?;
    identity::verify(&dev, &transcript(Side::Client, nonce, &msg.ticket, b), &sig).map_err(|_| AuthError::BadSignature)?;
    let hsig = host.sign(&transcript(Side::Host, nonce, &msg.ticket, b));
    Ok((HostAuth { host_pub: b64(&host.public_bytes()), sig: b64(&hsig) }, claims))
}

/// Phone side: accept the host only if its key hashes to the pinned fingerprint.
pub fn client_finish(pinned_fp: &[u8; 32], ch: &Challenge, ticket: &str, b: &Binding, msg: &HostAuth) -> Result<(), AuthError> {
    let nonce = unb64(&ch.nonce).ok_or(AuthError::Malformed)?;
    let hp = unb64(&msg.host_pub).ok_or(AuthError::Malformed)?;
    if &fingerprint(&hp) != pinned_fp { return Err(AuthError::PinMismatch); }
    let sig = unb64(&msg.sig).ok_or(AuthError::Malformed)?;
    identity::verify(&hp, &transcript(Side::Host, &nonce, ticket, b), &sig).map_err(|_| AuthError::BadSignature)
}
