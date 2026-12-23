//! Shared secrets between the services (the internal token).

/// Whether an `Authorization` header value is `Bearer <want>`. Compares hashes, so the time taken does not
/// depend on where the strings differ.
pub fn bearer_matches(header: Option<&str>, want: &str) -> bool {
    use sha2::{Digest, Sha256};
    let got = header.and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    Sha256::digest(got.as_bytes()) == Sha256::digest(want.as_bytes())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_exact_bearer_token_matches() {
        let want = "s".repeat(40);
        assert!(super::bearer_matches(Some(&format!("Bearer {want}")), &want));
        assert!(!super::bearer_matches(Some(&want), &want), "the scheme is required");
        assert!(!super::bearer_matches(Some("Bearer s"), &want));
        assert!(!super::bearer_matches(None, &want));
    }
}
