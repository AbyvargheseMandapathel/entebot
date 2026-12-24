//! What a paired phone may call. Everything else is refused with 403, whatever the phone's
//! role. Left out in v1 until the phone can prove a biometric check for each request:
//! creating, editing or deleting agents (this includes access levels), the vault, API keys,
//! Claude sign-in mode, opening URLs, the built-in browser, installing backends, creating or
//! changing scheduled tasks, and attachment upload and download.

/// `*` matches exactly one path segment.
const ALLOWED: &[(&str, &str)] = &[
    ("GET", "/api/agents"),
    ("GET", "/api/agents/*/messages"),
    ("POST", "/api/agents/*/messages"),
    ("POST", "/api/agents/*/messages/*/resend"),
    ("POST", "/api/agents/*/cancel"),
    ("GET", "/api/agents/*/permissions"),
    ("GET", "/api/agents/*/log"),
    ("POST", "/api/permissions/*"),
    ("GET", "/api/search"),
    ("GET", "/api/emergency"),
    ("POST", "/api/emergency/stop"),
    ("POST", "/api/emergency/resume"),
    ("POST", "/api/emergency/revoke-grants"),
    ("GET", "/api/tasks"),
    ("POST", "/api/tasks/*/run"),
    ("GET", "/api/backends"),
    ("GET", "/api/audit"),
    // Approval rules: the phone already answers requests (including "Always allow"); the app asks for the
    // owner's fingerprint, face or PIN before it saves a change.
    ("GET", "/api/approval-rules"),
    ("PUT", "/api/approval-rules"),
    // Group chats (their messages use the agent routes above, by the group's id) and pages: read only.
    ("GET", "/api/teams"),
    ("GET", "/api/pages"),
    ("GET", "/api/pages/*"),
];

/// Splits `path?query`; the path may only hold plain id characters, so no traversal or encoding tricks.
pub fn split(path: &str) -> Option<(&str, &str)> {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let ok = p.starts_with("/api/") && !p.contains("//") && !p.split('/').any(|s| s == "." || s == "..")
        && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'));
    ok.then_some((p, q)).filter(|_| q.len() <= 512)
}

pub fn allowed(method: &str, path: &str) -> bool {
    let Some((p, _)) = split(path) else { return false };
    let segs: Vec<&str> = p.split('/').collect();
    ALLOWED.iter().any(|(m, pat)| {
        *m == method && {
            let ps: Vec<&str> = pat.split('/').collect();
            ps.len() == segs.len() && ps.iter().zip(&segs).all(|(a, b)| (*a == "*" && !b.is_empty()) || a == b)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allows_the_listed_and_nothing_else() {
        assert!(allowed("GET", "/api/agents"));
        assert!(allowed("POST", "/api/agents/abc-1/messages"));
        assert!(allowed("GET", "/api/teams") && allowed("GET", "/api/pages") && allowed("GET", "/api/pages/abc123"));
        for (m, p) in [("POST", "/api/teams"), ("PATCH", "/api/teams/t"), ("DELETE", "/api/teams/t"), ("DELETE", "/api/pages/p"), ("POST", "/api/connectors/k/allow"), ("POST", "/api/browser/control")] {
            assert!(!allowed(m, p), "{m} {p}");
        }
        assert!(allowed("GET", "/api/search?q=hello"));
        assert!(allowed("POST", "/api/permissions/p1"));
        assert!(allowed("GET", "/api/approval-rules") && allowed("PUT", "/api/approval-rules") && !allowed("DELETE", "/api/approval-rules"));
        assert!(!allowed("PUT", "/api/budgets") && !allowed("POST", "/api/reset"));
        for (m, p) in [("POST", "/api/agents"), ("PATCH", "/api/agents/a"), ("DELETE", "/api/agents/a"), ("PUT", "/api/vault/x"), ("GET", "/api/vault"),
            ("GET", "/api/credentials"), ("POST", "/api/open-url"), ("GET", "/api/browser/shot"), ("POST", "/api/backends/x/install"),
            ("POST", "/api/tasks"), ("DELETE", "/api/tasks/t"), ("PUT", "/api/claude-auth"), ("POST", "/mcp/tok"), ("GET", "/api/events"),
            ("POST", "/api/remote/pair"), ("GET", "/api/connectors"), ("POST", "/api/connectors"), ("PUT", "/api/connectors/k1"), ("POST", "/api/connectors/k1/test"),
            ("POST", "/api/skills"), ("POST", "/api/skills/import"), ("PUT", "/api/skills/s"), ("DELETE", "/api/skills/s"), ("PUT", "/api/instructions"), ("GET", "/api/remote/devices"), ("DELETE", "/api/remote/devices/d1"), ("POST", "/api/remote/signout"), ("POST", "/api/remote/signin/verify")] {
            assert!(!allowed(m, p), "{m} {p}");
        }
    }
    #[test]
    fn traversal_encoding_and_odd_paths_are_refused() {
        for p in ["/api/agents/../vault", "/api/agents/%2e%2e/vault", "/api//agents", "/api/agents/./x/messages", "api/agents", "/api/agents/a b/messages", "/api/agents//messages"] {
            assert!(!allowed("GET", p), "{p}");
        }
    }
}
