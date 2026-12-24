//! Connection tickets: short-lived ES256 tokens (JWS compact form) signed by the account
//! service. Signal and hosts verify them with the published public key (JWKS).
use crate::auth::{AuthError, Claims, TicketCheck};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey, signature::{Signer, Verifier}};
use p256::EncodedPoint;
use sha2::Digest;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub const TICKET_LIFETIME_SECS: u64 = 300;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TicketClaims {
    /// device id (role `full`) or host id (role `host`)
    pub sub: String,
    pub host: String,
    pub role: String,
    pub epoch: u64,
    /// base64url SHA-256 of the holder's public key
    pub dev: String,
    pub iat: u64,
    pub exp: u64,
}

pub fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Jwk { pub kty: String, pub crv: String, pub kid: String, pub alg: String, pub x: String, pub y: String }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Jwks { pub keys: Vec<Jwk> }

pub struct TicketSigner { key: SigningKey, kid: String }
impl TicketSigner {
    pub fn generate(kid: &str) -> Self { TicketSigner { key: SigningKey::random(&mut rand::rngs::OsRng), kid: kid.into() } }
    /// Rebuild a signer from its saved 32-byte secret. The key id comes from the public key, so a new key
    /// is never mistaken for the old one.
    pub fn from_secret(secret: &[u8]) -> Result<Self, AuthError> {
        let key = SigningKey::from_slice(secret).map_err(|_| AuthError::Malformed)?;
        let pt = key.verifying_key().to_encoded_point(false);
        let kid = B64.encode(&sha2::Sha256::digest(pt.as_bytes())[..8]);
        Ok(TicketSigner { key, kid })
    }
    pub fn secret_bytes(&self) -> Vec<u8> { self.key.to_bytes().to_vec() }
    pub fn sign(&self, c: &TicketClaims) -> String {
        let h = B64.encode(serde_json::json!({"alg": "ES256", "kid": self.kid, "typ": "kochukunj-ticket"}).to_string());
        let p = B64.encode(serde_json::to_vec(c).expect("claims serialize"));
        let sig: Signature = self.key.sign(format!("{h}.{p}").as_bytes());
        format!("{h}.{p}.{}", B64.encode(sig.to_bytes()))
    }
    pub fn jwks(&self) -> Jwks {
        let pt = self.key.verifying_key().to_encoded_point(false);
        Jwks { keys: vec![Jwk { kty: "EC".into(), crv: "P-256".into(), kid: self.kid.clone(), alg: "ES256".into(),
            x: B64.encode(pt.x().expect("x")), y: B64.encode(pt.y().expect("y")) }] }
    }
}

/// Which ticket subjects are still allowed. `None` means revoked or unknown.
pub trait EpochSource: Send + Sync { fn min_epoch(&self, sub: &str) -> Option<u64>; }

pub struct TicketVerifier { keys: Vec<(String, VerifyingKey)> }
impl TicketVerifier {
    pub fn from_jwks(j: &Jwks) -> Result<Self, AuthError> {
        let mut keys = vec![];
        for k in &j.keys {
            if k.kty != "EC" || k.crv != "P-256" { continue; }
            let x = B64.decode(&k.x).map_err(|_| AuthError::Malformed)?;
            let y = B64.decode(&k.y).map_err(|_| AuthError::Malformed)?;
            if x.len() != 32 || y.len() != 32 { return Err(AuthError::Malformed); }
            let pt = EncodedPoint::from_affine_coordinates(x.as_slice().into(), y.as_slice().into(), false);
            keys.push((k.kid.clone(), VerifyingKey::from_encoded_point(&pt).map_err(|_| AuthError::Malformed)?));
        }
        Ok(TicketVerifier { keys })
    }

    /// Signature, algorithm and expiry. Revocation is checked separately with an `EpochSource`.
    pub fn verify_at(&self, ticket: &str, at: u64) -> Result<TicketClaims, AuthError> {
        let bad = |m: &str| AuthError::Ticket(m.into());
        let mut it = ticket.split('.');
        let (h, p, s) = (it.next().ok_or(bad("format"))?, it.next().ok_or(bad("format"))?, it.next().ok_or(bad("format"))?);
        if it.next().is_some() { return Err(bad("format")); }
        let header: serde_json::Value = serde_json::from_slice(&B64.decode(h).map_err(|_| bad("header"))?).map_err(|_| bad("header"))?;
        if header["alg"] != "ES256" { return Err(bad("algorithm")); } // never trust "none" or others
        let kid = header["kid"].as_str().unwrap_or("");
        let key = &self.keys.iter().find(|(k, _)| k == kid).ok_or(bad("unknown key"))?.1;
        let sig = Signature::from_slice(&B64.decode(s).map_err(|_| bad("signature"))?).map_err(|_| bad("signature"))?;
        key.verify(format!("{h}.{p}").as_bytes(), &sig).map_err(|_| bad("signature"))?;
        let c: TicketClaims = serde_json::from_slice(&B64.decode(p).map_err(|_| bad("payload"))?).map_err(|_| bad("payload"))?;
        if at >= c.exp { return Err(bad("expired")); }
        if c.iat > at + 60 { return Err(bad("issued in the future")); }
        Ok(c)
    }

    pub fn verify(&self, ticket: &str, epochs: &dyn EpochSource) -> Result<TicketClaims, AuthError> {
        let c = self.verify_at(ticket, now())?;
        match epochs.min_epoch(&c.sub) {
            Some(min) if c.epoch >= min => Ok(c),
            _ => Err(AuthError::Ticket("revoked".into())),
        }
    }
}

/// What a host uses to check a phone's ticket during the auth handshake.
pub struct HostTicketCheck<'a> { pub verifier: &'a TicketVerifier, pub epochs: &'a dyn EpochSource }
impl TicketCheck for HostTicketCheck<'_> {
    fn check(&self, ticket: &str) -> Result<Claims, AuthError> {
        let c = self.verifier.verify(ticket, self.epochs)?;
        if c.role != "full" { return Err(AuthError::Ticket("not a device ticket".into())); }
        Ok(Claims { host: c.host, role: c.role, epoch: c.epoch, device_fp: c.dev })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Open;
    impl EpochSource for Open { fn min_epoch(&self, _: &str) -> Option<u64> { Some(0) } }
    fn claims(exp: u64) -> TicketClaims { TicketClaims { sub: "d".into(), host: "h".into(), role: "full".into(), epoch: 0, dev: "x".into(), iat: now(), exp } }

    #[test]
    fn sign_and_verify_roundtrip_and_expiry() {
        let s = TicketSigner::generate("k1");
        let v = TicketVerifier::from_jwks(&s.jwks()).unwrap();
        let c = claims(now() + 60);
        assert_eq!(v.verify(&s.sign(&c), &Open).unwrap(), c);
        assert!(v.verify(&s.sign(&claims(now() - 1)), &Open).is_err());
    }
    #[test]
    fn foreign_key_tampering_and_alg_none_are_rejected() {
        let s = TicketSigner::generate("k1");
        let other = TicketSigner::generate("k1");
        let v = TicketVerifier::from_jwks(&s.jwks()).unwrap();
        assert!(v.verify(&other.sign(&claims(now() + 60)), &Open).is_err());
        let t = s.sign(&claims(now() + 60));
        let mut parts: Vec<&str> = t.split('.').collect();
        let forged = B64.encode(serde_json::to_vec(&claims(now() + 99999)).unwrap());
        parts[1] = &forged;
        assert!(v.verify(&parts.join("."), &Open).is_err());
        let none = format!("{}.{}.", B64.encode(r#"{"alg":"none","kid":"k1"}"#), parts[1]);
        assert!(v.verify(&none, &Open).is_err());
    }
}
