//! Secret values go in, never out: no API response carries a connector secret or a provider key.
use kochukunj_core::{mcp::{self, Connector}, provider::Provider, runtime::Runtime, store::Store};
use tower::ServiceExt;

async fn get(app: &axum::Router, path: &str) -> String {
    let r = app.clone().oneshot(axum::http::Request::get(path).body(axum::body::Body::empty()).unwrap()).await.unwrap();
    String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap()
}

#[tokio::test]
async fn secret_values_never_come_back() {
    let dir = std::env::temp_dir().join(format!("kochukunj-secrets-{}", kochukunj_core::store::new_id()));
    let rt = Runtime::new(Store::open(":memory:").unwrap(), Provider::Echo, dir.join("workspaces"));
    rt.store.save_connector(&Connector { id: "k1".into(), name: "GitHub".into(), kind: "http".into(), url: "https://example.com/mcp".into(), command: String::new(), secrets: vec!["Authorization".into()], enabled: true, oauth: false }).unwrap();
    rt.store.set_secret(&mcp::secret_id("k1", "Authorization"), "Bearer CONNECTOR-SECRET-123").unwrap();
    rt.store.set_secret("openai", "sk-PROVIDER-SECRET-456").unwrap();
    let app = kochukunj_server::router(rt, None);
    let connectors = get(&app, "/api/connectors").await;
    assert!(connectors.contains("Authorization") && connectors.contains("\"set\":true"), "names and whether set: {connectors}");
    for path in ["/api/connectors", "/api/credentials", "/api/vault", "/api/agents", "/api/teams", "/api/pages", "/api/usage"] {
        let body = get(&app, path).await;
        assert!(!body.contains("CONNECTOR-SECRET") && !body.contains("PROVIDER-SECRET"), "{path} leaked a secret: {body}");
    }
}
