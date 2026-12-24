//! Browser sign-in for connectors (MCP authorization, OAuth 2.1 with PKCE and dynamic client registration).
//!
//! 1. Find the authorization server: the MCP server's protected-resource metadata (RFC 9728), or, for
//!    servers on the older spec, the server's own origin.
//! 2. Read its metadata (RFC 8414) and register KochuKunj as a client (RFC 7591), with a loopback redirect.
//! 3. The user signs in in their browser; the redirect comes back to this computer with a code.
//! 4. Swap the code (and the PKCE verifier) for tokens. They are kept in the vault and refreshed when old.
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// What is saved in the vault for a signed-in connector.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Unix ms; 0 when the server did not say.
    #[serde(default)]
    pub expires_at: i64,
    pub token_endpoint: String,
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub resource: String,
}

/// A sign-in in progress, between opening the browser and the redirect coming back.
#[derive(Clone, Debug)]
pub struct Pending {
    pub connector: String,
    pub verifier: String,
    pub redirect_uri: String,
    pub token_endpoint: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub resource: String,
    pub started: i64,
}

pub fn vault_id(connector: &str) -> String { crate::mcp::secret_id(connector, "__oauth") }

fn b64(bytes: &[u8]) -> String { base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes) }
fn random() -> String { format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple()) }
fn client() -> reqwest::Client {
    reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).redirect(reqwest::redirect::Policy::limited(5)).build().unwrap_or_default()
}

/// `https://host/a/b` -> (`https://host`, `/a/b`)
fn split_url(u: &str) -> anyhow::Result<(String, String)> {
    let (scheme, rest) = u.split_once("://").ok_or_else(|| anyhow::anyhow!("not a URL: {u}"))?;
    let (host, path) = match rest.find(['/', '?', '#']) { Some(i) => (&rest[..i], &rest[i..]), None => (rest, "") };
    let path = path.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    Ok((format!("{scheme}://{host}"), path.to_string()))
}

async fn get_json(url: &str) -> Option<Value> {
    let r = client().get(url).header("accept", "application/json").send().await.ok()?;
    if !r.status().is_success() { return None; }
    r.json().await.ok()
}

/// Where the authorization server is, and which scopes to ask for.
async fn discover(mcp_url: &str) -> anyhow::Result<(Value, Vec<String>)> {
    let (origin, path) = split_url(mcp_url)?;
    // The server names its metadata in the 401 it sends without a token.
    let mut prm_urls = Vec::new();
    if let Ok(r) = client().post(mcp_url).header("accept", "application/json, text/event-stream")
        .json(&serde_json::json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"kochukunj","version":"1"}}}))
        .send().await
    {
        if let Some(h) = r.headers().get("www-authenticate").and_then(|v| v.to_str().ok()) {
            if let Some(i) = h.find("resource_metadata=") {
                let v = h[i + 18..].trim_start_matches('"');
                prm_urls.push(v.split(['"', ',']).next().unwrap_or("").to_string());
            }
        }
    }
    prm_urls.push(format!("{origin}/.well-known/oauth-protected-resource{path}"));
    prm_urls.push(format!("{origin}/.well-known/oauth-protected-resource"));
    let mut issuer = origin.clone();
    let mut scopes = Vec::new();
    for u in prm_urls.iter().filter(|u| !u.is_empty()) {
        if let Some(prm) = get_json(u).await {
            if let Some(a) = prm["authorization_servers"].as_array().and_then(|a| a.first()).and_then(|v| v.as_str()) { issuer = a.trim_end_matches('/').to_string(); }
            scopes = prm["scopes_supported"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default();
            break;
        }
    }
    let (io, ip) = split_url(&issuer)?;
    let candidates = [
        format!("{io}/.well-known/oauth-authorization-server{ip}"),
        format!("{io}/.well-known/openid-configuration{ip}"),
        format!("{io}{ip}/.well-known/openid-configuration"),
        format!("{io}/.well-known/oauth-authorization-server"),
    ];
    for u in candidates {
        if let Some(m) = get_json(&u).await { if m["authorization_endpoint"].is_string() && m["token_endpoint"].is_string() { return Ok((m, scopes)); } }
    }
    anyhow::bail!("this server does not offer sign-in (no OAuth metadata found). It may need an API key instead.")
}

/// Start signing in: returns the page to open in the browser, and what the redirect needs to finish.
pub async fn start(connector: &str, mcp_url: &str, redirect_uri: &str) -> anyhow::Result<(String, String, Pending)> {
    let (meta, scopes) = discover(mcp_url).await?;
    let auth_ep = meta["authorization_endpoint"].as_str().unwrap_or_default().to_string();
    let token_ep = meta["token_endpoint"].as_str().unwrap_or_default().to_string();
    let reg_ep = meta["registration_endpoint"].as_str().ok_or_else(|| anyhow::anyhow!("this server does not let new apps register for sign-in. It may need an API key instead."))?;
    let reg: Value = client().post(reg_ep).json(&serde_json::json!({
        "client_name": "KochuKunj", "redirect_uris": [redirect_uri], "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"], "token_endpoint_auth_method": "none",
    })).send().await?.error_for_status().map_err(|e| anyhow::anyhow!("could not register with the sign-in server: {e}"))?.json().await?;
    let client_id = reg["client_id"].as_str().ok_or_else(|| anyhow::anyhow!("the sign-in server gave no client id"))?.to_string();
    let client_secret = reg["client_secret"].as_str().map(str::to_string);
    let verifier = random();
    let challenge = b64(&Sha256::digest(verifier.as_bytes()));
    let state = random();
    let mut q = vec![
        ("response_type", "code".to_string()), ("client_id", client_id.clone()), ("redirect_uri", redirect_uri.to_string()),
        ("code_challenge", challenge), ("code_challenge_method", "S256".into()), ("state", state.clone()), ("resource", mcp_url.to_string()),
    ];
    if !scopes.is_empty() { q.push(("scope", scopes.join(" "))); }
    let url = reqwest::Url::parse_with_params(&auth_ep, &q)?.to_string();
    let pending = Pending {
        connector: connector.into(), verifier, redirect_uri: redirect_uri.into(), token_endpoint: token_ep,
        client_id, client_secret, resource: mcp_url.into(), started: crate::store::now_ms(),
    };
    Ok((url, state, pending))
}

async fn token_request(t: &str, client_id: &str, secret: Option<&str>, form: Vec<(&str, String)>) -> anyhow::Result<Value> {
    let mut form = form;
    form.push(("client_id", client_id.to_string()));
    if let Some(s) = secret { form.push(("client_secret", s.to_string())); }
    // application/x-www-form-urlencoded, by hand (the HTTP client is built without form support).
    let body = reqwest::Url::parse_with_params("http://x/", &form)?.query().unwrap_or("").to_string();
    let r = client().post(t).header("accept", "application/json").header("content-type", "application/x-www-form-urlencoded").body(body).send().await?;
    let status = r.status();
    let body = r.text().await.unwrap_or_default();
    if !status.is_success() { anyhow::bail!("sign-in server said {status}: {}", body.chars().take(300).collect::<String>()); }
    Ok(serde_json::from_str(&body)?)
}

fn tokens_from(v: &Value, base: &Pending, old_refresh: Option<String>) -> anyhow::Result<Tokens> {
    let access = v["access_token"].as_str().ok_or_else(|| anyhow::anyhow!("no access token in the reply"))?.to_string();
    let exp = v["expires_in"].as_i64().map(|s| crate::store::now_ms() + s * 1000).unwrap_or(0);
    Ok(Tokens {
        access_token: access, refresh_token: v["refresh_token"].as_str().map(str::to_string).or(old_refresh), expires_at: exp,
        token_endpoint: base.token_endpoint.clone(), client_id: base.client_id.clone(), client_secret: base.client_secret.clone(), resource: base.resource.clone(),
    })
}

/// The redirect came back: swap the code for tokens.
pub async fn finish(p: &Pending, code: &str) -> anyhow::Result<Tokens> {
    let v = token_request(&p.token_endpoint, &p.client_id, p.client_secret.as_deref(), vec![
        ("grant_type", "authorization_code".into()), ("code", code.into()), ("redirect_uri", p.redirect_uri.clone()),
        ("code_verifier", p.verifier.clone()), ("resource", p.resource.clone()),
    ]).await?;
    tokens_from(&v, p, None)
}

/// A fresh access token from the refresh token.
pub async fn refresh(t: &Tokens) -> anyhow::Result<Tokens> {
    let r = t.refresh_token.clone().ok_or_else(|| anyhow::anyhow!("signed out: sign in again"))?;
    let v = token_request(&t.token_endpoint, &t.client_id, t.client_secret.as_deref(), vec![
        ("grant_type", "refresh_token".into()), ("refresh_token", r.clone()), ("resource", t.resource.clone()),
    ]).await?;
    let base = Pending { connector: String::new(), verifier: String::new(), redirect_uri: String::new(), token_endpoint: t.token_endpoint.clone(),
        client_id: t.client_id.clone(), client_secret: t.client_secret.clone(), resource: t.resource.clone(), started: 0 };
    tokens_from(&v, &base, Some(r))
}

/// Old enough to refresh: within two minutes of expiring.
pub fn stale(t: &Tokens) -> bool { t.expires_at > 0 && t.expires_at - crate::store::now_ms() < 120_000 }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_urls() {
        assert_eq!(split_url("https://mcp.example.com/mcp").unwrap(), ("https://mcp.example.com".into(), "/mcp".into()));
        assert_eq!(split_url("https://x.io").unwrap(), ("https://x.io".into(), "".into()));
        assert_eq!(split_url("https://x.io/a/?q=1").unwrap(), ("https://x.io".into(), "/a".into()));
    }
    #[test]
    fn pkce_challenge_is_s256_base64url() {
        // RFC 7636 appendix B
        assert_eq!(b64(&Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk")), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }
}
