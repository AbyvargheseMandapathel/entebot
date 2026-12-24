//! Which server addresses may be used. Tokens (the 30-day account session, tickets) must never cross a
//! network in the clear, so only loopback may use plain `http`/`ws`, plus anything when
//! `KOCHUKUNJ_ALLOW_INSECURE_REMOTE=1` is set on purpose (a lab on a trusted network).
use anyhow::{Context, Result, bail};

fn loopback(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    h.eq_ignore_ascii_case("localhost") || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn host_of(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let auth = rest.split(['/', '?', '#']).next()?;
    let auth = auth.rsplit('@').next()?;
    if let Some(v6) = auth.strip_prefix('[') { return v6.split(']').next(); }
    auth.split(':').next()
}

/// `kind` is "http" or "ws": the family the URL must belong to.
pub fn check_secure(url: &str, kind: &str) -> Result<()> {
    let (scheme, _) = url.split_once("://").context("the address needs a scheme such as https://")?;
    let (plain, secure) = if kind == "ws" { ("ws", "wss") } else { ("http", "https") };
    if scheme == secure { return Ok(()); }
    if scheme != plain { bail!("the address must start with {secure}:// (or {plain}:// for this computer only)"); }
    let host = host_of(url).filter(|h| !h.is_empty()).context("the address has no host")?;
    if loopback(host) || std::env::var("KOCHUKUNJ_ALLOW_INSECURE_REMOTE").is_ok_and(|v| v == "1") { return Ok(()); }
    bail!("{plain}:// would send your sign-in and tickets unencrypted. Use {secure}://")
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_is_for_this_computer_only() {
        for ok in ["https://acct.example.com", "wss://sig.example.com/signal", "http://127.0.0.1:8788", "http://localhost:1", "ws://[::1]:9/signal", "http://user@127.0.0.1/x"] {
            let kind = if ok.starts_with("ws") { "ws" } else { "http" };
            assert!(check_secure(ok, kind).is_ok(), "{ok}");
        }
        for bad in ["http://acct.example.com", "http://10.0.2.2:8788", "http://192.168.1.5", "http://127.0.0.1.evil.com", "http://localhost.evil.com", "http://evil.com@127.0.0.1.evil.com/", "http://", "acct.example.com", "ftp://x", "ws://x.example/signal"] {
            assert!(check_secure(bad, "http").is_err(), "{bad}");
        }
        assert!(check_secure("ws://sig.example.com/signal", "ws").is_err());
        assert!(check_secure("https://x", "ws").is_err(), "wrong family");
    }
}
