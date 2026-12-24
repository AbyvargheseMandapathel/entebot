//! Claude via the Claude Agent SDK, run in a small Node sidecar (see `sidecar/claude.mjs`).
//! Signs in with the user's own Claude account; the sidecar is isolated from their Claude Code
//! setup, and every permission question comes back here to the broker (policy engine + user).
use crate::{broker::PermissionOption, driver::{Driver, TurnCtx, TurnEvent}};
use serde_json::{json, Value};
use std::{path::Path, process::Stdio, sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex}};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, process::{Child, ChildStdin}, sync::mpsc};

const SCRIPT: &str = include_str!("sidecar/claude.mjs");

pub struct SdkClient {
    stdin: tokio::sync::Mutex<ChildStdin>,
    rx: tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>,
    alive: Arc<AtomicBool>,
    running: AtomicBool,
    session: Mutex<String>,
    model: Mutex<String>,
    cwd: String,
    mcp_url: Option<String>,
    browser: bool,
    _child: Child,
}

impl SdkClient {
    /// `sdk_dir` is the managed install folder that holds `node_modules/@anthropic-ai/claude-agent-sdk`.
    pub async fn start(sdk_dir: &Path, cwd: &Path, resume: Option<&str>, mcp_url: Option<String>, browser: bool, api_key: Option<String>) -> anyhow::Result<Self> {
        let script = sdk_dir.join("kochukunj-claude-sidecar.mjs");
        std::fs::create_dir_all(sdk_dir)?;
        std::fs::write(&script, SCRIPT)?;
        let mut cmd = crate::acp::shell(&format!("node \"{}\"", script.display()));
        // API-key mode passes the key to the SDK; account mode makes sure no stray key overrides the login.
        match &api_key {
            Some(k) => { cmd.env("ANTHROPIC_API_KEY", k); }
            None => { cmd.env_remove("ANTHROPIC_API_KEY").env_remove("ANTHROPIC_AUTH_TOKEN"); }
        }
        let mut child = cmd.env("KOCHUKUNJ_SDK_DIR", sdk_dir)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true)
            .spawn().map_err(|e| anyhow::anyhow!("could not start Node.js (is it installed?): {e}"))?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
        let alive = Arc::new(AtomicBool::new(true));
        let a2 = alive.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                if let Ok(v) = serde_json::from_str::<Value>(&l) { if tx.send(v).is_err() { break; } }
            }
            a2.store(false, Ordering::SeqCst);
        });
        // The sidecar says "ready" once the SDK loaded, or "error" (and exits) when it cannot.
        match tokio::time::timeout(std::time::Duration::from_secs(30), rx.recv()).await {
            Ok(Some(v)) if v["t"] == "ready" => {}
            Ok(Some(v)) if v["t"] == "error" => anyhow::bail!("{}", v["message"].as_str().unwrap_or("sidecar failed")),
            _ => anyhow::bail!("the Claude sidecar did not start. Is Node.js installed?"),
        }
        Ok(Self {
            stdin: tokio::sync::Mutex::new(stdin), rx: tokio::sync::Mutex::new(rx), alive, running: AtomicBool::new(false),
            session: Mutex::new(resume.unwrap_or("").into()), model: Mutex::new(String::new()),
            cwd: cwd.to_string_lossy().into(), mcp_url, browser, _child: child,
        })
    }

    async fn write(&self, v: Value) -> anyhow::Result<()> {
        let mut s = self.stdin.lock().await;
        s.write_all(format!("{v}\n").as_bytes()).await?;
        s.flush().await?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl Driver for SdkClient {
    fn alive(&self) -> bool { self.alive.load(Ordering::SeqCst) }
    fn session_id(&self) -> String { self.session.lock().unwrap().clone() }
    async fn prompt(&self, text: &str, ctx: &TurnCtx, on_event: &mut (dyn FnMut(TurnEvent) + Send)) -> anyhow::Result<String> {
        let mut rx = self.rx.lock().await; // one turn at a time
        self.running.store(true, Ordering::SeqCst);
        let resume = self.session_id();
        let model = self.model.lock().unwrap().clone();
        let r = async {
            self.write(json!({"t":"prompt","text":text,"cwd":self.cwd,"model":model,
                "resume":(!resume.is_empty()).then_some(resume),"mcp_url":self.mcp_url,"browser":self.browser})).await?;
            loop {
                let Some(m) = rx.recv().await else { anyhow::bail!("the Claude sidecar exited") };
                match m["t"].as_str() {
                    Some("session") => *self.session.lock().unwrap() = m["id"].as_str().unwrap_or("").into(),
                    Some("delta") => { if let Some(t) = m["text"].as_str() { on_event(TurnEvent::Delta { text: t.into() }); } }
                    Some("tool_use") => on_event(TurnEvent::Tool { title: m["name"].as_str().unwrap_or("tool").into() }),
                    Some("usage") => {
                        let n = |k: &str| m[k].as_u64().unwrap_or(0);
                        on_event(TurnEvent::Usage { input: n("input"), cached: n("cached"), cache_write: n("cache_write"), output: n("output"), cost: m["cost"].as_f64(), model: m["model"].as_str().map(String::from) });
                    }
                    Some("result") => return Ok(m["text"].as_str().unwrap_or("").to_string()),
                    Some("error") => anyhow::bail!("{}", m["message"].as_str().unwrap_or("Claude failed")),
                    Some("permission") => {
                        let title = format!("{}: {}", m["tool"].as_str().unwrap_or("tool"), m["input"].as_str().unwrap_or(""));
                        let opts = vec![
                            PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
                            PermissionOption { id: "reject".into(), name: "Reject".into(), kind: "reject_once".into() },
                        ];
                        let allow = ctx.broker.request(&ctx.agent_id, &ctx.access, &title, opts).await.as_deref() == Some("allow");
                        self.write(json!({"t":"permission_result","id":m["id"],"allow":allow,"message":"The user declined this action."})).await?;
                    }
                    _ => {}
                }
            }
        }.await;
        self.running.store(false, Ordering::SeqCst);
        r
    }
    fn cancel(&self) -> bool {
        if !self.running.load(Ordering::SeqCst) { return false; }
        // Best effort from a sync context: a short task writes the cancel line.
        if let Ok(mut s) = self.stdin.try_lock() {
            use tokio::io::AsyncWriteExt as _;
            let _ = futures_lite_block(async { s.write_all(b"{\"t\":\"cancel\"}\n").await });
        }
        true
    }
    async fn set_model(&self, model: &str) -> anyhow::Result<()> { *self.model.lock().unwrap() = model.into(); Ok(()) }
}

fn futures_lite_block<F: std::future::Future>(f: F) -> F::Output { tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(f)) }
