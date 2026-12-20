//! Append-only audit chain: each entry commits to the previous hash, so edits or deletions are detectable.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry { pub seq: u64, pub ts: i64, pub kind: String, pub data: String, pub prev: String, pub hash: String }

#[derive(Default)]
pub struct AuditLog { entries: Vec<Entry>, secrets: Vec<String> }

fn hash(seq: u64, ts: i64, kind: &str, data: &str, prev: &str) -> String {
    let mut h = Sha256::new();
    h.update(format!("{seq}\n{ts}\n{kind}\n{data}\n{prev}"));
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl AuditLog {
    pub fn new() -> Self { Self::default() }
    /// Register a secret value so it is scrubbed from everything logged afterwards.
    pub fn register_secret(&mut self, v: &str) { if v.len() >= 4 { self.secrets.push(v.to_string()); } }
    pub fn redact(&self, s: &str) -> String {
        let mut out = s.to_string();
        for v in &self.secrets { out = out.replace(v.as_str(), "[REDACTED]"); }
        out
    }
    /// Resume a chain loaded from storage. It is not checked here: call [`AuditLog::verify`].
    pub fn from_entries(entries: Vec<Entry>) -> Self { AuditLog { entries, secrets: vec![] } }
    pub fn append(&mut self, ts: i64, kind: &str, data: &serde_json::Value) -> &Entry {
        let data = self.redact(&data.to_string());
        let prev = self.entries.last().map(|e| e.hash.clone()).unwrap_or_default();
        let seq = self.entries.len() as u64;
        let h = hash(seq, ts, kind, &data, &prev);
        self.entries.push(Entry { seq, ts, kind: kind.into(), data, prev, hash: h });
        self.entries.last().unwrap()
    }
    pub fn entries(&self) -> &[Entry] { &self.entries }
    /// Returns the sequence number of the first broken entry, or None if the chain is intact.
    pub fn verify(entries: &[Entry]) -> Option<u64> {
        let mut prev = String::new();
        for (i, e) in entries.iter().enumerate() {
            if e.seq != i as u64 || e.prev != prev || e.hash != hash(e.seq, e.ts, &e.kind, &e.data, &e.prev) { return Some(i as u64); }
            prev = e.hash.clone();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn chain_detects_tampering_and_deletion() {
        let mut l = AuditLog::new();
        for i in 0..3 { l.append(i, "tool", &serde_json::json!({"n": i})); }
        assert_eq!(AuditLog::verify(l.entries()), None);
        let mut t = l.entries().to_vec(); t[1].data = "{}".into();
        assert_eq!(AuditLog::verify(&t), Some(1));
        let mut d = l.entries().to_vec(); d.remove(1);
        assert_eq!(AuditLog::verify(&d), Some(1));
    }
    #[test] fn resumed_chain_continues_and_verifies() {
        let mut l = AuditLog::new();
        l.append(0, "a", &serde_json::json!({})); l.append(1, "b", &serde_json::json!({}));
        let mut r = AuditLog::from_entries(l.entries().to_vec());
        r.append(2, "c", &serde_json::json!({}));
        assert_eq!(r.entries().len(), 3);
        assert_eq!(AuditLog::verify(r.entries()), None);
    }
    #[test] fn secrets_are_redacted() {
        let mut l = AuditLog::new();
        l.register_secret("hunter2-token");
        l.append(0, "cmd", &serde_json::json!({"arg": "curl -H hunter2-token"}));
        assert!(!l.entries()[0].data.contains("hunter2-token"));
    }
}
