//! Minimal ACP client: JSON-RPC 2.0, newline-delimited over a child process's stdio.
//! One long-lived process + session per agent, so the agent keeps its own context.
use crate::{broker::PermissionOption, driver::{Driver, TurnCtx, TurnEvent}};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    process::Stdio,
    sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, oneshot},
};

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;
type Sink = Arc<Mutex<Option<mpsc::UnboundedSender<Update>>>>;
type CtxCell = Arc<Mutex<Option<TurnCtx>>>;

/// What a turn reports while the agent works.
pub enum Update {
    Text(String),
    Tool(String),
}

#[derive(serde::Serialize, Clone, Debug)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
}

pub struct AcpClient {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: AtomicU64,
    sink: Sink,
    /// Who the running turn belongs to, for answering permission requests.
    ctx: CtxCell,
    stderr: Arc<Mutex<String>>,
    dead: Arc<AtomicBool>,
    _child: Child, // kill_on_drop
    pub session_id: String,
    /// Models the agent offers (from `session/new`).
    pub models: Vec<ModelInfo>,
    pub current_model: String,
    /// Set when the agent exposes its model as a config option (newer ACP).
    model_config_id: Option<String>,
    /// Permission modes the agent offers (`session/new` -> modes), and the one it started in.
    modes: Vec<String>,
    initial_mode: String,
    mode: Mutex<String>,
}

pub(crate) fn shell(cmd: &str) -> Command {
    let mut c = shell_inner(cmd);
    // Managed CLI installs win over the system PATH.
    c.env("PATH", crate::backends::augmented_path());
    c
}

fn shell_inner(cmd: &str) -> Command {
    #[cfg(windows)]
    {
        let mut c = Command::new("cmd");
        // raw_arg: std would escape inner quotes as \" which cmd.exe does not understand.
        // The outer quotes are stripped by cmd /C, so quoted paths inside survive.
        c.arg("/C").raw_arg(format!("\"{cmd}\""));
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = Command::new("sh");
        c.arg("-c").arg(cmd);
        c
    }
}

impl AcpClient {
    pub fn alive(&self) -> bool {
        !self.dead.load(Ordering::SeqCst)
    }

    /// Start the agent process, run the handshake, and open (or resume) a session in `cwd`.
    pub async fn start(command: &str, cwd: &Path, resume: Option<&str>) -> anyhow::Result<Self> {
        Self::start_with(command, cwd, resume, vec![]).await
    }

    /// Like `start`, also handing the agent MCP servers (ACP `mcpServers` entries) to use.
    pub async fn start_with(command: &str, cwd: &Path, resume: Option<&str>, mcp: Vec<Value>) -> anyhow::Result<Self> {
        std::fs::create_dir_all(cwd)?;
        let mut child = shell(command)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| anyhow::anyhow!("could not start `{command}`: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr_pipe = child.stderr.take().unwrap();

        let pending: Pending = Arc::default();
        let sink: Sink = Arc::default();
        let ctx: CtxCell = Arc::default();
        let stderr: Arc<Mutex<String>> = Arc::default();
        let dead = Arc::new(AtomicBool::new(false));
        let (out, mut out_rx) = mpsc::unbounded_channel::<String>();

        // Single writer task owns stdin.
        tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.write_all(b"\n").await.is_err() {
                    break;
                }
                let _ = stdin.flush().await;
            }
        });

        let se = stderr.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr_pipe).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let mut s = se.lock().unwrap();
                s.push_str(&l);
                s.push('\n');
                if s.len() > 4000 {
                    let mut cut = s.len() - 3000;
                    while !s.is_char_boundary(cut) { cut += 1; }
                    *s = s[cut..].to_string();
                }
            }
        });

        tokio::spawn(read_loop(stdout, pending.clone(), sink.clone(), ctx.clone(), dead.clone(), out.clone()));

        let mut this = Self {
            out,
            pending,
            next: AtomicU64::new(1),
            sink,
            ctx,
            stderr,
            dead,
            _child: child,
            session_id: String::new(),
            models: vec![],
            current_model: String::new(),
            model_config_id: None,
            modes: vec![],
            initial_mode: String::new(),
            mode: Mutex::new(String::new()),
        };

        // The first run may download the agent (npx), so allow a long wait.
        let init = this
            .request("initialize", json!({
                "protocolVersion": 1,
                "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false } },
                "clientInfo": { "name": "kochukunj", "version": env!("CARGO_PKG_VERSION") }
            }), Some(Duration::from_secs(240)))
            .await?;
        let can_load = init["agentCapabilities"]["loadSession"].as_bool().unwrap_or(false);
        let cwd_s = cwd.to_string_lossy().to_string();
        this.session_id = match resume.filter(|_| can_load) {
            Some(id) => {
                // A stale session id must not brick the agent: fall back to a fresh session.
                let p = json!({"sessionId": id, "cwd": cwd_s, "mcpServers": mcp});
                match this.request("session/load", p, Some(Duration::from_secs(60))).await {
                    Ok(r) => {
                        // Same details as a new session, or set_model would use the wrong method.
                        let (models, current, cfg, modes, mode) = session_info(&r);
                        this.modes = modes;
                        *this.mode.lock().unwrap() = mode.clone();
                        this.initial_mode = mode;
                        this.models = models;
                        this.current_model = current;
                        this.model_config_id = cfg;
                        id.to_string()
                    }
                    Err(_) => this.new_session_into(&cwd_s, &mcp).await?,
                }
            }
            None => this.new_session_into(&cwd_s, &mcp).await?,
        };
        Ok(this)
    }

    async fn new_session_into(&mut self, cwd: &str, mcp: &[Value]) -> anyhow::Result<String> {
        let (sid, models, current, cfg, modes, mode) = self.new_session(cwd, mcp).await?;
        self.modes = modes;
        *self.mode.lock().unwrap() = mode.clone();
        self.initial_mode = mode;
        self.models = models;
        self.current_model = current;
        self.model_config_id = cfg;
        Ok(sid)
    }

    async fn new_session(&self, cwd: &str, mcp: &[Value]) -> anyhow::Result<(String, Vec<ModelInfo>, String, Option<String>, Vec<String>, String)> {
        let r = self
            .request("session/new", json!({"cwd": cwd, "mcpServers": mcp}), Some(Duration::from_secs(60)))
            .await?;
        let sid = r["sessionId"].as_str().ok_or_else(|| anyhow::anyhow!("agent returned no sessionId"))?.to_string();
        let (models, current, cfg, modes, mode) = session_info(&r);
        Ok((sid, models, current, cfg, modes, mode))
    }

    async fn request(&self, method: &str, params: Value, timeout: Option<Duration>) -> anyhow::Result<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        if self.out.send(line).is_err() {
            self.pending.lock().unwrap().remove(&id);
            anyhow::bail!("agent process is not running{}", self.stderr_tail());
        }
        let res = match timeout {
            Some(t) => tokio::time::timeout(t, rx).await.map_err(|_| {
                self.pending.lock().unwrap().remove(&id);
                anyhow::anyhow!("`{method}` timed out{}", self.stderr_tail())
            })?,
            None => rx.await,
        };
        match res {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => {
                if e == "agent process exited" { tokio::time::sleep(Duration::from_millis(400)).await; }
                anyhow::bail!("{method} failed: {e}{}", self.stderr_tail())
            }
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(400)).await; // let stderr drain
                anyhow::bail!("agent exited during `{method}`{}", self.stderr_tail())
            }
        }
    }

    fn stderr_tail(&self) -> String {
        let s = self.stderr.lock().unwrap();
        if s.trim().is_empty() { String::new() } else { format!("\n{}", s.trim()) }
    }

    /// Send one user prompt and collect the agent's reply text. Tool use goes to `on_event`;
    /// permission requests go through `ctx.broker`.
    pub async fn prompt(&self, text: &str, ctx: &TurnCtx, on_event: &mut (dyn FnMut(TurnEvent) + Send)) -> anyhow::Result<String> {
        // Ask first passes through the provider's own manual mode; Full access restores its start mode.
        let want = if ctx.access == "ask" {
            self.modes.iter().find(|m| m.as_str() == "default").cloned()
        } else if !self.initial_mode.is_empty() {
            Some(self.initial_mode.clone())
        } else { None };
        if let Some(w) = want {
            if *self.mode.lock().unwrap() != w {
                match self.request("session/set_mode", json!({"sessionId": self.session_id, "modeId": w}), Some(Duration::from_secs(20))).await {
                    Ok(_) => *self.mode.lock().unwrap() = w,
                    Err(e) => on_event(TurnEvent::Note { text: format!("could not switch permission mode: {e}") }),
                }
            }
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        *self.sink.lock().unwrap() = Some(tx);
        *self.ctx.lock().unwrap() = Some(ctx.clone());
        let params = json!({"sessionId": self.session_id, "prompt": [{"type": "text", "text": text}]});
        let fut = self.request("session/prompt", params, None);
        tokio::pin!(fut);
        let mut reply = String::new();
        let result = loop {
            tokio::select! {
                r = &mut fut => break r,
                Some(u) = rx.recv() => match u {
                    Update::Text(t) => { on_event(TurnEvent::Delta { text: t.clone() }); reply.push_str(&t); }
                    Update::Tool(title) => on_event(TurnEvent::Tool { title }),
                },
            }
        };
        *self.sink.lock().unwrap() = None;
        *self.ctx.lock().unwrap() = None;
        while let Ok(u) = rx.try_recv() {
            if let Update::Text(t) = u { reply.push_str(&t); }
        }
        let r = result?;
        if reply.trim().is_empty() {
            return Ok(match r["stopReason"].as_str() {
                Some("cancelled") => "(cancelled)".to_string(),
                Some(why) => format!("(agent finished without text: {why})"),
                None => "(agent finished without text)".to_string(),
            });
        }
        Ok(reply)
    }

    /// Best-effort model switch (`session/set_model`); not every agent supports it.
    pub async fn set_model(&self, model: &str) -> anyhow::Result<()> {
        let (method, params) = match &self.model_config_id {
            Some(id) => ("session/set_config_option", json!({"sessionId": self.session_id, "configId": id, "value": model})),
            None => ("session/set_model", json!({"sessionId": self.session_id, "modelId": model})),
        };
        self.request(method, params, Some(Duration::from_secs(20))).await?;
        Ok(())
    }

    /// Ask the agent to stop the current turn.
    pub fn cancel(&self) {
        let l = json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": self.session_id}});
        let _ = self.out.send(l.to_string());
    }
}

/// Models, model config id and modes from a `session/new` or `session/load` response.
fn session_info(r: &Value) -> (Vec<ModelInfo>, String, Option<String>, Vec<String>, String) {
    let mut models: Vec<ModelInfo> = r["models"]["availableModels"].as_array().into_iter().flatten().filter_map(|m| {
        let id = m["modelId"].as_str()?.to_string();
        Some(ModelInfo { name: m["name"].as_str().unwrap_or(&id).to_string(), id })
        }).collect();
    let mut current = r["models"]["currentModelId"].as_str().unwrap_or("").to_string();
    let mut cfg = None;
        if models.is_empty() {
        // Newer ACP: the model is a select-type config option in category "model".
        if let Some(o) = r["configOptions"].as_array().into_iter().flatten().find(|o| o["category"] == "model") {
            cfg = o["id"].as_str().map(str::to_string);
            current = o["currentValue"].as_str().unwrap_or("").to_string();
            // Options are flat, or grouped as {group, options:[...]}.
        let flat = o["options"].as_array().into_iter().flatten().flat_map(|x| {
                if x["options"].is_array() { x["options"].as_array().unwrap().clone() } else { vec![x.clone()] }
            });
        models = flat.filter_map(|m| {
            let id = m["value"].as_str()?.to_string();
                Some(ModelInfo { name: m["name"].as_str().unwrap_or(&id).to_string(), id })
            }).collect();
        }
        }
    let modes = r["modes"]["availableModes"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_string)).collect();
    let mode = r["modes"]["currentModeId"].as_str().unwrap_or("").to_string();
    (models, current, cfg, modes, mode)
}

async fn read_loop(
    stdout: tokio::process::ChildStdout,
    pending: Pending,
    sink: Sink,
    ctx_cell: CtxCell,
    dead: Arc<AtomicBool>,
    out: mpsc::UnboundedSender<String>,
) {
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue }; // ignore non-JSON noise
        let id = v.get("id").cloned();
        match (v.get("method").and_then(Value::as_str), id) {
            // Response to one of our requests.
            (None, Some(id)) => {
                let Some(n) = id.as_u64() else { continue };
                if let Some(tx) = pending.lock().unwrap().remove(&n) {
                    let r = match v.get("error") {
                        Some(e) => Err(e["message"].as_str().unwrap_or("error").to_string()),
                        None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    let _ = tx.send(r);
                }
            }
            // Request from the agent: it expects an answer.
            (Some("session/request_permission"), Some(id)) => {
                // Answered off the read loop: Ask first can wait on the user for a long time.
                let ctx = ctx_cell.lock().unwrap().clone();
                let params = v["params"].clone();
                let out = out.clone();
                tokio::spawn(async move {
                    let options: Vec<PermissionOption> = params["options"].as_array().into_iter().flatten().filter_map(|o| {
                        Some(PermissionOption {
                            id: o["optionId"].as_str()?.to_string(),
                            name: o["name"].as_str().unwrap_or("").to_string(),
                            kind: o["kind"].as_str().unwrap_or("").to_string(),
                        })
                    }).collect();
                    let title = params["toolCall"]["title"].as_str().unwrap_or("Permission requested").to_string();
                    let chosen = match ctx {
                        Some(c) => c.broker.request(&c.agent_id, &c.access, &title, options).await,
                        None => None,
                    };
                    let outcome = match chosen {
                        Some(oid) => json!({"outcome": "selected", "optionId": oid}),
                        None => json!({"outcome": "cancelled"}),
                    };
                    let _ = out.send(json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}).to_string());
                });
            }
            (Some(_), Some(id)) => {
                let _ = out.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not supported"}}).to_string());
            }
            // Notification.
            (Some("session/update"), None) => {
                let u = &v["params"]["update"];
                let up = match u["sessionUpdate"].as_str() {
                    Some("agent_message_chunk") if u["content"]["type"] == "text" => {
                        u["content"]["text"].as_str().map(|t| Update::Text(t.to_string()))
                    }
                    Some("tool_call") => u["title"].as_str().map(|t| Update::Tool(t.to_string())),
                    _ => None,
                };
                if let (Some(up), Some(tx)) = (up, sink.lock().unwrap().as_ref()) {
                    let _ = tx.send(up);
                }
            }
            _ => {}
        }
    }
    // Process ended: fail everything still waiting.
    dead.store(true, Ordering::SeqCst);
    for (_, tx) in pending.lock().unwrap().drain() {
        let _ = tx.send(Err("agent process exited".into()));
    }
}

#[async_trait::async_trait]
impl Driver for AcpClient {
    fn alive(&self) -> bool { AcpClient::alive(self) }
    fn session_id(&self) -> String { self.session_id.clone() }
    async fn prompt(&self, text: &str, ctx: &TurnCtx, on_event: &mut (dyn FnMut(TurnEvent) + Send)) -> anyhow::Result<String> {
        AcpClient::prompt(self, text, ctx, on_event).await
    }
    fn cancel(&self) -> bool { AcpClient::cancel(self); true }
    async fn set_model(&self, model: &str) -> anyhow::Result<()> { AcpClient::set_model(self, model).await }
}
