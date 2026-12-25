//! The KochuKunj account service. Configuration comes from the environment; it listens on plain HTTP and
//! expects a TLS-terminating proxy (Caddy, nginx) in front of it. See deploy/README.md.
use kochukunj_account::{Account, Mailer, Options, mail::{ConsoleMailer, ResendMailer}};
use std::{net::SocketAddr, sync::Arc};

fn env(k: &str) -> Option<String> { std::env::var(k).ok().filter(|v| !v.is_empty()) }

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dev = env("KOCHUKUNJ_ACCOUNT_DEV").as_deref() == Some("1");
    let token = env("KOCHUKUNJ_INTERNAL_TOKEN");
    match &token {
        Some(t) if t.len() >= 32 => {}
        Some(_) => return Err("KOCHUKUNJ_INTERNAL_TOKEN must be at least 32 characters".into()),
        None if dev => {}
        None => return Err("KOCHUKUNJ_INTERNAL_TOKEN is required (at least 32 characters, the same value as on Signal)".into()),
    }
    let signal_url = env("KOCHUKUNJ_SIGNAL_INTERNAL_URL");
    if let Some(u) = &signal_url { kochukunj_remote::transport::check_secure(u, "http").map_err(|e| format!("KOCHUKUNJ_SIGNAL_INTERNAL_URL: {e}"))?; }
    let mailer: Arc<dyn Mailer> = match (env("RESEND_API_KEY"), env("KOCHUKUNJ_MAIL_FROM")) {
        (Some(k), Some(from)) => Arc::new(ResendMailer::new(&k, &from)),
        (Some(_), None) => return Err("KOCHUKUNJ_MAIL_FROM is required with RESEND_API_KEY, e.g. \"KochuKunj <login@yourdomain.com>\"".into()),
        _ if dev => { eprintln!("account: DEV MODE, sign-in codes are printed to the console"); Arc::new(ConsoleMailer) }
        _ => return Err("no mail provider: set RESEND_API_KEY and KOCHUKUNJ_MAIL_FROM (or KOCHUKUNJ_ACCOUNT_DEV=1 for local testing only)".into()),
    };
    // Optional: a Firebase service account file turns on push notifications to phones.
    let pusher: Option<Arc<dyn kochukunj_account::push::Pusher>> = match env("KOCHUKUNJ_FCM_SERVICE_ACCOUNT") {
        Some(path) => {
            let json = std::fs::read_to_string(&path).map_err(|e| format!("KOCHUKUNJ_FCM_SERVICE_ACCOUNT: cannot read {path}: {e}"))?;
            Some(Arc::new(kochukunj_account::push::Fcm::from_service_account(&json).map_err(|e| format!("KOCHUKUNJ_FCM_SERVICE_ACCOUNT: {e}"))?))
        }
        None => { eprintln!("account: push notifications are off (set KOCHUKUNJ_FCM_SERVICE_ACCOUNT to turn them on)"); None }
    };
    // Optional: the hosting service (one container per customer). Its secret, its address, and its page's origin.
    let hosting_token = env("KOCHUKUNJ_HOSTING_TOKEN");
    if hosting_token.as_ref().is_some_and(|t| t.len() < 32) { return Err("KOCHUKUNJ_HOSTING_TOKEN must be at least 32 characters".into()); }
    if hosting_token.is_some() && hosting_token == token { return Err("KOCHUKUNJ_HOSTING_TOKEN must differ from KOCHUKUNJ_INTERNAL_TOKEN".into()); }
    let hosting_url = env("KOCHUKUNJ_HOSTING_URL").map(|u| u.trim_end_matches('/').to_string());
    if let Some(u) = &hosting_url { kochukunj_remote::transport::check_secure(u, "http").map_err(|e| format!("KOCHUKUNJ_HOSTING_URL: {e}"))?; }
    let web_origin = env("KOCHUKUNJ_WEB_ORIGIN").or_else(|| hosting_url.clone()).map(|u| u.trim_end_matches('/').to_string());
    let opts = Options { internal_token: token, signal_url, trust_proxy: env("KOCHUKUNJ_TRUST_PROXY").as_deref() == Some("1"), pusher, hosting_token, hosting_url, web_origin };
    let db = env("KOCHUKUNJ_ACCOUNT_DB").unwrap_or_else(|| "account.db".into());
    let bind = env("KOCHUKUNJ_ACCOUNT_BIND").unwrap_or_else(|| "127.0.0.1:8788".into());

    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(async move {
        let account = Account::open_with(&db, mailer, opts)?;
        let listener = tokio::net::TcpListener::bind(&bind).await?;
        eprintln!("account: listening on {bind}, database {db}");
        axum::serve(listener, kochukunj_account::router(account).into_make_service_with_connect_info::<SocketAddr>())
            .with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await?;
        Ok(())
    })
}
