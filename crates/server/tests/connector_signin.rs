//! Browser sign-in for a connector, end to end against a fake MCP server that needs OAuth:
//! 401 with resource metadata -> authorization server metadata -> client registration -> PKCE code swap
//! -> tokens in the vault -> the connector works, and an expired token is refreshed.
use axum::{extract::State, http::{HeaderMap, StatusCode}, response::IntoResponse, routing::{get, post}, Json, Router};
use base64::Engine as _;
use kochukunj_core::{mcp::Connector, provider::Provider, runtime::Runtime, store::Store};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake { base: String, challenge: Mutex<String>, refreshed: Mutex<u32> }
type S = State<Arc<Fake>>;

async fn mcp(State(f): S, h: HeaderMap, Json(req): Json<Value>) -> axum::response::Response {
    if h.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer good") {
        let www = format!("Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\"", f.base);
        return (StatusCode::UNAUTHORIZED, [("www-authenticate", www)]).into_response();
    }
    let result = match req["method"].as_str().unwrap_or("") {
        "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}}),
        "tools/list" => json!({"tools": [{"name": "whoami", "inputSchema": {"type": "object"}}]}),
        _ => return StatusCode::ACCEPTED.into_response(),
    };
    Json(json!({"jsonrpc": "2.0", "id": req["id"], "result": result})).into_response()
}
async fn prm(State(f): S) -> Json<Value> { Json(json!({"resource": format!("{}/mcp", f.base), "authorization_servers": [f.base]})) }
async fn asm(State(f): S) -> Json<Value> {
    Json(json!({"issuer": f.base, "authorization_endpoint": format!("{}/authorize", f.base), "token_endpoint": format!("{}/token", f.base), "registration_endpoint": format!("{}/register", f.base)}))
}
async fn register(Json(b): Json<Value>) -> Json<Value> {
    assert_eq!(b["token_endpoint_auth_method"], "none");
    Json(json!({"client_id": "client-1"}))
}
async fn token(State(f): S, body: String) -> axum::response::Response {
    let form: std::collections::HashMap<String, String> = url_pairs(&body);
    assert_eq!(form.get("client_id").map(String::as_str), Some("client-1"));
    match form.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            let verifier = form.get("code_verifier").cloned().unwrap_or_default();
            let expect = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            if form.get("code").map(String::as_str) != Some("abc") || expect != *f.challenge.lock().unwrap() {
                return (StatusCode::BAD_REQUEST, "bad code or PKCE").into_response();
            }
            Json(json!({"access_token": "good", "refresh_token": "r1", "expires_in": 1, "token_type": "Bearer"})).into_response()
        }
        Some("refresh_token") => {
            *f.refreshed.lock().unwrap() += 1;
            Json(json!({"access_token": "good", "expires_in": 3600})).into_response()
        }
        _ => StatusCode::BAD_REQUEST.into_response(),
    }
}
fn url_pairs(s: &str) -> std::collections::HashMap<String, String> {
    reqwest::Url::parse(&format!("http://x/?{s}")).unwrap().query_pairs().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[tokio::test]
async fn sign_in_then_use_and_refresh() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let fake = Arc::new(Fake { base: base.clone(), ..Default::default() });
    let app = Router::new()
        .route("/mcp", post(mcp))
        .route("/.well-known/oauth-protected-resource/mcp", get(prm))
        .route("/.well-known/oauth-authorization-server", get(asm))
        .route("/register", post(register))
        .route("/token", post(token))
        .with_state(fake.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });

    let dir = std::env::temp_dir().join(format!("kochukunj-oauth-test-{}", kochukunj_core::store::new_id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::from_env(), dir.join("workspaces"));
    let k = Connector { id: "k1".into(), name: "Fake".into(), kind: "http".into(), url: format!("{base}/mcp"), command: String::new(), secrets: vec![], enabled: true, oauth: true };
    rt.store.save_connector(&k).unwrap();

    // Not signed in yet: a clear error, no tools.
    let e = rt.test_connector(&k).await.unwrap_err().to_string();
    assert!(e.contains("not signed in"), "{e}");

    // Start: the browser page carries PKCE S256, the state and the resource.
    let url = rt.oauth_start(&k, "http://127.0.0.1:9/api/connectors/oauth/callback").await.unwrap();
    let q = url_pairs(url.split_once('?').unwrap().1);
    assert!(url.starts_with(&format!("{base}/authorize?")));
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["client_id"], "client-1");
    assert_eq!(q["resource"], format!("{base}/mcp"));
    *fake.challenge.lock().unwrap() = q["code_challenge"].clone();

    // A wrong state is refused; the right one stores tokens.
    assert!(rt.oauth_finish("not-the-state", "abc").await.is_err());
    assert_eq!(rt.oauth_finish(&q["state"], "abc").await.unwrap(), "Fake");
    assert!(rt.oauth_finish(&q["state"], "abc").await.is_err(), "a state works once");
    assert!(rt.oauth_tokens("k1").is_some());

    // The token expires in a second, so using the connector refreshes it first.
    let tools = rt.test_connector(&k).await.unwrap();
    assert_eq!(tools[0]["name"], "whoami");
    assert_eq!(*fake.refreshed.lock().unwrap(), 1);

    rt.oauth_signout("k1").await;
    assert!(rt.oauth_tokens("k1").is_none());
}
