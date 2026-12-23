use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("bad key bytes")]
    BadKey,
    #[error("bad signature")]
    BadSignature,
}

/// An Ed25519 identity. A host has one (created on first run); each paired phone has its own.
/// The caller stores `secret_bytes()` in the OS credential store; this crate never touches disk.
#[derive(Clone)]
pub struct Identity { key: SigningKey }

impl Identity {
    pub fn generate() -> Self { Identity { key: SigningKey::generate(&mut OsRng) } }
    pub fn from_secret(b: &[u8]) -> Result<Self, IdentityError> {
        let a: [u8; 32] = b.try_into().map_err(|_| IdentityError::BadKey)?;
        Ok(Identity { key: SigningKey::from_bytes(&a) })
    }
    pub fn secret_bytes(&self) -> [u8; 32] { self.key.to_bytes() }
    pub fn public_bytes(&self) -> [u8; 32] { self.key.verifying_key().to_bytes() }
    pub fn fingerprint(&self) -> [u8; 32] { fingerprint(&self.public_bytes()) }
    pub fn sign(&self, msg: &[u8]) -> [u8; 64] { self.key.sign(msg).to_bytes() }
}

/// SHA-256 of a public key. This is what QR codes carry and what phones pin.
pub fn fingerprint(public: &[u8]) -> [u8; 32] { Sha256::digest(public).into() }
pub fn fingerprint_string(fp: &[u8; 32]) -> String { B64.encode(fp) }

pub fn verify(public: &[u8], msg: &[u8], sig: &[u8]) -> Result<(), IdentityError> {
    let pk: [u8; 32] = public.try_into().map_err(|_| IdentityError::BadKey)?;
    let pk = VerifyingKey::from_bytes(&pk).map_err(|_| IdentityError::BadKey)?;
    let s: [u8; 64] = sig.try_into().map_err(|_| IdentityError::BadSignature)?;
    pk.verify(msg, &Signature::from_bytes(&s)).map_err(|_| IdentityError::BadSignature)
}

pub fn b64(b: &[u8]) -> String { B64.encode(b) }
pub fn unb64(s: &str) -> Option<Vec<u8>> { B64.decode(s).ok() }
