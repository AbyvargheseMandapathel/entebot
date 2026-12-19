//! Direct `claude -p` backend: one subprocess per turn, stream-json output, `--resume` for the
//! session. Unlike ACP the process does not outlive the turn; Claude Code keeps the conversation
//! on disk under the session id.
use crate::driver::{Driver, TurnCtx, TurnEvent};
use serde_json::Value;
use std::{path::{Path, PathBuf}, process::Stdio, sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex}};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::Notify,
};

/// Find the program to run: the user's override, `claude` on PATH, or the binary bundled with
/// the VS Code Claude Code extension.
pub fn resolve_program(custom: &str) -> Option<String> {
    if !custom.trim().is_empty() {
        return Some(custom.trim().to_string());
    }
    if crate::backends::on_path("claude") {
        return Some("claude".into());
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let ext = Path::new(&home).join(".vscode").join("extensions");
    let mut dirs: Vec<_> = std::fs::read_dir(ext)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("anthropic.claude-code-"))
        .collect();
    dirs.sort_by_key(|e| e.file_name());
    dirs.reverse(); // newest version name first
    for d in dirs {
        for exe in ["claude.exe", "claude"] {
            let p = d.path().join("resources").join("native-binary").join(exe);
            if p.is_file() {
                return Some(format!("\"{}\"", p.display()));
            }
        }
    }
    None
}

fn safe_token(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-:[]".contains(c))
}

pub struct Turn {
    pub reply: String,
    pub session_id: String,
}

/// Run one turn. `cancel` kills the process; the partial turn is reported as cancelled.
pub async fn run_turn(
    program: &str,
    cwd: &Path,
    session: Option<&str>,
    model: &str,
    mcp: Option<&Path>,
    prompt: &str,
    cancel: Arc<Notify>,
    mut on_activity: impl FnMut(String),
) -> anyhow::Result<Turn> {
    match once(program, cwd, session, model, mcp, prompt, &cancel, &mut on_activity).await {
        // A stale session id must not brick the agent: retry once with a fresh session.
        Err(e) if session.is_some() && e.to_string().contains("No conversation found") => {
            once(program, cwd, None, model, mcp, prompt, &cancel, &mut on_activity).await
        }
        r => r,
    }
}

async fn once(
    program: &str,
    cwd: &Path,
    session: Option<&str>,
    model: &str,
    mcp: Option<&Path>,
    prompt: &str,
    cancel: &Notify,
    on_activity: &mut impl FnMut(String),
) -> anyhow::Result<Turn> {
    std::fs::create_dir_all(cwd)?;
    // acceptEdits: file edits proceed, other tools that need approval are declined (-p cannot ask).
    let mut cmd = format!("{program} -p --output-format stream-json --verbose --permission-mode acceptEdits");
    if let Some(s) = session.filter(|s| safe_token(s)) {
        cmd.push_str(&format!(" --resume {s}"));
    }
    // "default" is an ACP menu entry, not a value `--model` accepts.
    if safe_token(model) && model != "default" {
        cmd.push_str(&format!(" --model {model}"));
    }
    if let Some(f) = mcp {
        cmd.push_str(&format!(" --mcp-config \"{}\" --allowedTools mcp__ente-browser", f.display()));
    }
    let mut child = crate::acp::shell(&cmd)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow::anyhow!("could not start `{program}`: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    // Prompt goes through stdin, so no shell quoting problems.
    stdin.write_all(prompt.as_bytes()).await?;
    drop(stdin);

    let err_task = tokio::spawn(async move {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s).await;
        s
    });

    let mut lines = BufReader::new(stdout).lines();
    let (mut text, mut sid, mut result): (String, String, Option<Result<String, String>>) = Default::default();
    loop {
        tokio::select! {
            _ = cancel.notified() => {
                let _ = child.kill().await;
                return Ok(Turn { reply: "(cancelled)".into(), session_id: sid });
            }
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                if let Some(s) = v["session_id"].as_str() { sid = s.to_string(); }
                match v["type"].as_str() {
                    Some("assistant") => for c in v["message"]["content"].as_array().into_iter().flatten() {
                        match c["type"].as_str() {
                            Some("text") => text.push_str(c["text"].as_str().unwrap_or("")),
                            Some("tool_use") => on_activity(c["name"].as_str().unwrap_or("tool").to_string()),
                            _ => {}
                        }
                    },
                    Some("result") => {
                        let r = v["result"].as_str().unwrap_or("").to_string();
                        result = Some(if v["is_error"].as_bool().unwrap_or(false) { Err(r) } else { Ok(r) });
                    }
                    _ => {}
                }
            }
        }
    }
    let _ = child.wait().await;
    let err = err_task.await.unwrap_or_default();
    match result {
        Some(Ok(r)) => Ok(Turn { reply: if r.trim().is_empty() { text } else { r }, session_id: sid }),
        Some(Err(e)) => anyhow::bail!("{e}"),
        None => anyhow::bail!("claude exited without a result{}", if err.trim().is_empty() { String::new() } else { format!("\n{}", err.trim()) }),
    }
}

/// `claude -p` as a `Driver`: stateless between turns, the session id carries the conversation.
pub struct CliDriver {
    program: String,
    cwd: PathBuf,
    model: Mutex<String>,
    session: Mutex<String>,
    running: Arc<AtomicBool>,
    cancel: Arc<Notify>,
    mcp_config: Option<PathBuf>,
}

impl CliDriver {
    pub fn new(program: String, cwd: PathBuf, model: String, session: String) -> Self {
        Self { program, cwd, model: Mutex::new(model), session: Mutex::new(session), running: Arc::default(), cancel: Arc::default(), mcp_config: None }
    }

    /// Give `claude` an MCP config file (and pre-approve its tools: `-p` cannot ask).
    pub fn with_mcp_config(mut self, file: PathBuf) -> Self { self.mcp_config = Some(file); self }
}

struct RunGuard(Arc<AtomicBool>);
impl Drop for RunGuard {
    fn drop(&mut self) { self.0.store(false, Ordering::SeqCst); }
}

#[async_trait::async_trait]
impl Driver for CliDriver {
    fn alive(&self) -> bool { true }
    fn session_id(&self) -> String { self.session.lock().unwrap().clone() }
    async fn prompt(&self, text: &str, _ctx: &TurnCtx, on_event: &mut (dyn FnMut(TurnEvent) + Send)) -> anyhow::Result<String> {
        // `claude -p` cannot ask: permission requests are never raised here (see run_turn's mode).
        self.running.store(true, Ordering::SeqCst);
        let _guard = RunGuard(self.running.clone());
        let session = self.session.lock().unwrap().clone();
        let model = self.model.lock().unwrap().clone();
        let resume = Some(session.as_str()).filter(|s| !s.is_empty());
        let turn = run_turn(&self.program, &self.cwd, resume, &model, self.mcp_config.as_deref(), text, self.cancel.clone(), |title| {
            on_event(TurnEvent::Tool { title })
        }).await?;
        if !turn.session_id.is_empty() {
            *self.session.lock().unwrap() = turn.session_id;
        }
        Ok(turn.reply)
    }
    fn cancel(&self) -> bool {
        // Only while a turn runs: a stored notification would cancel the next turn instead.
        if self.running.load(Ordering::SeqCst) { self.cancel.notify_one(); true } else { false }
    }
    async fn set_model(&self, model: &str) -> anyhow::Result<()> {
        *self.model.lock().unwrap() = model.to_string();
        Ok(())
    }
}
