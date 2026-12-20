//! Local development stack: account service + Signal + a real Ente runtime with a demo agent +
//! the remote bridge, all in one process. Prints a pairing link for the phone app.
//!
//!   cargo run -p ente-remote-host --example devstack -- [HOST]
//!
//! HOST is the address the phone uses to reach this machine: 127.0.0.1 (default), 10.0.2.2 for
//! the Android emulator, or this PC's LAN address for a real phone. Data is kept in a temp folder.
//! Email codes are printed here instead of being sent. Not for production.
use ente_account::{Account, Mailer};
use ente_remote::ticket::TicketVerifier;
use std::sync::{Arc, Mutex};

#[derive(Default)] struct Mail(Mutex<Vec<String>>);
impl Mailer for Mail { fn send_code(&self, e: &str, c: &str) { println!("[dev mail] code for {e}: {c}"); self.0.lock().unwrap().push(c.into()); } }

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let host = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1".into());
    let mail = Arc::new(Mail::default());
    let account = Account::open(":memory:", mail.clone()).map_err(|e| anyhow::anyhow!("{e}"))?;
    let signal = ente_signal::Signal::new(TicketVerifier::from_jwks(&account.jwks()).map_err(|e| anyhow::anyhow!("{e}"))?, account.clone());
    let a = tokio::net::TcpListener::bind("0.0.0.0:8788").await?;
    let s = tokio::net::TcpListener::bind("0.0.0.0:8789").await?;
    let acc2 = account.clone();
    tokio::spawn(async move { let _ = axum::serve(a, ente_account::router(acc2)).await; });
    tokio::spawn(async move { let _ = axum::serve(s, ente_signal::router(signal)).await; });

    // the desktop talks to the services locally; the phone is told the address it can reach
    let (local_acct, local_sig) = ("http://127.0.0.1:8788".to_string(), "ws://127.0.0.1:8789/signal".to_string());
    let (phone_acct, phone_sig) = (format!("http://{host}:8788"), format!("ws://{host}:8789/signal"));
    let http = reqwest::Client::new();
    http.post(format!("{local_acct}/v1/auth/email/start")).json(&serde_json::json!({"email": "dev@example.com"})).send().await?;
    let code = mail.0.lock().unwrap()[0].clone();
    let v: serde_json::Value = http.post(format!("{local_acct}/v1/auth/email/verify")).json(&serde_json::json!({"email": "dev@example.com", "code": code})).send().await?.json().await?;
    let cfg = ente_remote_host::enroll(&local_acct, &local_sig, v["session"].as_str().unwrap()).await?;

    let dir = std::env::temp_dir().join(format!("ente-devstack-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let rt = entebot_server::open_runtime(&dir.join("ente.db"))?;
    rt.store.create_agent("Aria", "You are a helpful assistant.", "default", "", dir.to_str().unwrap())?;
    let api = entebot_server::router(rt.clone(), None);
    tokio::spawn(ente_remote_host::run(cfg.clone(), rt, api, ente_remote_host::new_status()));

    println!("devstack ready (phone reaches {phone_acct}). Pairing links last 2 minutes and work once.");
    loop {
        println!("PAIR {}", ente_remote_host::pairing_url_as(&cfg, &phone_acct, &phone_sig).await?);
        tokio::time::sleep(std::time::Duration::from_secs(100)).await;
    }
}
