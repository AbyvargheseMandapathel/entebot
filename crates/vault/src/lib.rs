//! Secrets vault. Key hierarchy: password --Argon2id--> KEK --AES-GCM--> wrapped DEK --AES-GCM--> secrets.
//! Plaintext never touches disk; a locked vault holds no keys. Agents only ever see [`Broker`] grants.
use aes_gcm::{aead::{Aead, AeadCore, KeyInit, OsRng, Payload}, Aes256Gcm, Key, Nonce};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::BTreeMap;
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("vault is locked")] Locked,
    #[error("wrong password or corrupted vault")] BadKey,
    #[error("no such secret")] NotFound,
    #[error("access not granted or grant expired")] NoGrant,
    #[error("crypto error")] Crypto,
}

#[derive(Clone, Serialize, Deserialize)]
struct Blob { nonce: String, ct: String }

#[derive(Clone, Serialize, Deserialize)]
pub struct Meta { pub name: String, pub category: String, pub expires: Option<i64> }

#[derive(Clone, Serialize, Deserialize)]
struct Record { meta: Meta, value: Blob }

/// The on-disk form. Safe to store anywhere: contains only ciphertext, salt and metadata.
#[derive(Clone, Serialize, Deserialize)]
pub struct Sealed { salt: String, wrapped_dek: Blob, records: BTreeMap<String, Record> }

pub struct Vault { sealed: Sealed, dek: Option<Zeroizing<[u8; 32]>> }

fn derive_kek(password: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, VaultError> {
    let mut ikm = Zeroizing::new([0u8; 32]);
    argon2::Argon2::default().hash_password_into(password.as_bytes(), salt, &mut *ikm).map_err(|_| VaultError::Crypto)?;
    let mut kek = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(Some(salt), &*ikm).expand(b"kochukunj-vault-kek-v1", &mut *kek).map_err(|_| VaultError::Crypto)?;
    Ok(kek)
}
fn seal(key: &[u8], aad: &[u8], pt: &[u8]) -> Result<Blob, VaultError> {
    let c = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let n = Aes256Gcm::generate_nonce(&mut OsRng); // fresh random nonce per encryption
    let ct = c.encrypt(&n, Payload { msg: pt, aad }).map_err(|_| VaultError::Crypto)?;
    Ok(Blob { nonce: B64.encode(n), ct: B64.encode(ct) })
}
fn open(key: &[u8], aad: &[u8], b: &Blob) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    let c = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let n = B64.decode(&b.nonce).map_err(|_| VaultError::BadKey)?;
    let ct = B64.decode(&b.ct).map_err(|_| VaultError::BadKey)?;
    if n.len() != 12 { return Err(VaultError::BadKey); }
    c.decrypt(Nonce::from_slice(&n), Payload { msg: &ct, aad }).map(Zeroizing::new).map_err(|_| VaultError::BadKey)
}

impl Vault {
    pub fn create(password: &str) -> Result<Vault, VaultError> {
        let mut salt = [0u8; 16];
        let mut dek = Zeroizing::new([0u8; 32]);
        use aes_gcm::aead::rand_core::RngCore;
        OsRng.fill_bytes(&mut salt);
        OsRng.fill_bytes(&mut *dek);
        let kek = derive_kek(password, &salt)?;
        let wrapped_dek = seal(&*kek, b"dek", &*dek)?;
        Ok(Vault { sealed: Sealed { salt: B64.encode(salt), wrapped_dek, records: BTreeMap::new() }, dek: Some(dek) })
    }
    pub fn from_sealed(sealed: Sealed) -> Vault { Vault { sealed, dek: None } }
    pub fn sealed(&self) -> &Sealed { &self.sealed }
    pub fn unlock(&mut self, password: &str) -> Result<(), VaultError> {
        let salt = B64.decode(&self.sealed.salt).map_err(|_| VaultError::BadKey)?;
        let kek = derive_kek(password, &salt)?;
        let d = open(&*kek, b"dek", &self.sealed.wrapped_dek)?;
        let mut k = Zeroizing::new([0u8; 32]);
        if d.len() != 32 { return Err(VaultError::BadKey); }
        k.copy_from_slice(&d);
        self.dek = Some(k);
        Ok(())
    }
    pub fn lock(&mut self) { self.dek = None; }
    pub fn is_locked(&self) -> bool { self.dek.is_none() }

    pub fn put(&mut self, id: &str, meta: Meta, value: &str) -> Result<(), VaultError> {
        let dek = self.dek.as_ref().ok_or(VaultError::Locked)?;
        let value = seal(&**dek, id.as_bytes(), value.as_bytes())?; // id bound as AAD: records can't be swapped
        self.sealed.records.insert(id.into(), Record { meta, value });
        Ok(())
    }
    pub fn delete(&mut self, id: &str) -> Result<(), VaultError> {
        self.sealed.records.remove(id).map(|_| ()).ok_or(VaultError::NotFound)
    }
    /// Metadata only; works while locked and never exposes values.
    pub fn list(&self) -> Vec<(&str, &Meta)> { self.sealed.records.iter().map(|(k, r)| (k.as_str(), &r.meta)).collect() }
    /// Read one secret (the vault must be unlocked). Records with an expiry are not read here.
    pub fn get(&self, id: &str) -> Result<Zeroizing<String>, VaultError> { self.reveal(id, 0) }
    fn reveal(&self, id: &str, now: i64) -> Result<Zeroizing<String>, VaultError> {
        let dek = self.dek.as_ref().ok_or(VaultError::Locked)?;
        let r = self.sealed.records.get(id).ok_or(VaultError::NotFound)?;
        if r.meta.expires.is_some_and(|t| t <= now) { return Err(VaultError::NoGrant); }
        let pt = open(&**dek, id.as_bytes(), &r.value)?;
        String::from_utf8(pt.to_vec()).map(Zeroizing::new).map_err(|_| VaultError::Crypto)
    }
}

/// Only the broker may read values, and only for a live (agent, secret) grant.
pub struct Broker { grants: Vec<(String, String, i64)>, pub log: Vec<String> }
impl Default for Broker { fn default() -> Self { Broker { grants: vec![], log: vec![] } } }
impl Broker {
    pub fn grant(&mut self, agent: &str, secret: &str, expires: i64) { self.grants.push((agent.into(), secret.into(), expires)); }
    pub fn revoke_all(&mut self) { self.grants.clear(); }
    pub fn fetch(&mut self, v: &Vault, agent: &str, secret: &str, now: i64) -> Result<Zeroizing<String>, VaultError> {
        self.grants.retain(|g| g.2 > now);
        let ok = self.grants.iter().any(|g| g.0 == agent && g.1 == secret);
        // Log names only, never values.
        self.log.push(format!("{} agent={agent} secret={secret} ok={ok}", now));
        if !ok { return Err(VaultError::NoGrant); }
        v.reveal(secret, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn meta() -> Meta { Meta { name: "gh".into(), category: "api".into(), expires: None } }
    #[test] fn roundtrip_and_no_plaintext_in_sealed() {
        let mut v = Vault::create("pw").unwrap();
        v.put("s1", meta(), "ghp_SECRET_VALUE").unwrap();
        let json = serde_json::to_string(v.sealed()).unwrap();
        assert!(!json.contains("ghp_SECRET_VALUE"));
        let mut v2 = Vault::from_sealed(serde_json::from_str(&json).unwrap());
        assert!(v2.is_locked());
        v2.unlock("pw").unwrap();
        let mut b = Broker::default(); b.grant("agent", "s1", 100);
        assert_eq!(&*b.fetch(&v2, "agent", "s1", 1).unwrap(), "ghp_SECRET_VALUE");
    }
    #[test] fn wrong_password_fails() {
        let v = Vault::create("pw").unwrap();
        let mut v2 = Vault::from_sealed(v.sealed().clone());
        assert!(matches!(v2.unlock("nope"), Err(VaultError::BadKey)));
    }
    #[test] fn locked_vault_denies_and_grants_expire() {
        let mut v = Vault::create("pw").unwrap();
        v.put("s1", meta(), "x-value").unwrap();
        let mut b = Broker::default(); b.grant("a", "s1", 10);
        assert!(b.fetch(&v, "other", "s1", 1).is_err());
        assert!(b.fetch(&v, "a", "s1", 1).is_ok());
        assert!(matches!(b.fetch(&v, "a", "s1", 11), Err(VaultError::NoGrant)));
        b.grant("a", "s1", 100); v.lock();
        assert!(matches!(b.fetch(&v, "a", "s1", 12), Err(VaultError::Locked)));
    }
    #[test] fn records_cannot_be_swapped() {
        let mut v = Vault::create("pw").unwrap();
        v.put("a", meta(), "AAAA-secret").unwrap(); v.put("b", meta(), "BBBB-secret").unwrap();
        let mut s = v.sealed().clone();
        let ra = s.records["a"].value.clone();
        s.records.get_mut("b").unwrap().value = ra;
        let mut v2 = Vault::from_sealed(s); v2.unlock("pw").unwrap();
        let mut b = Broker::default(); b.grant("x", "b", 100);
        assert!(b.fetch(&v2, "x", "b", 1).is_err());
    }
}
