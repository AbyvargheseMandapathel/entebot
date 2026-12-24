use kochukunj_server::{open_runtime, router_and_remote};
use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let rt = open_runtime(&PathBuf::from("data/kochukunj.db"))?;
    rt.start_scheduler();
    let (app, remote) = router_and_remote(rt, Some(PathBuf::from("web/dist")));
    remote.start(); // reconnects phones if this computer is signed in to KochuKunj Remote
    let addr = std::env::var("BIND").unwrap_or_else(|_| "127.0.0.1:8787".into());
    println!("kochukunj listening on http://{addr}");
    axum::serve(tokio::net::TcpListener::bind(addr).await?, app).await?;
    Ok(())
}
