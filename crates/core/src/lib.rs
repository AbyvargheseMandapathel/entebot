//! kochukunj-core: agent runtime. Storage, provider adapters, per-agent FIFO queues, events.
pub mod acp;
pub mod backends;
pub mod browser;
pub mod broker;
pub mod budget;
pub mod chat;
pub mod driver;
pub mod app_tools;
pub mod manage;
pub mod memory;
pub mod pages;
pub mod pricing;
pub mod takeover;
pub mod teams;
pub mod tool;
pub mod usage;
pub mod handoff;
pub mod mcp;
pub mod mcp_oauth;
pub mod provider;
pub mod schedule;
pub mod skills;
pub mod sdk;
pub mod runtime;
pub mod store;
pub mod tasks;
pub mod update;

use serde::{Deserialize, Serialize};

/// One model to try when the agent's own backend fails: the next link in its priority chain.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Fallback {
    pub backend: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub model: String,
}
pub const MAX_FALLBACKS: usize = 15;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub instructions: String,
    /// "default" (built-in provider) or an id from `backends::BACKENDS`.
    pub backend: String,
    /// Optional command override for the backend (any ACP-speaking program).
    pub command: String,
    /// JSON `{shape,color,expression,person?}` for the agent's mascot. Empty: the UI derives one from the name.
    pub avatar: String,
    /// "full" (permission requests are answered automatically) or "ask" (the user decides).
    pub access: String,
    /// Optional model override. Built-in: Anthropic model id. ACP: sent as `session/set_model`.
    pub model: String,
    /// The agent's own working folder.
    pub workspace: String,
    /// Whether the agent may use KochuKunj's built-in browser (opt-in per agent).
    pub browser: bool,
    /// ACP session id, kept so the agent resumes its context after a restart.
    pub session_id: String,
    /// Up to 15 fallback models, tried in order when the primary fails.
    #[serde(default)]
    pub fallbacks: Vec<Fallback>,
    /// Ask the user before switching to each backup model.
    #[serde(default)]
    pub fallback_ask: bool,
    /// Ids of the connectors (MCP servers) this agent may use.
    #[serde(default)]
    pub connectors: Vec<String>,
    /// Slugs of the skills switched on for this agent.
    #[serde(default)]
    pub skills: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub agent_id: String,
    /// "user" | "assistant" | "system"
    pub role: String,
    pub text: String,
    pub ts: i64,
    /// In a group chat: the agent that wrote an assistant message (empty elsewhere).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
}

/// Events pushed to every connected client (UI, mobile, MCP...).
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Message(Message),
    Thinking { agent_id: String, on: bool },
    Turn { agent_id: String, event: driver::TurnEvent },
    Permission(broker::PendingPermission),
    PermissionResolved { agent_id: String, request_id: String },
    Error { agent_id: String, error: String },
    /// The agent started using the browser: clients should show the browser panel.
    Browser { agent_id: String, name: String, open: bool },
}

/// One row of the per-agent event log.
#[derive(Clone, Debug, Serialize)]
pub struct StoredEvent {
    pub id: i64,
    pub agent_id: String,
    pub ts: i64,
    pub kind: String,
    pub data: serde_json::Value,
}
