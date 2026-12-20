//! The Ente signaling service. Configuration comes from the environment; it listens on plain HTTP/WebSocket
//! and expects a TLS-terminating proxy in front of it. It has no database: keys and the revoked list are
//! fetched from the account service and refreshed every minute. Until the first sync it refuses every ticket.
use ente_remote::ticket::{Jwks, TicketVerifier};
use ente_signal::{Signal, sync::spawn_sync};
use std::time::Duration;

fn env(k: &str) -> Option<String> { std::env::var(k).ok().filter(|v| !v.is_empty()) }

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = env("ENTE_INTERNAL_TOKEN").ok_or("ENTE_INTERNAL_TOKEN is required (the same value as on the account service)")?;
    if token.len() < 32 { return Err("ENTE_INTERNAL_TOKEN must be at least 32 characters".into()); }
    let account = env("ENTE_ACCOUNT_URL").ok_or("ENTE_ACCOUNT_URL is required, e.g. https://account.yourdomain.com")?;
    ente_remote::transport::check_secure(&account, "http").map_err(|e| format!("ENTE_ACCOUNT_URL: {e}"))?;
    let bind = env("ENTE_SIGNAL_BIND").unwrap_or_else(|| "127.0.0.1:8789".into());

    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(async move {
        let no_keys = TicketVerifier::from_jwks(&Jwks { keys: vec![] }).map_err(|e| format!("{e}"))?;
        let signal = Signal::standalone(no_keys, &token);
        let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?;
        spawn_sync(signal.clone(), http, account, token, Duration::from_secs(60));
        let listener = tokio::net::TcpListener::bind(&bind).await?;
        eprintln!("signal: listening on {bind}");
        axum::serve(listener, ente_signal::router(signal)).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await?;
        Ok(())
    })
}
