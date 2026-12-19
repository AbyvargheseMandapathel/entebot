//! Provider adapters turn (instructions + history) into a reply.
//! Add OpenAI-compatible, Ollama, or ACP-CLI adapters as new enum variants.
use crate::Message;
use serde_json::json;

/// Sensible fallback when a live list is unavailable.
pub fn builtin_models() -> Vec<crate::acp::ModelInfo> {
    ["claude-fable-5-2", "claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"]
        .iter().map(|m| crate::acp::ModelInfo { id: m.to_string(), name: m.to_string() }).collect()
}

pub enum Provider {
    Anthropic { key: String, model: String },
    /// Offline fallback so the app works with no API key.
    Echo,
}

impl Provider {
    pub fn from_env() -> Self {
        match std::env::var("ANTHROPIC_API_KEY") {
            Ok(key) if !key.is_empty() => Provider::Anthropic {
                key,
                model: std::env::var("MODEL").unwrap_or_else(|_| "claude-sonnet-5-5".into()),
            },
            _ => Provider::Echo,
        }
    }

    /// Live model list from the Anthropic API; the static list when there is no key.
    pub async fn list_models(&self) -> anyhow::Result<Vec<crate::acp::ModelInfo>> {
        let Provider::Anthropic { key, .. } = self else { return Ok(builtin_models()) };
        let res = reqwest::Client::new()
            .get("https://api.anthropic.com/v1/models?limit=100")
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .send().await?;
        let ok = res.status().is_success();
        let body: serde_json::Value = res.json().await?;
        if !ok { anyhow::bail!("model list failed: {body}"); }
        Ok(body["data"].as_array().into_iter().flatten().filter_map(|m| {
            let id = m["id"].as_str()?.to_string();
            Some(crate::acp::ModelInfo { name: m["display_name"].as_str().unwrap_or(&id).to_string(), id })
        }).collect())
    }

    pub async fn complete(&self, system: &str, history: &[Message], model_override: &str) -> anyhow::Result<String> {
        match self {
            Provider::Echo => {
                let last = history.iter().rev().find(|m| m.role == "user");
                Ok(format!("(no ANTHROPIC_API_KEY set) you said: {}", last.map(|m| m.text.as_str()).unwrap_or("")))
            }
            Provider::Anthropic { key, model } => {
                let messages: Vec<_> = history
                    .iter()
                    .filter(|m| m.role == "user" || m.role == "assistant")
                    .map(|m| json!({"role": m.role, "content": m.text}))
                    .collect();
                let res = reqwest::Client::new()
                    .post("https://api.anthropic.com/v1/messages")
                    .header("x-api-key", key)
                    .header("anthropic-version", "2023-06-01")
                    .json(&json!({"model": if model_override.is_empty() { model.as_str() } else { model_override }, "max_tokens": 2048, "system": system, "messages": messages}))
                    .send()
                    .await?;
                let status = res.status();
                let body: serde_json::Value = res.json().await?;
                if !status.is_success() {
                    anyhow::bail!("provider error {status}: {body}");
                }
                Ok(body["content"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(""))
                    .unwrap_or_default())
            }
        }
    }
}
