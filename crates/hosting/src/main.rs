//! The KochuKunj hosting service. Configuration comes from the environment; it listens on plain HTTP behind a
//! TLS-terminating proxy, on the machine whose Docker runs the servers. See deploy/hosting/README.md.
use anyhow::{Context, Result, bail};
use kochukunj_hosting::{Config, Hosting, backup::{self, Backups, Kind, Restic}, docker::{Containers, Docker}, plans, store::Store, stripe::Stripe};
use std::{sync::Arc, time::Duration};

fn env(k: &str) -> Option<String> { std::env::var(k).ok().filter(|v| !v.is_empty()) }
fn need(k: &str) -> Result<String> { env(k).with_context(|| format!("{k} is required (see deploy/hosting/README.md)")) }
fn number(k: &str, default: i64, min: i64) -> Result<i64> {
    let n = env(k).map(|v| v.parse::<i64>().with_context(|| format!("{k} must be a number"))).transpose()?.unwrap_or(default);
    if n < min { bail!("{k} must be at least {min}"); }
    Ok(n)
}
fn url(k: &str, kind: &str) -> Result<String> {
    let u = need(k)?.trim_end_matches('/').to_string();
    kochukunj_remote::transport::check_secure(&u, kind).with_context(|| k.to_string())?;
    Ok(u)
}

fn main() -> Result<()> {
    let token = need("KOCHUKUNJ_HOSTING_TOKEN")?;
    if token.len() < 32 { bail!("KOCHUKUNJ_HOSTING_TOKEN must be at least 32 characters"); }
    let plans_file = need("KOCHUKUNJ_HOSTING_PLANS")?;
    let plans = plans(&std::fs::read_to_string(&plans_file).with_context(|| format!("cannot read {plans_file}"))?)?;
    let (account_url, signal_url) = (url("KOCHUKUNJ_ACCOUNT_URL", "http")?, url("KOCHUKUNJ_SIGNAL_URL", "ws")?);
    let account_internal_url = if env("KOCHUKUNJ_ACCOUNT_INTERNAL_URL").is_some() { url("KOCHUKUNJ_ACCOUNT_INTERNAL_URL", "http")? } else { account_url.clone() };
    let capacity_mb = number("KOCHUKUNJ_HOSTING_CAPACITY_MB", 0, 0)? as u64;
    if capacity_mb == 0 { bail!("KOCHUKUNJ_HOSTING_CAPACITY_MB is required: the memory this machine has for servers"); }
    let stripe = match (env("STRIPE_SECRET_KEY"), env("STRIPE_WEBHOOK_SECRET")) {
        (Some(k), Some(w)) => Stripe::new(&k, &w),
        (None, None) => Stripe::off(),
        _ => bail!("set both STRIPE_SECRET_KEY and STRIPE_WEBHOOK_SECRET, or neither while payments are off"),
    };
    let contact = env("KOCHUKUNJ_HOSTING_CONTACT").map(|c| kochukunj_hosting::contact_link(&c)).transpose().context("KOCHUKUNJ_HOSTING_CONTACT")?;
    let docker = Docker { image: env("KOCHUKUNJ_HOSTING_IMAGE").unwrap_or_else(|| "kochukunj:latest".into()), network: env("KOCHUKUNJ_HOSTING_NETWORK").unwrap_or_else(|| "kochukunj-hosted".into()),
        account_url: account_url.clone(), signal_url: signal_url.clone(), runtime: env("KOCHUKUNJ_HOSTING_RUNTIME"), disk_quota: env("KOCHUKUNJ_HOSTING_DISK_QUOTA").as_deref() != Some("0") };
    if !docker.disk_quota { eprintln!("hosting: WARNING: disk limits are off; one customer can fill the disk for everyone"); }
    let cfg = Config { plans, public_url: url("KOCHUKUNJ_HOSTING_PUBLIC_URL", "http")?, account_url, signal_url, account_internal_url, token, capacity_mb, contact,
        max_per_account: number("KOCHUKUNJ_HOSTING_MAX_PER_ACCOUNT", 5, 1)? as usize, idle: number("KOCHUKUNJ_HOSTING_IDLE_MINUTES", 15, 5)? * 60, keep: number("KOCHUKUNJ_HOSTING_KEEP_DAYS", 14, 1)? * 86400,
        backup_hour: number("KOCHUKUNJ_BACKUP_HOUR", 3, 0)?.min(23) };
    let backups = backups(&docker)?;
    let db = env("KOCHUKUNJ_HOSTING_DB").unwrap_or_else(|| "hosting.db".into());
    let bind = env("KOCHUKUNJ_HOSTING_BIND").unwrap_or_else(|| "127.0.0.1:8790".into());

    // For the operator, beside the running service: hand out servers without Stripe.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        [] | ["check" | "backup-init" | "backup" | "backups" | "recover"] | ["backups", _] | ["restore", _] | ["restore", _, _] => {}
        ["grant", email, plan, name] => {
            let h = Hosting::new(cfg, Store::open(&db)?, Arc::new(docker), stripe, None);
            println!("Server {} is ready for {email}. It starts when they sign in at {}", h.grant(email, plan, name)?, h.cfg.public_url);
            return Ok(());
        }
        ["end", id] => {
            let h = Hosting::new(cfg, Store::open(&db)?, Arc::new(docker), stripe, None);
            h.end(id)?;
            println!("Ended. If it was in use, its data is erased after {} days.", h.cfg.keep / 86400);
            return Ok(());
        }
        ["list"] => {
            for s in Store::open(&db)?.all()? { println!("{}  {}  {}  {}  {}  {}", s.id, s.email, s.plan, s.billing.as_str(), if s.account_id.is_empty() { "not picked up" } else { &s.state }, s.name); }
            return Ok(());
        }
        _ => bail!("usage: kochukunj-hosting [check | list | grant EMAIL PLAN NAME | end ID | backup-init | backup | backups [ID] | restore ID [BACKUP] | recover]"),
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    if !matches!(args[..], [] | ["check"]) {
        let h = Hosting::new(cfg, Store::open(&db)?, Arc::new(docker), stripe, Some(backups.context("set KOCHUKUNJ_BACKUP_REPOSITORY and KOCHUKUNJ_BACKUP_PASSWORD first")?));
        return rt.block_on(backup_command(h, &args));
    }
    if backups.is_none() { eprintln!("hosting: WARNING: backups are off; if this disk fails, every customer's data is gone (see deploy/hosting/README.md)"); }
    if !stripe.on() { eprintln!("hosting: payments are off (no Stripe keys); give out servers with `kochukunj-hosting grant`"); }

    rt.block_on(async move {
        // `kochukunj-hosting check`: what setup.sh runs last.
        let check = docker.check_network().await;
        if std::env::args().nth(1).as_deref() == Some("check") { check?; println!("The network rules work."); return Ok(()); }
        // Not fatal: customers can still see their servers and pay. Nothing starts until it works.
        match check { Ok(()) => eprintln!("hosting: the network rules work"), Err(e) => eprintln!("hosting: ERROR: servers will not start: {e:#}") }
        if let Some(b) = &backups { b.clean().await.context("cannot end old backup containers")?; }
        let h = Hosting::new(cfg, Store::open(&db)?, Arc::new(docker), stripe, backups);
        let listener = tokio::net::TcpListener::bind(&bind).await?;
        eprintln!("hosting: listening on {bind}, database {db}");
        tokio::spawn(h.clone().run(Duration::from_secs(10)));
        tokio::spawn(h.clone().run_backups(Duration::from_secs(10)));
        axum::serve(listener, kochukunj_hosting::router(h)).with_graceful_shutdown(shutdown()).await?;
        Ok(())
    })
}

/// Where backups go. Only storage on another machine: a copy on this disk is lost with it.
fn backups(docker: &Docker) -> Result<Option<Arc<dyn Backups>>> {
    let (repo, password) = match (env("KOCHUKUNJ_BACKUP_REPOSITORY"), env("KOCHUKUNJ_BACKUP_PASSWORD")) {
        (Some(r), Some(p)) => (r, p),
        (None, None) => return Ok(None),
        _ => bail!("set both KOCHUKUNJ_BACKUP_REPOSITORY and KOCHUKUNJ_BACKUP_PASSWORD, or neither"),
    };
    if !["s3:", "rest:"].iter().any(|k| repo.starts_with(k)) { bail!("KOCHUKUNJ_BACKUP_REPOSITORY must start with s3: or rest:"); }
    if password.len() < 20 { bail!("KOCHUKUNJ_BACKUP_PASSWORD must be at least 20 characters"); }
    let given = [Some(repo), Some(password), env("AWS_ACCESS_KEY_ID"), env("AWS_SECRET_ACCESS_KEY"), env("AWS_DEFAULT_REGION")];
    let env = backup::ENV.iter().zip(given).filter_map(|(k, v)| Some((k.to_string(), v?))).collect();
    Ok(Some(Arc::new(Restic { docker: docker.clone(), image: self::env("KOCHUKUNJ_BACKUP_IMAGE").unwrap_or_else(|| "restic/restic:0.18.1".into()), env })))
}

/// The operator's backup commands. `backup` and `restore` ask the running service, which can keep a server off meanwhile.
async fn backup_command(h: Arc<Hosting>, args: &[&str]) -> Result<()> {
    let b = h.backups.clone().context("backups are off")?;
    let second = || tokio::time::sleep(Duration::from_secs(1));
    match *args {
        ["backup-init"] => { b.init().await?; println!("The place for backups is ready. Keep KOCHUKUNJ_BACKUP_PASSWORD somewhere else too: without it no backup can be read."); }
        ["backup"] => {
            h.db.set_meta(backup::ASKED, "1")?;
            println!("Asked the running service for a backup. Waiting; it goes on if you stop this command.");
            while !h.db.meta(backup::ASKED)?.is_empty() { second().await; }
            let r = h.db.meta(backup::RESULT)?;
            if r.starts_with("FAILED") { bail!(r); }
            println!("{r}");
        }
        ["backups"] => {
            println!("Last run: {}", Some(h.db.meta(backup::RESULT)?).filter(|r| !r.is_empty()).unwrap_or_else(|| "never".into()));
            let all = b.list().await?;
            for s in h.db.all()? {
                let own: Vec<_> = all.iter().filter(|x| x.server == s.id && x.is(Kind::Whole)).collect();
                println!("{}  {}  {} backups, newest {}  {}", s.id, s.email, own.len(), own.last().map(|x| x.time.get(..16).unwrap_or(&x.time)).unwrap_or("NONE"), s.name);
            }
        }
        ["backups", id] => for s in b.list().await?.iter().filter(|s| s.server == id && !s.is(Kind::Warm)) {
            println!("{}  {}{}", s.short(), s.time.get(..16).unwrap_or(&s.time), if s.is(Kind::BeforeRestore) { "  (what a restore replaced)" } else { "" });
        },
        ["restore", id, ref rest @ ..] => {
            let snap = h.ask_restore(id, rest.first().copied()).await?;
            println!("Restoring the backup {} of {}. Waiting for the running service; it goes on if you stop this command.", snap.short(), snap.time.get(..16).unwrap_or(&snap.time));
            let mut told = 0;
            loop {
                let s = h.db.get(id)?.context("the server was deleted")?;
                if s.restore.is_empty() { break; }
                if s.fails > told { told = s.fails; println!("That did not work; it is tried again. The reason is in the service's log."); }
                second().await;
            }
            println!("Restored. What was there before is kept for 7 days: see `kochukunj-hosting backups {id}`.");
        }
        ["recover"] => {
            for (s, ok) in h.recover().await? { println!("{}  {}  {}  {}", s.id, s.email, if ok || !s.claimed { "ok" } else { "NO BACKUP: its data is lost" }, s.name); }
            println!("The list of servers is back. The service now restores each one, then starts it when it is needed.");
        }
        _ => unreachable!("checked in main"),
    }
    Ok(())
}

async fn shutdown() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
