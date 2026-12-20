//! Plain chat with an API provider (no tools): OpenAI-compatible endpoints and Anthropic's own
//! Messages API. Keys come from the settings table; the conversation lives in memory and is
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

pub struct ChatDriver {
    ep: Endpoint,
    model: Mutex<String>,
    history: Mutex<Vec<(String, String)>>,
    system: String,
    cancel: tokio::sync::Notify,
    running: AtomicBool,
}

impl ChatDriver {
    /// `seed` is the saved conversation up to the last answered turn.
    pub fn new(ep: Endpoint, system: String, model: String, seed: &[Message]) -> Self {
        let history = seed.iter().filter(|m| m.role == "user" || m.role == "assistant").map(|m| (m.role.clone(), m.text.clone())).collect();
        let model = if model.is_empty() { ep.def.default_model.to_string() } else { model };
        Self { ep, model: Mutex::new(model), history: Mutex::new(history), system, cancel: Default::default(), running: AtomicBool::new(false) }
    }

    /// One streamed completion: each piece of text goes to `on_event` as it arrives, the full reply is returned.
    async fn call(&self, model: &str, msgs: &[(String, String)], on_event: &mut (dyn FnMut(TurnEvent) + Send)) -> anyhow::Result<String> {
        let c = reqwest::Client::new();
        let (url, body) = match self.ep.def.wire {
            Wire::Anthropic => (format!("{}/v1/messages", self.ep.base), json!({
                "model": model, "max_tokens": 4096, "system": self.system, "stream": true,
                "messages": msgs.iter().map(|(r, t)| json!({"role": r, "content": t})).collect::<Vec<_>>()})),
            Wire::OpenAi => {
                let mut m = vec![];
                if !self.system.is_empty() { m.push(json!({"role": "system", "content": self.system})); }
                m.extend(msgs.iter().map(|(r, t)| json!({"role": r, "content": t})));
                (format!("{}/chat/completions", self.ep.base), json!({"model": model, "messages": m, "stream": true}))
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
                let piece = match self.ep.def.wire {
                    Wire::Anthropic => v["delta"]["text"].as_str(),
                    Wire::OpenAi => v["choices"][0]["delta"]["content"].as_str(),
                };
                if let Some(p) = piece.filter(|p| !p.is_empty()) {
                    text.push_str(p);
                    on_event(TurnEvent::Delta { text: p.to_string() });
                }
            }
        }
        if text.is_empty() { anyhow::bail!("{} returned an empty reply", self.ep.def.label); }
        Ok(text)
    }
}

#[async_trait::async_trait]
impl Driver for ChatDriver {
    fn alive(&self) -> bool { true }
    fn session_id(&self) -> String { String::new() }
    async fn prompt(&self, text: &str, _ctx: &TurnCtx, on_event: &mut (dyn FnMut(TurnEvent) + Send)) -> anyhow::Result<String> {
        let model = self.model.lock().unwrap().clone();
        if model.is_empty() { anyhow::bail!("Pick a model for this agent first (the provider has no default)."); }
        let mut msgs = self.history.lock().unwrap().clone();
        msgs.push(("user".into(), text.into()));
        self.running.store(true, Ordering::SeqCst);
        let r = tokio::select! {
            r = self.call(&model, &msgs, on_event) => r,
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
