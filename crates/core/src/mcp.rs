//! Connectors: MCP servers the user adds once and switches on per agent.
//!
//! KochuKunj is the MCP client. It connects to each connector itself (HTTP or a local command on stdio)
//! and offers the tools through the agent's own KochuKunj MCP endpoint (see `browser::handle_mcp`), so every
//! backend gets them the same way, every call goes through the policy engine and the audit log, and
//! secrets (headers, environment variables) stay in KochuKunj's vault instead of being handed to the agent CLI.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    process::Stdio,
    sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc},
    time::Duration,
};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, process::{Child, ChildStdin}, sync::{oneshot, Mutex}};

const PROTOCOL: &str = "2025-06-18";
const START_TIMEOUT: Duration = Duration::from_secs(90); // npx may download the server first
const CALL_TIMEOUT: Duration = Duration::from_secs(180);
pub const MAX_CONNECTORS: usize = 50;

/// A connector as saved. Secret values are not here: they live in the vault under `mcp.<id>.<name>`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Connector {
    pub id: String,
    pub name: String,
    /// "http" (a URL) or "stdio" (a command KochuKunj starts).
    pub kind: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub command: String,
    /// HTTP header names (http) or environment variable names (stdio) whose values are in the vault.
    #[serde(default)]
    pub secrets: Vec<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Signs in through the browser (MCP OAuth); the tokens are in the vault (see `mcp_oauth`).
    #[serde(default)]
    pub oauth: bool,
}
fn yes() -> bool { true }

pub fn secret_id(connector: &str, name: &str) -> String { format!("mcp.{connector}.{name}") }

/// The prefix that keeps one connector's tools apart from another's: `github__create_issue`.
pub fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let s = s.trim_matches('_').to_string();
    let s: String = s.chars().take(24).collect();
    if s.is_empty() { "mcp".into() } else { s }
}

/// The tool name an agent sees. Model APIs allow `[A-Za-z0-9_-]{1,64}`.
pub fn exposed(connector_name: &str, tool: &str) -> String {
    let t: String = tool.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    format!("{}__{}", slug(connector_name), t).chars().take(64).collect()
}

/// Header and variable names: plain identifiers only.
pub fn valid_secret_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

enum Transport {
    Http { url: String, headers: Vec<(String, String)>, session: std::sync::Mutex<Option<String>>, client: reqwest::Client },
    Stdio { stdin: Mutex<ChildStdin>, pending: Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<Value>>>>, alive: Arc<AtomicBool>, _child: Child },
}

/// One live connection to a connector.
pub struct McpConn {
    t: Transport,
    next: AtomicU64,
    tools: Mutex<Option<Vec<Value>>>,
}

impl McpConn {
    /// Connect and run the MCP handshake. `secrets` are (name, value) pairs from the vault.
    pub async fn connect(c: &Connector, secrets: Vec<(String, String)>, cwd: &std::path::Path) -> anyhow::Result<Self> {
        let t = match c.kind.as_str() {
            "http" => {
                if !(c.url.starts_with("https://") || c.url.starts_with("http://")) { anyhow::bail!("the address must start with https:// or http://"); }
                Transport::Http { url: c.url.clone(), headers: secrets, session: Default::default(), client: reqwest::Client::new() }
            }
            "stdio" => {
                if c.command.trim().is_empty() { anyhow::bail!("no command set"); }
                let mut cmd = crate::acp::shell(&c.command);
                cmd.current_dir(cwd);
                for (k, v) in &secrets { cmd.env(k, v); }
                let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true)
                    .spawn().map_err(|e| anyhow::anyhow!("could not start `{}`: {e}", c.command))?;
                let stdin = child.stdin.take().unwrap();
                let stdout = child.stdout.take().unwrap();
                let pending: Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<Value>>>> = Default::default();
                let alive = Arc::new(AtomicBool::new(true));
                let (p2, a2) = (pending.clone(), alive.clone());
                tokio::spawn(async move {
                    let mut lines = BufReader::new(stdout).lines();
                    while let Ok(Some(l)) = lines.next_line().await {
                        let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
                        // A response to us has an id and no method. Server requests and notifications are ignored.
                        if v.get("method").is_none() {
                            if let Some(id) = v["id"].as_u64() { if let Some(tx) = p2.lock().unwrap().remove(&id) { let _ = tx.send(v); } }
                        }
                    }
                    a2.store(false, Ordering::SeqCst);
                    p2.lock().unwrap().clear(); // wakes every waiter with an error
                });
                Transport::Stdio { stdin: Mutex::new(stdin), pending, alive, _child: child }
            }
            k => anyhow::bail!("unknown connector kind `{k}`"),
        };
        let conn = McpConn { t, next: AtomicU64::new(1), tools: Mutex::new(None) };
        conn.request("initialize", json!({
            "protocolVersion": PROTOCOL, "capabilities": {},
            "clientInfo": {"name": "kochukunj", "version": env!("CARGO_PKG_VERSION")},
        }), START_TIMEOUT).await.map_err(|e| anyhow::anyhow!("{} did not start: {e}", c.name))?;
        conn.notify("notifications/initialized").await;
        Ok(conn)
    }

    pub fn alive(&self) -> bool {
        match &self.t { Transport::Stdio { alive, .. } => alive.load(Ordering::SeqCst), Transport::Http { .. } => true }
    }

    async fn notify(&self, method: &str) {
        let msg = json!({"jsonrpc": "2.0", "method": method});
        match &self.t {
            Transport::Stdio { stdin, .. } => { let _ = stdin.lock().await.write_all(format!("{msg}\n").as_bytes()).await; }
            Transport::Http { .. } => { let _ = self.http(msg, None).await; }
        }
    }

    async fn request(&self, method: &str, params: Value, timeout: Duration) -> anyhow::Result<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let v = match &self.t {
            Transport::Stdio { stdin, pending, alive, .. } => {
                if !alive.load(Ordering::SeqCst) { anyhow::bail!("the connector stopped"); }
                let (tx, rx) = oneshot::channel();
                pending.lock().unwrap().insert(id, tx);
                stdin.lock().await.write_all(format!("{msg}\n").as_bytes()).await?;
                match tokio::time::timeout(timeout, rx).await {
                    Ok(Ok(v)) => v,
                    Ok(Err(_)) => anyhow::bail!("the connector stopped"),
                    Err(_) => { pending.lock().unwrap().remove(&id); anyhow::bail!("no answer within {}s", timeout.as_secs()) }
                }
            }
            Transport::Http { .. } => tokio::time::timeout(timeout, self.http(msg, Some(id))).await
                .map_err(|_| anyhow::anyhow!("no answer within {}s", timeout.as_secs()))??,
        };
        if let Some(e) = v.get("error") { anyhow::bail!("{}", e["message"].as_str().unwrap_or("error")); }
        Ok(v["result"].clone())
    }

    /// Streamable HTTP: the answer comes back as JSON or as server-sent events.
    async fn http(&self, msg: Value, id: Option<u64>) -> anyhow::Result<Value> {
        let Transport::Http { url, headers, session, client } = &self.t else { unreachable!() };
        let mut rb = client.post(url).header("accept", "application/json, text/event-stream").header("mcp-protocol-version", PROTOCOL).json(&msg);
        for (k, v) in headers { rb = rb.header(k.as_str(), v.as_str()); }
        if let Some(s) = session.lock().unwrap().clone() { rb = rb.header("mcp-session-id", s); }
        let mut res = rb.send().await?;
        if let Some(s) = res.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) { *session.lock().unwrap() = Some(s.to_string()); }
        let status = res.status();
        if id.is_none() { return Ok(Value::Null); }
        if status == reqwest::StatusCode::UNAUTHORIZED { anyhow::bail!("not signed in (HTTP 401): sign in again, or check the key"); }
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            anyhow::bail!("HTTP {status}{}", if body.is_empty() { String::new() } else { format!(": {}", body.chars().take(300).collect::<String>()) });
        }
        let sse = res.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|t| t.starts_with("text/event-stream"));
        if !sse { return Ok(res.json().await?); }
        // Read events until the one that answers this request; the stream may stay open afterwards.
        let (mut buf, mut data) = (String::new(), String::new());
        while let Some(chunk) = res.chunk().await? {
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(i) = buf.find('\n') {
                let line = buf[..i].trim_end_matches('\r').to_string();
                buf.drain(..=i);
                if let Some(d) = line.strip_prefix("data:") { data.push_str(d.trim_start()); continue; }
                if line.is_empty() && !data.is_empty() {
                    if let Ok(v) = serde_json::from_str::<Value>(&data) { if v["id"].as_u64() == id && v.get("method").is_none() { return Ok(v); } }
                    data.clear();
                }
            }
        }
        anyhow::bail!("the server closed the stream without answering")
    }

    /// The connector's tools (MCP `tools/list`, every page), cached for the life of the connection.
    pub async fn tools(&self) -> anyhow::Result<Vec<Value>> {
        let mut cache = self.tools.lock().await;
        if let Some(t) = cache.as_ref() { return Ok(t.clone()); }
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..20 {
            let r = self.request("tools/list", cursor.as_ref().map(|c| json!({"cursor": c})).unwrap_or(json!({})), CALL_TIMEOUT).await?;
            all.extend(r["tools"].as_array().cloned().unwrap_or_default());
            cursor = r["nextCursor"].as_str().map(str::to_string);
            if cursor.is_none() { break; }
        }
        *cache = Some(all.clone());
        Ok(all)
    }

    /// Run a tool. Returns the MCP result (`content`, `isError`).
    pub async fn call(&self, tool: &str, args: &Value) -> anyhow::Result<Value> {
        self.request("tools/call", json!({"name": tool, "arguments": if args.is_null() { json!({}) } else { args.clone() }}), CALL_TIMEOUT).await
    }
}

/// How risky a tool call is, from the hints the server gives (servers can lie: the hints only lower
/// the bar for tools that say they only read, and anything that says it destroys asks every time).
pub fn risk(tool: &Value) -> kochukunj_policy::Risk {
    let a = &tool["annotations"];
    if a["destructiveHint"] == true { kochukunj_policy::Risk::High }
    else if a["readOnlyHint"] == true { kochukunj_policy::Risk::Low }
    else { kochukunj_policy::Risk::Medium }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_safe_for_model_apis() {
        assert_eq!(exposed("GitHub", "create_issue"), "github__create_issue");
        assert_eq!(exposed("My Notes!", "find.note"), "my_notes__find_note");
        assert_eq!(slug("***"), "mcp");
        let long = exposed(&"x".repeat(80), &"y".repeat(80));
        assert!(long.len() <= 64 && long.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'));
    }
    #[test]
    fn secret_names_are_identifiers() {
        assert!(valid_secret_name("Authorization") && valid_secret_name("GITHUB_TOKEN"));
        assert!(!valid_secret_name("a b") && !valid_secret_name("") && !valid_secret_name("x:y"));
    }
}
