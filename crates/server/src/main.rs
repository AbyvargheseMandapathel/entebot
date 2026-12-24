use entebot_server::{open_runtime, router_and_remote};
use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Pick up data from before the rename (Kootu).
    let _ = entebot_server::migrate_legacy_db(&PathBuf::from("data/kootu.db"), &PathBuf::from("data/entebot.db"));
    let rt = open_runtime(&PathBuf::from("data/entebot.db"))?;
    rt.start_scheduler();
    let (app, remote) = router_and_remote(rt, Some(PathBuf::from("web/dist")));
    remote.start(); // reconnects phones if this computer is signed in to KochuKunj Remote
    let addr = std::env::var("BIND").unwrap_or_else(|_| "127.0.0.1:8787".into());
    println!("entebot listening on http://{addr}");
    axum::serve(tokio::net::TcpListener::bind(addr).await?, app).await?;
    Ok(())
}
