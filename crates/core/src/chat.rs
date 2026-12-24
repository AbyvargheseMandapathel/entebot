//! Chat with an API provider: OpenAI-compatible endpoints and Anthropic's own Messages API, with a tool loop
//! (files in the agent's workspace, plus the browser when the agent may use it). Keys come from the settings table; the conversation lives in memory and is
//! rebuilt from the saved messages after a restart.
use crate::{driver::{Driver, TurnCtx, TurnEvent}, Message};
use serde_json::{json, Value};
use std::sync::{atomic::{AtomicBool, Ordering}, Mutex};

#[derive(Clone, Copy, PartialEq)]
pub enum Wire { OpenAi, Anthropic }

pub struct ApiProvider {
    pub id: &'static str,
    pub label: &'static str,
    pub base: &'static str,
    pub wire: Wire,
    pub needs_key: bool,
    pub default_model: &'static str,
}

const fn p(id: &'static str, label: &'static str, base: &'static str, wire: Wire, needs_key: bool, default_model: &'static str) -> ApiProvider {
    ApiProvider { id, label, base, wire, needs_key, default_model }
}

/// Every API provider. `custom` uses a base URL the user enters (any OpenAI-compatible server).
pub const PROVIDERS: &[ApiProvider] = &[
    p("anthropic", "Anthropic API", "https://api.anthropic.com", Wire::Anthropic, true, "claude-sonnet-5-5"),
    p("openai", "OpenAI", "https://api.openai.com/v1", Wire::OpenAi, true, "gpt-4o"),
    p("gemini", "Google Gemini", "https://generativelanguage.googleapis.com/v1beta/openai", Wire::OpenAi, true, "gemini-2.0-flash"),
    p("openrouter", "OpenRouter", "https://openrouter.ai/api/v1", Wire::OpenAi, true, "openrouter/auto"),
    p("groq", "Groq", "https://api.groq.com/openai/v1", Wire::OpenAi, true, "llama-3.3-70b-versatile"),
    p("mistral", "Mistral", "https://api.mistral.ai/v1", Wire::OpenAi, true, "mistral-large-latest"),
    p("deepseek", "DeepSeek", "https://api.deepseek.com/v1", Wire::OpenAi, true, "deepseek-chat"),
    p("xai", "xAI (Grok)", "https://api.x.ai/v1", Wire::OpenAi, true, "grok-3"),
    p("together", "Together AI", "https://api.together.xyz/v1", Wire::OpenAi, true, "meta-llama/Llama-3.3-70B-Instruct-Turbo"),
    p("ollama", "Ollama (local)", "http://127.0.0.1:11434/v1", Wire::OpenAi, false, ""),
    p("lmstudio", "LM Studio (local)", "http://127.0.0.1:1234/v1", Wire::OpenAi, false, ""),
    p("custom", "Custom (OpenAI-compatible)", "", Wire::OpenAi, false, ""),
];

/// The provider behind an agent's backend: Anthropic, or the OpenAI-compatible preset kept in the
/// agent's `command` field (default OpenAI).
pub fn resolve(backend: &str, preset: &str) -> Option<&'static ApiProvider> {
    match backend {
        "anthropic" => provider("anthropic"),
        "openai-compat" => provider(if preset.trim().is_empty() { "openai" } else { preset.trim() }).filter(|p| p.wire == Wire::OpenAi),
        _ => None,
    }
}

pub fn provider(id: &str) -> Option<&'static ApiProvider> { PROVIDERS.iter().find(|p| p.id == id) }

pub fn key_setting(id: &str) -> String { format!("key.{id}") }
pub fn url_setting(id: &str) -> String { format!("url.{id}") }

/// A provider with the key and base URL the user configured.
#[derive(Clone)]
pub struct Endpoint { pub def: &'static ApiProvider, pub key: String, pub base: String }

impl Endpoint {
    fn headers(&self, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.def.wire {
            Wire::Anthropic => rb.header("x-api-key", &self.key).header("anthropic-version", "2023-06-01"),
            Wire::OpenAi if !self.key.is_empty() => rb.bearer_auth(&self.key),
            Wire::OpenAi => rb,
        }
    }

    /// Live model list from the provider; empty on failure, so callers fall back to the default.
    pub async fn models(&self) -> anyhow::Result<Vec<crate::acp::ModelInfo>> {
        let url = match self.def.wire { Wire::Anthropic => format!("{}/v1/models?limit=100", self.base), Wire::OpenAi => format!("{}/models", self.base) };
        let res = self.headers(reqwest::Client::new().get(url)).timeout(std::time::Duration::from_secs(20)).send().await?;
        let ok = res.status().is_success();
        let body: Value = res.json().await?;
        if !ok { anyhow::bail!("{}", body["error"]["message"].as_str().unwrap_or("could not list models")); }
        let mut v: Vec<crate::acp::ModelInfo> = body["data"].as_array().into_iter().flatten().filter_map(|m| {
            let id = m["id"].as_str()?.trim_start_matches("models/").to_string();
            Some(crate::acp::ModelInfo { name: m["display_name"].as_str().unwrap_or(&id).to_string(), id })
        }).collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(v)
    }
}

/// What an API agent may touch: its own workspace folder, and the browser through KochuKunj's MCP endpoint.
#[derive(Clone)]
/// `mcp_url`: the agent's KochuKunj MCP endpoint. `browser`: offer the browser tools. `extra`: connector tools
/// (MCP tool definitions) that run through the same endpoint.
pub struct ChatTools { pub workspace: std::path::PathBuf, pub mcp_url: Option<String>, pub browser: bool, pub extra: Vec<Value> }

struct ToolDef { name: String, description: String, schema: Value }
struct ToolCall { id: String, name: String, args: String }

const MAX_TOOL_STEPS: usize = 15;
const MAX_TOOL_OUTPUT: usize = 20_000;

pub struct ChatDriver {
    ep: Endpoint,
    model: Mutex<String>,
    history: Mutex<Vec<(String, String)>>,
    system: String,
    cancel: tokio::sync::Notify,
    running: AtomicBool,
    tools: Option<ChatTools>,
    /// Set when the model refused a request that carried tools: later requests leave them out.
    no_tools: AtomicBool,
}

/// Call a tool on the agent's KochuKunj MCP endpoint and flatten the result to text.
async fn mcp_call(url: &str, name: &str, args: &Value) -> anyhow::Result<String> {
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}});
    let v: Value = reqwest::Client::new().post(url).json(&body).timeout(std::time::Duration::from_secs(300)).send().await?.json().await?;
    let parts = v["result"]["content"].as_array().cloned().unwrap_or_default();
    let text = parts.iter().map(|p| p["text"].as_str().unwrap_or("[image]")).collect::<Vec<_>>().join("\n");
    Ok(if v["result"]["isError"] == true { format!("Error: {text}") } else { text })
}

/// `[attachment: name](attachments/file)` markers the composer adds to a message.
pub fn attachments_in(text: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(i) = rest.find("[attachment: ") {
        let after = &rest[i + 13..];
        let Some(j) = after.find("](attachments/") else { break };
        let name = after[..j].to_string();
        let tail = &after[j + 2..];
        let Some(k) = tail.find(')') else { break };
        out.push((name, tail[..k].to_string()));
        rest = &tail[k..];
    }
    out
}

fn image_mime(path: &str) -> Option<&'static str> {
    match path.rsplit('.').next()?.to_lowercase().as_str() { "png" => Some("image/png"), "jpg" | "jpeg" => Some("image/jpeg"), "gif" => Some("image/gif"), "webp" => Some("image/webp"), _ => None }
}

/// A path inside the workspace: relative, no `..`, no drive or root.
fn inside(ws: &std::path::Path, rel: &str) -> anyhow::Result<std::path::PathBuf> {
    use std::path::Component;
    let p = std::path::Path::new(rel.trim());
    if p.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) { anyhow::bail!("`{rel}` is outside the workspace: use a path relative to it"); }
    Ok(ws.join(p))
}

fn clip(mut s: String) -> String {
    if s.len() > MAX_TOOL_OUTPUT { let mut n = MAX_TOOL_OUTPUT; while !s.is_char_boundary(n) { n -= 1; } s.truncate(n); s.push_str("\n…(cut)"); }
    s
}

impl ChatDriver {
    /// `seed` is the saved conversation up to the last answered turn.
    pub fn new(ep: Endpoint, system: String, model: String, seed: &[Message]) -> Self {
        let history = seed.iter().filter(|m| m.role == "user" || m.role == "assistant").map(|m| (m.role.clone(), m.text.clone())).collect();
        let model = if model.is_empty() { ep.def.default_model.to_string() } else { model };
        Self { ep, model: Mutex::new(model), history: Mutex::new(history), system, cancel: Default::default(), running: AtomicBool::new(false), tools: None, no_tools: AtomicBool::new(false) }
    }
    pub fn with_tools(mut self, t: ChatTools) -> Self { self.tools = Some(t); self }

    fn tool_defs(&self) -> Vec<ToolDef> {
        let Some(t) = &self.tools else { return vec![] };
        if self.no_tools.load(Ordering::SeqCst) { return vec![]; }
        let mut v = vec![
            ToolDef { name: "list_files".into(), description: "List the files and folders in a folder of your workspace (default: the workspace root).".into(),
                schema: json!({"type":"object","properties":{"path":{"type":"string","description":"Folder, relative to the workspace"}}}) },
            ToolDef { name: "read_file".into(), description: "Read a text file from your workspace.".into(),
                schema: json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}) },
            ToolDef { name: "write_file".into(), description: "Create or overwrite a text file in your workspace. The user may be asked to approve it.".into(),
                schema: json!({"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"]}) },
        ];
        for x in &t.extra {
            v.push(ToolDef { name: x["name"].as_str().unwrap_or("").into(), description: x["description"].as_str().unwrap_or("").into(), schema: x["inputSchema"].clone() });
        }
        if t.browser && t.mcp_url.is_some() {
            for b in crate::browser::tool_list().as_array().into_iter().flatten() {
                v.push(ToolDef { name: b["name"].as_str().unwrap_or("").into(), description: b["description"].as_str().unwrap_or("").into(), schema: b["inputSchema"].clone() });
            }
        }
        v
    }

    /// The user's message as the provider wants it: plain text, or text plus the images attached to it.
    fn user_content(&self, text: &str) -> Value {
        let imgs: Vec<(String, &'static str)> = match &self.tools {
            Some(t) => attachments_in(text).into_iter().filter_map(|(_, rel)| {
                let mime = image_mime(&rel)?;
                let bytes = std::fs::read(inside(&t.workspace, &rel).ok()?).ok()?;
                use base64::Engine as _;
                (bytes.len() <= 5 * 1024 * 1024).then(|| (base64::engine::general_purpose::STANDARD.encode(bytes), mime))
            }).collect(),
            None => vec![],
        };
        if imgs.is_empty() { return json!(text); }
        let mut parts: Vec<Value> = imgs.into_iter().map(|(data, mime)| match self.ep.def.wire {
            Wire::Anthropic => json!({"type":"image","source":{"type":"base64","media_type":mime,"data":data}}),
            Wire::OpenAi => json!({"type":"image_url","image_url":{"url":format!("data:{mime};base64,{data}")}}),
        }).collect();
        parts.push(json!({"type": "text", "text": text}));
        json!(parts)
    }

    /// One streamed request. Text goes to `on_event` as it arrives; tool calls are collected and returned.
    async fn stream_once(&self, model: &str, msgs: &[Value], tools: &[ToolDef], on_event: &mut (dyn FnMut(TurnEvent) + Send)) -> anyhow::Result<(String, Vec<ToolCall>)> {
        let c = reqwest::Client::new();
        let (url, body) = match self.ep.def.wire {
            Wire::Anthropic => {
                let mut b = json!({"model": model, "max_tokens": 8192, "system": self.system, "stream": true, "messages": msgs});
                if !tools.is_empty() { b["tools"] = json!(tools.iter().map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.schema})).collect::<Vec<_>>()); }
                (format!("{}/v1/messages", self.ep.base), b)
            }
            Wire::OpenAi => {
                let mut m = vec![];
                if !self.system.is_empty() { m.push(json!({"role": "system", "content": self.system})); }
                m.extend(msgs.iter().cloned());
                let mut b = json!({"model": model, "messages": m, "stream": true});
                // Ask for token counts in the last chunk (servers that do not know the option ignore it; Mistral and custom servers may not).
                if !matches!(self.ep.def.id, "mistral" | "custom") { b["stream_options"] = json!({"include_usage": true}); }
                if !tools.is_empty() { b["tools"] = json!(tools.iter().map(|t| json!({"type":"function","function":{"name": t.name, "description": t.description, "parameters": t.schema}})).collect::<Vec<_>>()); }
                (format!("{}/chat/completions", self.ep.base), b)
            }
        };
        let mut res = self.ep.headers(c.post(url).json(&body)).timeout(std::time::Duration::from_secs(300)).send().await?;
        let status = res.status();
        if !status.is_success() {
            let v: Value = res.json().await.unwrap_or(Value::Null);
            let msg = v["error"]["message"].as_str().or_else(|| v["error"].as_str()).or_else(|| v["message"].as_str()).unwrap_or("request failed");
            anyhow::bail!("{} error {status}: {msg}", self.ep.def.label);
        }
        let mut text = String::new();
        // Anthropic gives a request's input at its start and its output at the end: report both together.
        let mut started: Option<(u64, u64, u64)> = None;
        let mut calls: Vec<(usize, ToolCall)> = vec![];
        let mut buf: Vec<u8> = vec![];
        while let Some(chunk) = res.chunk().await.map_err(|e| anyhow::anyhow!("{} stream broke: {e}", self.ep.def.label))? {
            buf.extend_from_slice(&chunk);
            while let Some(nl) = buf.iter().position(|b| *b == b'\n') {
                let line = String::from_utf8_lossy(&buf[..nl]).trim().to_string();
                buf.drain(..=nl);
                let Some(data) = line.strip_prefix("data:") else { continue };
                let data = data.trim();
                if data.is_empty() || data == "[DONE]" { continue; }
                let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
                if let Some(e) = v["error"]["message"].as_str() { anyhow::bail!("{} error: {e}", self.ep.def.label); }
                let mut piece: Option<&str> = None;
                match self.ep.def.wire {
                    Wire::Anthropic => {
                        let idx = v["index"].as_u64().unwrap_or(0) as usize;
                        let u = if v["type"] == "message_start" { &v["message"]["usage"] } else { &v["usage"] };
                        if u.is_object() {
                            let n = |k: &str| u[k].as_u64().unwrap_or(0);
                            if v["type"] == "message_start" { started = Some((n("input_tokens"), n("cache_read_input_tokens"), n("cache_creation_input_tokens"))); }
                            else if v["type"] == "message_delta" {
                                let (input, cached, cache_write) = started.take().unwrap_or((n("input_tokens"), n("cache_read_input_tokens"), n("cache_creation_input_tokens")));
                                on_event(TurnEvent::Usage { input, cached, cache_write, output: n("output_tokens"), cost: None, model: None });
                            }
                        }
                        match v["type"].as_str() {
                            Some("content_block_start") if v["content_block"]["type"] == "tool_use" => calls.push((idx, ToolCall { id: v["content_block"]["id"].as_str().unwrap_or("").into(), name: v["content_block"]["name"].as_str().unwrap_or("").into(), args: String::new() })),
                            Some("content_block_delta") => match v["delta"]["type"].as_str() {
                                Some("text_delta") => piece = v["delta"]["text"].as_str(),
                                Some("input_json_delta") => if let Some(c) = calls.iter_mut().rev().find(|(i, _)| *i == idx) { c.1.args.push_str(v["delta"]["partial_json"].as_str().unwrap_or("")); },
                                _ => {}
                            },
                            _ => {}
                        }
                    }
                    Wire::OpenAi => {
                        // Count the final chunk's usage only: some servers repeat running totals on every chunk.
                        let last = v["choices"].as_array().is_none_or(|c| c.is_empty()) || !v["choices"][0]["finish_reason"].is_null();
                        if let (true, Some(i), Some(o)) = (last, v["usage"]["prompt_tokens"].as_u64(), v["usage"]["completion_tokens"].as_u64()) {
                            // prompt_tokens includes the cached part.
                            let cached = v["usage"]["prompt_tokens_details"]["cached_tokens"].as_u64().unwrap_or(0).min(i);
                            on_event(TurnEvent::Usage { input: i - cached, cached, cache_write: 0, output: o, cost: None, model: None });
                        }
                        piece = v["choices"][0]["delta"]["content"].as_str();
                        for tc in v["choices"][0]["delta"]["tool_calls"].as_array().into_iter().flatten() {
                            let idx = tc["index"].as_u64().unwrap_or(0) as usize;
                            if !calls.iter().any(|(i, _)| *i == idx) { calls.push((idx, ToolCall { id: String::new(), name: String::new(), args: String::new() })); }
                            let c = &mut calls.iter_mut().find(|(i, _)| *i == idx).unwrap().1;
                            if let Some(id) = tc["id"].as_str() { c.id = id.into(); }
                            if let Some(n) = tc["function"]["name"].as_str() { c.name.push_str(n); }
                            if let Some(a) = tc["function"]["arguments"].as_str() { c.args.push_str(a); }
                        }
                    }
                }
                if let Some(p) = piece.filter(|p| !p.is_empty()) {
                    text.push_str(p);
                    on_event(TurnEvent::Delta { text: p.to_string() });
                }
            }
        }
        if let Some((input, cached, cache_write)) = started { on_event(TurnEvent::Usage { input, cached, cache_write, output: 0, cost: None, model: None }); }
        calls.sort_by_key(|(i, _)| *i);
        let mut calls: Vec<ToolCall> = calls.into_iter().map(|(_, c)| c).filter(|c| !c.name.is_empty()).collect();
        for (n, c) in calls.iter_mut().enumerate() { if c.id.is_empty() { c.id = format!("call_{n}"); } }
        Ok((text, calls))
    }

    async fn run_tool(&self, name: &str, args: &Value, ctx: &TurnCtx) -> String {
        let Some(t) = &self.tools else { return "Error: no tools".into() };
        let ask = |title: String| async move {
            let opts = vec![
                crate::broker::PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
                crate::broker::PermissionOption { id: "reject".into(), name: "Reject".into(), kind: "reject_once".into() },
            ];
            ctx.broker.request(&ctx.agent_id, &ctx.access, &title, opts).await.as_deref() == Some("allow")
        };
        let path = args["path"].as_str().unwrap_or("");
        let r: anyhow::Result<String> = async {
            match name {
                "list_files" => {
                    let dir = inside(&t.workspace, if path.is_empty() { "." } else { path })?;
                    let mut names: Vec<String> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok()).map(|e| format!("{}{}", e.file_name().to_string_lossy(), if e.path().is_dir() { "/" } else { "" })).collect();
                    names.sort();
                    Ok(if names.is_empty() { "(empty)".into() } else { names.join("\n") })
                }
                "read_file" => {
                    let p = inside(&t.workspace, path)?;
                    let bytes = std::fs::read(&p)?;
                    Ok(String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("`{path}` is not a text file"))?)
                }
                "write_file" => {
                    let p = inside(&t.workspace, path)?;
                    let content = args["content"].as_str().unwrap_or("");
                    if !ask(format!("Write file: {path} ({} bytes)", content.len())).await { return Ok("The user declined this action.".into()); }
                    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
                    std::fs::write(&p, content)?;
                    Ok(format!("Wrote {} bytes to {path}", content.len()))
                }
                n if n.starts_with("browser_") => {
                    let (Some(url), true) = (&t.mcp_url, t.browser) else { anyhow::bail!("the browser is not enabled for this agent") };
                    let (risk, _, title) = crate::browser::classify(n, args);
                    if ctx.access == "ask" && !matches!(risk, kochukunj_policy::Risk::Low) && !ask(title).await { return Ok("The user declined this action.".into()); }
                    mcp_call(url, n, args).await
                }
                // Connector tools: KochuKunj's MCP endpoint asks the policy engine (and the user) before it runs them.
                n if t.extra.iter().any(|x| x["name"] == n) => {
                    let Some(url) = &t.mcp_url else { anyhow::bail!("connectors are not available") };
                    mcp_call(url, n, args).await
                }
                other => Ok(format!("Error: unknown tool `{other}`")),
            }
        }.await;
        clip(r.unwrap_or_else(|e| format!("Error: {e}")))
    }

    /// The whole turn: ask, run any tools the model calls, and ask again until it answers in text.
    async fn run(&self, model: &str, hist: &[(String, String)], text: &str, ctx: &TurnCtx, on_event: &mut (dyn FnMut(TurnEvent) + Send)) -> anyhow::Result<String> {
        let mut msgs: Vec<Value> = hist.iter().map(|(r, t)| json!({"role": r, "content": t})).collect();
        msgs.push(json!({"role": "user", "content": self.user_content(text)}));
        for _ in 0..MAX_TOOL_STEPS {
            let defs = self.tool_defs();
            let (reply, calls) = match self.stream_once(model, &msgs, &defs, on_event).await {
                Err(e) if !defs.is_empty() && e.to_string().to_lowercase().contains("tool") => {
                    // This model cannot call tools: carry on as plain chat.
                    self.no_tools.store(true, Ordering::SeqCst);
                    on_event(TurnEvent::Note { text: "This model does not support tools, so it will only chat.".into() });
                    self.stream_once(model, &msgs, &[], on_event).await?
                }
                r => r?,
            };
            if calls.is_empty() {
                if reply.is_empty() { anyhow::bail!("{} returned an empty reply", self.ep.def.label); }
                return Ok(reply);
            }
            let mut results = vec![];
            for c in &calls {
                let args: Value = if c.args.trim().is_empty() { json!({}) } else { serde_json::from_str(&c.args).unwrap_or_else(|_| json!({})) };
                let short = args.as_object().and_then(|o| o.values().find_map(|v| v.as_str())).unwrap_or("").chars().take(60).collect::<String>();
                on_event(TurnEvent::Tool { title: if short.is_empty() { c.name.clone() } else { format!("{} {short}", c.name) } });
                results.push(self.run_tool(&c.name, &args, ctx).await);
            }
            match self.ep.def.wire {
                Wire::OpenAi => {
                    msgs.push(json!({"role":"assistant","content": if reply.is_empty() { Value::Null } else { json!(reply) },
                        "tool_calls": calls.iter().map(|c| json!({"id": c.id, "type":"function","function":{"name": c.name, "arguments": if c.args.trim().is_empty() { "{}".to_string() } else { c.args.clone() }}})).collect::<Vec<_>>()}));
                    for (c, r) in calls.iter().zip(results) { msgs.push(json!({"role":"tool","tool_call_id": c.id, "content": r})); }
                }
                Wire::Anthropic => {
                    let mut blocks = vec![];
                    if !reply.is_empty() { blocks.push(json!({"type":"text","text":reply})); }
                    for c in &calls { blocks.push(json!({"type":"tool_use","id":c.id,"name":c.name,"input": serde_json::from_str::<Value>(&c.args).unwrap_or_else(|_| json!({}))})); }
                    msgs.push(json!({"role":"assistant","content":blocks}));
                    msgs.push(json!({"role":"user","content": calls.iter().zip(results).map(|(c, r)| json!({"type":"tool_result","tool_use_id":c.id,"content":r})).collect::<Vec<_>>()}));
                }
            }
        }
        anyhow::bail!("stopped after {MAX_TOOL_STEPS} tool steps without an answer")
    }
}

#[async_trait::async_trait]
impl Driver for ChatDriver {
    fn alive(&self) -> bool { true }
    fn session_id(&self) -> String { String::new() }
    async fn prompt(&self, text: &str, ctx: &TurnCtx, on_event: &mut (dyn FnMut(TurnEvent) + Send)) -> anyhow::Result<String> {
        let model = self.model.lock().unwrap().clone();
        if model.is_empty() { anyhow::bail!("Pick a model for this agent first (the provider has no default)."); }
        let hist = self.history.lock().unwrap().clone();
        self.running.store(true, Ordering::SeqCst);
        let r = tokio::select! {
            r = self.run(&model, &hist, text, ctx, on_event) => r,
            _ = self.cancel.notified() => Err(anyhow::anyhow!("cancelled")),
        };
        self.running.store(false, Ordering::SeqCst);
        let reply = r?;
        let mut h = self.history.lock().unwrap();
        h.push(("user".into(), text.into()));
        h.push(("assistant".into(), reply.clone()));
        Ok(reply)
    }
    fn cancel(&self) -> bool {
        if !self.running.load(Ordering::SeqCst) { return false; }
        self.cancel.notify_one();
        true
    }
    async fn set_model(&self, model: &str) -> anyhow::Result<()> { *self.model.lock().unwrap() = model.into(); Ok(()) }
}
