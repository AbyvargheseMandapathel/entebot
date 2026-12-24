//! The KochuKunj signaling service. Configuration comes from the environment; it listens on plain HTTP/WebSocket
//! and expects a TLS-terminating proxy in front of it. It has no database: keys and the revoked list are
//! fetched from the account service and refreshed every minute. Until the first sync it refuses every ticket.
use kochukunj_remote::ticket::{Jwks, TicketVerifier};
use kochukunj_signal::{Signal, sync::spawn_sync};
use std::time::Duration;

fn env(k: &str) -> Option<String> { std::env::var(k).ok().filter(|v| !v.is_empty()) }

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = env("KOCHUKUNJ_INTERNAL_TOKEN").ok_or("KOCHUKUNJ_INTERNAL_TOKEN is required (the same value as on the account service)")?;
    if token.len() < 32 { return Err("KOCHUKUNJ_INTERNAL_TOKEN must be at least 32 characters".into()); }
    let account = env("KOCHUKUNJ_ACCOUNT_URL").ok_or("KOCHUKUNJ_ACCOUNT_URL is required, e.g. https://account.yourdomain.com")?;
    kochukunj_remote::transport::check_secure(&account, "http").map_err(|e| format!("KOCHUKUNJ_ACCOUNT_URL: {e}"))?;
    let bind = env("KOCHUKUNJ_SIGNAL_BIND").unwrap_or_else(|| "127.0.0.1:8789".into());

    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(async move {
        let no_keys = TicketVerifier::from_jwks(&Jwks { keys: vec![] }).map_err(|e| format!("{e}"))?;
        let signal = Signal::standalone(no_keys, &token);
        // TURN: with a shared secret and at least one address, every peer gets time-limited credentials for coturn.
        if let (Some(secret), Some(urls)) = (env("KOCHUKUNJ_TURN_SECRET"), env("KOCHUKUNJ_TURN_URLS")) {
            if secret.len() < 16 { return Err("KOCHUKUNJ_TURN_SECRET must be at least 16 characters".into()); }
            let urls: Vec<String> = urls.split(',').map(|u| u.trim().to_string()).filter(|u| u.starts_with("turn:") || u.starts_with("turns:")).collect();
            if urls.is_empty() { return Err("KOCHUKUNJ_TURN_URLS needs addresses like turn:turn.example.com:3478?transport=udp".into()); }
            eprintln!("signal: handing out TURN credentials for {} address(es)", urls.len());
            signal.set_turn(Some(kochukunj_signal::turn::Turn::new(&secret, urls)));
        }
        let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?;
        spawn_sync(signal.clone(), http, account, token, Duration::from_secs(60));
        let listener = tokio::net::TcpListener::bind(&bind).await?;
        eprintln!("signal: listening on {bind}");
        axum::serve(listener, kochukunj_signal::router(signal)).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await?;
        Ok(())
    })
}
