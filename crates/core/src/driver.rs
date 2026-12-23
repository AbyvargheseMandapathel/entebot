//! The driver contract. A driver turns one backend's native protocol (ACP over a long-lived
//! process, `claude -p` per turn, ...) into the same few operations, so the runtime never
//! branches on the backend. Add a backend by implementing `Driver`.
use crate::broker::Broker;
use serde::Serialize;
use std::sync::Arc;

/// What a driver reports while a turn runs. These are persisted to the event log and sent to
/// every client; the reply text itself is returned from `prompt`.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TurnEvent {
    /// The agent started using a tool.
    Tool { title: String },
    /// A notice that is not an error (for example, a model switch that was refused).
    Note { text: String },
    /// A piece of the reply as it is written. Sent to clients live, never saved: the final message is.
    Delta { text: String },
    /// Tokens one model request used: `input` is the uncached input; cache reads and writes are apart.
    /// `cost` when the backend states it, `model` when it names the model it ran. Counted into usage, not shown.
    Usage { input: u64, cached: u64, cache_write: u64, output: u64, cost: Option<f64>, model: Option<String> },
}

/// Per-turn context handed to a driver: who is asking, and how to answer permission requests.
#[derive(Clone)]
pub struct TurnCtx {
    pub agent_id: String,
    /// "full" answers permission requests itself; "ask" waits for the user.
    pub access: String,
    pub broker: Arc<Broker>,
}

impl TurnCtx {
    /// Full-access context on a private in-memory store. For tests and probes.
    pub fn auto() -> Self {
        let (events, _) = tokio::sync::broadcast::channel(64);
        let store = Arc::new(crate::store::Store::open(":memory:").expect("in-memory store"));
        Self { agent_id: "probe".into(), access: "full".into(), broker: Broker::new(events, store) }
    }
}

#[async_trait::async_trait]
pub trait Driver: Send + Sync {
    /// False once the backend process is gone; the runtime then starts a new driver.
    fn alive(&self) -> bool;
    /// The provider-side session id to store, so the agent resumes after a restart. May be empty.
    fn session_id(&self) -> String;
    /// Run one user turn and return the reply text.
    async fn prompt(&self, text: &str, ctx: &TurnCtx, on_event: &mut (dyn FnMut(TurnEvent) + Send)) -> anyhow::Result<String>;
    /// Stop the running turn. False when nothing is running.
    fn cancel(&self) -> bool;
    /// Best-effort model switch.
    async fn set_model(&self, model: &str) -> anyhow::Result<()>;
}
