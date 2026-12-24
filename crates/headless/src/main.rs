//! `ente`: KochuKunj without a window, for Linux servers and VMs. Agents run here; you drive them from the
//! phone app (KochuKunj Remote) or, through an SSH tunnel, from a browser.
//!
//!   ente serve                 run the service (what systemd starts)
//!   ente signin --email you@x  sign this machine in to KochuKunj Remote (asks for the emailed code)
//!   ente pair                  show a QR code in the terminal for the phone to scan
//!   ente status | devices | revoke <id> | signout
//!
//! Every command but `serve` talks to the running service over its loopback API.
use std::{io::Write as _, path::PathBuf};

const DEFAULT_BIND: &str = "127.0.0.1:8787";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) if !c.starts_with('-') => (c.as_str(), r.to_vec()),
        _ => ("serve", args.clone()),
    };
    if let Err(e) = run(cmd, Opts(rest)) {
        eprintln!("ente: {e:#}");
        std::process::exit(1);
    }
}

fn run(cmd: &str, o: Opts) -> anyhow::Result<()> {
    match cmd {
        "help" | "-h" | "--help" => { print!("{}", HELP); Ok(()) }
        "version" | "--version" => { println!("ente {}", env!("CARGO_PKG_VERSION")); Ok(()) }
        "serve" => serve(o),
        "status" | "signin" | "pair" | "devices" | "revoke" | "signout" => {
            tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(client(cmd, o))
        }
        other => anyhow::bail!("unknown command `{other}`. Run `ente help`."),
    }
}

const HELP: &str = "\
ente: KochuKunj without a window, controlled from your phone.

Usage:
  ente serve [--bind ADDR] [--data DIR] [--web DIR]
  ente signin --email EMAIL [--account-url URL] [--signal-url URL] [--no-wait | --code CODE]
  ente pair [--light]       QR for the phone (--light: for terminals with a light background)
  ente status
  ente devices
  ente revoke DEVICE_ID
  ente signout

Environment:
  ENTE_DATA_DIR    data folder (default: $XDG_DATA_HOME/ente or ~/.local/share/ente; on Windows %LOCALAPPDATA%\\Ente\\data)
  ENTE_BIND        listen address for `serve` (default 127.0.0.1:8787)
  ENTE_URL         where the other commands find the service (default http://127.0.0.1:8787)
  ENTE_MASTER_KEY  vault secret; without it one is kept in DATA/master.key (mode 0600)
  ENTE_ACCOUNT_URL, ENTE_SIGNAL_URL  KochuKunj Remote servers
";

struct Opts(Vec<String>);
impl Opts {
    fn get(&self, name: &str) -> Option<String> {
        let flag = format!("--{name}");
        let eq = format!("--{name}=");
        let mut it = self.0.iter();
        while let Some(a) = it.next() {
            if *a == flag { return it.next().cloned(); }
            if let Some(v) = a.strip_prefix(&eq) { return Some(v.to_string()); }
        }
        None
    }
    fn has(&self, name: &str) -> bool { self.0.iter().any(|a| *a == format!("--{name}")) }
    fn positional(&self) -> Option<&String> { self.0.iter().find(|a| !a.starts_with("--")) }
}

// ---------- serve ----------

fn data_dir(o: &Opts) -> anyhow::Result<PathBuf> {
    if let Some(d) = o.get("data").or_else(|| std::env::var("ENTE_DATA_DIR").ok()) { return Ok(PathBuf::from(d)); }
    if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|x| !x.is_empty()) { return Ok(PathBuf::from(x).join("ente")); }
    // Windows has no HOME as a rule: keep data under %LOCALAPPDATA%\Ente, beside where the installer puts KochuKunj.
    if cfg!(windows) { if let Some(x) = std::env::var_os("LOCALAPPDATA").filter(|x| !x.is_empty()) { return Ok(PathBuf::from(x).join("Ente").join("data")); } }
    let home = std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("HOME is not set; pass --data DIR"))?;
    Ok(PathBuf::from(home).join(".local/share/ente"))
}

/// The web UI, if one is installed. Without it the service still serves the phone.
fn web_dir(o: &Opts) -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = o.get("web").or_else(|| std::env::var("ENTE_WEB_DIR").ok()).map(PathBuf::from).into_iter().collect();
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        c.push(dir.join("web"));
        c.push(dir.join("../share/ente/web")); // ~/.local/bin -> ~/.local/share/ente/web (install.sh)
    }
    c.push(PathBuf::from("/usr/share/ente/web"));
    c.push(PathBuf::from("web/dist"));
    c.into_iter().find(|d| d.join("index.html").exists())
}

/// A VM rarely has a desktop keyring (Secret Service), so the vault secret is kept in a file only this
/// user can read, beside the database but separate from it. ENTE_MASTER_KEY overrides it.
fn ensure_master_key(data: &std::path::Path) -> anyhow::Result<()> {
    if std::env::var("ENTE_MASTER_KEY").is_ok_and(|k| !k.is_empty()) { return Ok(()); }
    let file = data.join("master.key");
    let key = match std::fs::read_to_string(&file) {
        Ok(k) if !k.trim().is_empty() => k.trim().to_string(),
        _ => {
            let k = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            { use std::os::unix::fs::OpenOptionsExt; opts.mode(0o600); }
            opts.open(&file)?.write_all(k.as_bytes())?;
            k
        }
    };
    // Safe: nothing else runs yet; the async runtime is started after this.
    unsafe { std::env::set_var("ENTE_MASTER_KEY", key) };
    Ok(())
}

fn serve(o: Opts) -> anyhow::Result<()> {
    let data = data_dir(&o)?;
    std::fs::create_dir_all(&data)?;
    ensure_master_key(&data)?;
    let bind = o.get("bind").or_else(|| std::env::var("ENTE_BIND").ok()).unwrap_or_else(|| DEFAULT_BIND.into());
    let web = web_dir(&o);

    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(async move {
        let rt = entebot_server::open_runtime(&data.join("entebot.db"))?;
        let (router, remote) = entebot_server::router_and_remote(rt.clone(), web.clone());
        let listener = tokio::net::TcpListener::bind(&bind).await.map_err(|e| anyhow::anyhow!("could not listen on {bind}: {e}"))?;
        let addr = listener.local_addr()?;
        rt.set_mcp_base(format!("http://127.0.0.1:{}", addr.port()));
        rt.start_scheduler();
        remote.start(); // reconnects phones if this machine is signed in to KochuKunj Remote

        println!("ente {} running", env!("CARGO_PKG_VERSION"));
        println!("  data   {}", data.display());
        println!("  api    http://{addr}");
        match &web {
            Some(w) => println!("  web UI http://{addr}  ({})", w.display()),
            None => println!("  web UI not installed (the phone app works without it)"),
        }
        if !addr.ip().is_loopback() {
            println!("  WARNING: listening on {addr}. The local API has no login: anyone who can reach this port controls your agents.");
            println!("           Prefer the default 127.0.0.1 and an SSH tunnel: ssh -L 8787:127.0.0.1:8787 this-vm");
        }
        println!("Next: `ente signin --email you@example.com`, then `ente pair` and scan the code with the KochuKunj app.");

        tokio::select! {
            _ = entebot_server::serve(listener, router) => {}
            _ = shutdown() => println!("ente: stopping"),
        }
        Ok(())
    })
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

// ---------- client commands ----------

struct Api { base: String, http: reqwest::Client }

impl Api {
    fn new(o: &Opts) -> Self {
        let base = o.get("url").or_else(|| std::env::var("ENTE_URL").ok()).unwrap_or_else(|| format!("http://{DEFAULT_BIND}"));
        Api { base: base.trim_end_matches('/').to_string(), http: reqwest::Client::new() }
    }
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<serde_json::Value>) -> anyhow::Result<serde_json::Value> {
        let mut req = self.http.request(method, format!("{}{path}", self.base));
        if let Some(b) = body { req = req.json(&b); }
        let res = req.send().await.map_err(|_| anyhow::anyhow!("the KochuKunj service is not running at {} (start it with `ente serve` or `systemctl --user start ente`)", self.base))?;
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        if !status.is_success() { anyhow::bail!("{}", if text.is_empty() { status.to_string() } else { text }); }
        Ok(if text.is_empty() { serde_json::Value::Null } else { serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text)) })
    }
    async fn get(&self, p: &str) -> anyhow::Result<serde_json::Value> { self.call(reqwest::Method::GET, p, None).await }
    async fn post(&self, p: &str, b: serde_json::Value) -> anyhow::Result<serde_json::Value> { self.call(reqwest::Method::POST, p, Some(b)).await }
}

async fn client(cmd: &str, o: Opts) -> anyhow::Result<()> {
    let api = Api::new(&o);
    match cmd {
        "status" => {
            let s = api.get("/api/remote/status").await?;
            let str_of = |k: &str| s.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            println!("service     running at {}", api.base);
            println!("remote      {}", if s["configured"] == true { "configured" } else { "not configured (set ENTE_ACCOUNT_URL and ENTE_SIGNAL_URL, or pass them to signin)" });
            println!("signed in   {}", if s["signed_in"] == true { format!("yes ({})", str_of("email")) } else { "no".into() });
            println!("vault       {}", if s["can_store"] == true { "encrypted" } else { "unavailable" });
            let link = &s["link"];
            let state = link.get("state").and_then(|v| v.as_str()).or_else(|| link.as_object().and_then(|m| m.keys().next().map(|k| k.as_str()))).unwrap_or("unknown");
            let err = link.get("error").and_then(|v| v.as_str()).filter(|e| !e.is_empty());
            println!("phone link  {state}{}", err.map(|e| format!(" ({e})")).unwrap_or_default());
        }
        "signin" => {
            let email = o.get("email").ok_or_else(|| anyhow::anyhow!("usage: ente signin --email you@example.com"))?;
            // Two steps for scripts and remote shells with no keyboard: `--no-wait` only sends the code,
            // `--code CODE` only checks it. Without either, it does both and asks for the code here.
            let given = o.get("code");
            if given.is_none() {
                api.post("/api/remote/signin/start", serde_json::json!({
                    "email": email, "account_url": o.get("account-url"), "signal_url": o.get("signal-url"),
                })).await?;
                if o.has("no-wait") { println!("We emailed a code to {email}. Finish with: ente signin --email {email} --code CODE"); return Ok(()); }
            }
            let code = match given {
                Some(c) => c,
                None => {
                    print!("We emailed a code to {email}. Code: ");
                    std::io::stdout().flush()?;
                    let mut c = String::new();
                    std::io::stdin().read_line(&mut c)?;
                    c
                }
            };
            api.post("/api/remote/signin/verify", serde_json::json!({"email": email, "code": code.trim()})).await?;
            println!("Signed in. Run `ente pair` to connect your phone.");
        }
        "pair" => {
            let r = api.post("/api/remote/pair", serde_json::json!({})).await?;
            let url = r["url"].as_str().ok_or_else(|| anyhow::anyhow!("no pairing link in the reply"))?;
            println!("{}", terminal_qr(url, o.has("light"))?);
            println!("Scan this with the KochuKunj app on your phone, or paste the link:\n  {url}");
            println!("The code expires in {} seconds.", r["expires_in"].as_u64().unwrap_or(120));
        }
        "devices" => {
            let list = api.get("/api/remote/devices").await?;
            let items = list.as_array().cloned().unwrap_or_default();
            if items.is_empty() { println!("No phones paired."); }
            for d in items {
                let f = |k: &str| d.get(k).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_default();
                println!("{}  {}", f("id"), f("name"));
            }
        }
        "revoke" => {
            let id = o.positional().ok_or_else(|| anyhow::anyhow!("usage: ente revoke DEVICE_ID (see `ente devices`)"))?;
            api.call(reqwest::Method::DELETE, &format!("/api/remote/devices/{id}"), None).await?;
            println!("Removed {id}.");
        }
        "signout" => {
            api.post("/api/remote/signout", serde_json::json!({})).await?;
            println!("Signed out. Paired phones can no longer connect.");
        }
        _ => unreachable!(),
    }
    Ok(())
}

/// A QR code drawn with half-block characters. Most terminals have a dark background, so by default
/// the colours are swapped to keep the code dark-on-light, which is what scanners expect.
fn terminal_qr(text: &str, light_terminal: bool) -> anyhow::Result<String> {
    use qrcode::render::unicode::Dense1x2;
    let code = qrcode::QrCode::new(text.as_bytes())?;
    let mut r = code.render::<Dense1x2>();
    r.quiet_zone(true);
    if !light_terminal { r.dark_color(Dense1x2::Light).light_color(Dense1x2::Dark); }
    Ok(r.build())
}
