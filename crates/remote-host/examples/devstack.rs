//! Local development stack: account service + Signal + a real KochuKunj runtime with a demo agent +
//! the remote bridge, all in one process. Prints a pairing link for the phone app.
//!
//!   cargo run -p kochukunj-remote-host --example devstack -- [HOST]
//!
//! HOST is the address the phone uses to reach this machine: 127.0.0.1 (default), 10.0.2.2 for
//! the Android emulator, or this PC's LAN address for a real phone. Data is kept in a temp folder.
//! Email codes are printed here instead of being sent. Not for production.
use kochukunj_account::{Account, Mailer};
use kochukunj_remote::ticket::TicketVerifier;
use std::sync::{Arc, Mutex};

#[derive(Default)] struct Mail(Mutex<Vec<String>>);
impl Mailer for Mail { fn send_code(&self, e: &str, c: &str) { println!("[dev mail] code for {e}: {c}"); self.0.lock().unwrap().push(c.into()); } }

fn env(k: &str) -> Option<String> { std::env::var(k).ok().filter(|v| !v.is_empty()) }

/// With KOCHUKUNJ_ACCOUNT_URL and KOCHUKUNJ_SIGNAL_URL set, uses those running services (the real binaries) instead of
/// starting its own. The sign-in code is then read from the account service's console output, which must be
/// redirected to the file named by KOCHUKUNJ_DEVSTACK_MAIL_LOG (the service runs with KOCHUKUNJ_ACCOUNT_DEV=1).
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let host = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1".into());
    let http = reqwest::Client::new();
    let mail = Arc::new(Mail::default());
    let (local_acct, local_sig, phone_acct, phone_sig);
    if let (Some(a), Some(s)) = (env("KOCHUKUNJ_ACCOUNT_URL"), env("KOCHUKUNJ_SIGNAL_URL")) {
        (local_acct, local_sig) = (a.clone(), s.clone());
        (phone_acct, phone_sig) = (env("KOCHUKUNJ_PHONE_ACCOUNT_URL").unwrap_or(a), env("KOCHUKUNJ_PHONE_SIGNAL_URL").unwrap_or(s));
        http.post(format!("{local_acct}/v1/auth/email/start")).json(&serde_json::json!({"email": "dev@example.com"})).send().await?.error_for_status()?;
        let log = env("KOCHUKUNJ_DEVSTACK_MAIL_LOG").ok_or_else(|| anyhow::anyhow!("set KOCHUKUNJ_DEVSTACK_MAIL_LOG to the account service's output file"))?;
        let mut code = None;
        for _ in 0..50 {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            code = std::fs::read_to_string(&log).ok().and_then(|t| t.lines().rev().find_map(|l| l.strip_prefix("[dev mail] sign-in code for dev@example.com: ").map(|c| c.trim().to_string())));
            if code.is_some() { break; }
        }
        mail.0.lock().unwrap().push(code.ok_or_else(|| anyhow::anyhow!("no sign-in code appeared in {log}"))?);
    } else {
        let account = Account::open(":memory:", mail.clone()).map_err(|e| anyhow::anyhow!("{e}"))?;
        let signal = kochukunj_signal::Signal::new(TicketVerifier::from_jwks(&account.jwks()).map_err(|e| anyhow::anyhow!("{e}"))?, account.clone());
        let a = tokio::net::TcpListener::bind("0.0.0.0:8788").await?;
        let s = tokio::net::TcpListener::bind("0.0.0.0:8789").await?;
        let acc2 = account.clone();
        tokio::spawn(async move { let _ = axum::serve(a, kochukunj_account::router(acc2)).await; });
        tokio::spawn(async move { let _ = axum::serve(s, kochukunj_signal::router(signal)).await; });
        // the desktop talks to the services locally; the phone is told the address it can reach
        (local_acct, local_sig) = ("http://127.0.0.1:8788".to_string(), "ws://127.0.0.1:8789/signal".to_string());
        (phone_acct, phone_sig) = (format!("http://{host}:8788"), format!("ws://{host}:8789/signal"));
        http.post(format!("{local_acct}/v1/auth/email/start")).json(&serde_json::json!({"email": "dev@example.com"})).send().await?;
    }
    let code = mail.0.lock().unwrap().last().cloned().ok_or_else(|| anyhow::anyhow!("no sign-in code"))?;
    let v: serde_json::Value = http.post(format!("{local_acct}/v1/auth/email/verify")).json(&serde_json::json!({"email": "dev@example.com", "code": code})).send().await?.json().await?;
    let cfg = kochukunj_remote_host::enroll(&local_acct, &local_sig, v["session"].as_str().ok_or_else(|| anyhow::anyhow!("sign-in failed: {v}"))?).await?;

    let dir = std::env::temp_dir().join(format!("kochukunj-devstack-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let rt = kochukunj_server::open_runtime(&dir.join("kochukunj.db"))?;
    rt.store.create_agent("Aria", "You are a helpful assistant.", "default", "", dir.to_str().unwrap())?;
    let api = kochukunj_server::router(rt.clone(), None);
    tokio::spawn(kochukunj_remote_host::run(cfg.clone(), rt, api, kochukunj_remote_host::new_status()));

    println!("devstack ready (phone reaches {phone_acct}). Pairing links last 2 minutes and work once.");
    loop {
        println!("PAIR {}", kochukunj_remote_host::pairing_url_as(&cfg, &phone_acct, &phone_sig).await?);
        tokio::time::sleep(std::time::Duration::from_secs(100)).await;
    }
}
