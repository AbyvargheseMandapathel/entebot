//! Runtime: one FIFO queue + worker task per agent, events broadcast to all clients.
use crate::{acp::AcpClient, backends, broker::Broker, driver::{Driver, TurnCtx, TurnEvent}, provider::Provider, store::Store, Event};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::{broadcast, mpsc, Mutex};

pub struct Runtime {
    pub store: Arc<Store>,
    provider: Arc<Provider>,
    pub events: broadcast::Sender<Event>,
    queues: Mutex<HashMap<String, mpsc::UnboundedSender<()>>>,
    /// One live driver per agent, whatever its backend.
    drivers: Mutex<HashMap<String, Arc<dyn Driver>>>,
    /// Answers (or parks) every permission request a driver raises.
    pub broker: Arc<Broker>,
    model_cache: Mutex<HashMap<String, Vec<crate::acp::ModelInfo>>>,
    /// Parent folder for agent workspaces created without an explicit path.
    pub workspaces: std::path::PathBuf,
    /// The desktop app's browser window, when there is one.
    browser: std::sync::RwLock<Option<Arc<dyn crate::browser::Browser>>>,
    /// Base URL of this server (`http://127.0.0.1:port`), set once it is listening.
    mcp_base: std::sync::RwLock<Option<String>>,
    /// agent id -> secret path segment of its MCP endpoint, so one agent cannot use another's.
    mcp_tokens: std::sync::Mutex<HashMap<String, String>>,
}

impl Runtime {
    pub fn new(store: Store, provider: Provider, workspaces: std::path::PathBuf) -> Arc<Self> {
        let (events, _) = broadcast::channel(256);
        backends::set_runtime_root(workspaces.parent().map(|p| p.join("runtimes")).unwrap_or_else(|| "runtimes".into()));
        let store = Arc::new(store);
        Arc::new(Self {
            broker: Broker::new(events.clone(), store.clone()),
            store,
            provider: Arc::new(provider),
            events,
            queues: Mutex::new(HashMap::new()),
            drivers: Mutex::new(HashMap::new()),
            model_cache: Mutex::new(HashMap::new()),
            workspaces,
            browser: Default::default(),
            mcp_base: Default::default(),
            mcp_tokens: Default::default(),
        })
    }

    pub fn set_browser(&self, b: Arc<dyn crate::browser::Browser>) { *self.browser.write().unwrap() = Some(b); }
    pub fn browser(&self) -> Option<Arc<dyn crate::browser::Browser>> { self.browser.read().unwrap().clone() }
    pub fn set_mcp_base(&self, url: String) { *self.mcp_base.write().unwrap() = Some(url); }

    /// The agent that owns an MCP endpoint token.
    pub fn agent_for_token(&self, token: &str) -> Option<String> {
        self.mcp_tokens.lock().unwrap().iter().find(|(_, t)| t.as_str() == token).map(|(a, _)| a.clone())
    }

    /// MCP endpoint URL for an agent that may use the browser (None: not allowed or not available).
    pub fn mcp_url_for(&self, agent: &crate::Agent) -> Option<String> {
        if !agent.browser || self.browser().is_none() { return None; }
        let base = self.mcp_base.read().unwrap().clone()?;
        let mut t = self.mcp_tokens.lock().unwrap();
        let token = t.entry(agent.id.clone()).or_insert_with(|| uuid::Uuid::new_v4().simple().to_string());
        Some(format!("{base}/mcp/{token}"))
    }

    /// Persist the user message, then wake the agent's worker. Messages are
    /// saved before processing, so a crash never loses a queued request.
    pub async fn send(self: &Arc<Self>, agent_id: &str, text: &str) -> anyhow::Result<()> {
        let m = self.store.add_message(agent_id, "user", text)?;
        let _ = self.events.send(Event::Message(m));
        let mut qs = self.queues.lock().await;
        let tx = qs.entry(agent_id.to_string()).or_insert_with(|| self.spawn_worker(agent_id.to_string()));
        let _ = tx.send(());
        Ok(())
    }

    fn spawn_worker(self: &Arc<Self>, agent_id: String) -> mpsc::UnboundedSender<()> {
        let (tx, mut rx) = mpsc::unbounded_channel::<()>();
        let rt = self.clone();
        tokio::spawn(async move {
            // One wake-up per queued user message, handled strictly in order.
            while rx.recv().await.is_some() {
                let _ = rt.events.send(Event::Thinking { agent_id: agent_id.clone(), on: true });
                if let Err(e) = rt.turn(&agent_id).await {
                    // Persist the failure so it survives a reload, then tell live clients.
                    let msg = e.to_string();
                    if let Ok(m) = rt.store.add_message(&agent_id, "system", &format!("Error: {msg}")) {
                        let _ = rt.events.send(Event::Message(m));
                    }
                    let _ = rt.events.send(Event::Error { agent_id: agent_id.clone(), error: msg });
                }
                let _ = rt.events.send(Event::Thinking { agent_id: agent_id.clone(), on: false });
            }
        });
        tx
    }

    /// Agents created before workspaces existed have an empty folder: give them one.
    fn ensure_workspace(&self, a: &mut crate::Agent) -> anyhow::Result<()> {
        if a.workspace.trim().is_empty() {
            let dir = std::path::absolute(self.workspaces.join(&a.id))?;
            std::fs::create_dir_all(&dir)?;
            a.workspace = dir.to_string_lossy().to_string();
            self.store.update_agent(a)?;
        }
        Ok(())
    }

    /// Models a backend offers, read from the backend itself and cached.
    pub async fn models(&self, backend: &str, command: &str, refresh: bool) -> anyhow::Result<Vec<crate::acp::ModelInfo>> {
        let key = format!("{backend}|{command}");
        if !refresh {
            if let Some(m) = self.model_cache.lock().await.get(&key) { return Ok(m.clone()); }
        }
        let list = if backend == "default" {
            self.provider.list_models().await?
        } else {
            // `claude -p` has no model listing; the Claude Code adapter names the same models.
            let probe_id = if backend == "claude-cli" { "claude-code" } else { backend };
            let cmd = if backend == "claude-cli" { backends::command_for(probe_id, "") } else { backends::command_for(probe_id, command) }
                .ok_or_else(|| anyhow::anyhow!("unknown backend `{backend}`"))?;
            if let Some(prog) = cmd.split_whitespace().next().filter(|p| !p.contains(['/', '\\'])) {
                if !backends::on_path(prog) { anyhow::bail!("`{prog}` is not installed or not on PATH"); }
            }
            let dir = std::path::absolute(self.workspaces.join(".probe"))?;
            let client = tokio::time::timeout(std::time::Duration::from_secs(120), AcpClient::start(&cmd, &dir, None))
                .await.map_err(|_| anyhow::anyhow!("timed out reading the model list"))??;
            client.models.clone()
        };
        if !list.is_empty() { self.model_cache.lock().await.insert(key, list.clone()); }
        Ok(list)
    }

    /// Install a backend's CLI (managed folder) and forget cached model lists.
    pub async fn install_backend(&self, id: &str) -> anyhow::Result<String> {
        let log = backends::install(id).await?;
        self.model_cache.lock().await.clear();
        Ok(log)
    }

    /// Drop an agent's live driver (its settings changed). Dropping kills an ACP process.
    pub async fn reset(&self, agent_id: &str) {
        self.broker.cancel_agent(agent_id);
        self.drivers.lock().await.remove(agent_id);
    }

    /// Stop an agent's running turn and anything it waits on. False when nothing is running.
    pub async fn cancel(&self, agent_id: &str) -> bool {
        self.broker.cancel_agent(agent_id);
        match self.drivers.lock().await.get(agent_id) {
            Some(d) if d.alive() => d.cancel(),
            _ => false,
        }
    }

    /// The agent's driver: reuse the live one, or start the right kind for its backend.
    /// The registry lock is not held while a backend starts (npx can take minutes).
    async fn driver_for(&self, agent: &crate::Agent) -> anyhow::Result<Arc<dyn Driver>> {
        if let Some(d) = self.drivers.lock().await.get(&agent.id).filter(|d| d.alive()) {
            return Ok(d.clone());
        }
        let backend = backends::BACKENDS.iter().find(|b| b.id == agent.backend)
            .ok_or_else(|| anyhow::anyhow!("unknown backend `{}`", agent.backend))?;
        // ACP requires an absolute cwd; older agents may have a relative path stored.
        let ws = std::path::absolute(&agent.workspace)?;
        let resume = Some(agent.session_id.as_str()).filter(|s| !s.is_empty());
        let driver: Arc<dyn Driver> = if backend.protocol == "claude-cli" {
            let program = crate::cli::resolve_program(&agent.command).ok_or_else(|| {
                anyhow::anyhow!("`claude` was not found on PATH or in the VS Code Claude Code extension. Open Settings and press Install, or set a custom command for this agent.")
            })?;
            let mut d = crate::cli::CliDriver::new(program, ws, agent.model.clone(), agent.session_id.clone());
            if let Some(url) = self.mcp_url_for(agent) {
                // `claude` reads MCP servers from a file; it holds the endpoint secret, so keep it in our data folder.
                let dir = self.workspaces.parent().map(|p| p.join("mcp")).unwrap_or_else(|| "mcp".into());
                std::fs::create_dir_all(&dir)?;
                let f = std::path::absolute(dir.join(format!("{}.json", agent.id)))?;
                std::fs::write(&f, serde_json::json!({"mcpServers": {"ente-browser": {"type": "http", "url": url}}}).to_string())?;
                d = d.with_mcp_config(f);
            }
            Arc::new(d)
        } else {
            let cmd = backends::command_for(&agent.backend, &agent.command)
                .ok_or_else(|| anyhow::anyhow!("unknown backend `{}`", agent.backend))?;
            if let Some(prog) = cmd.split_whitespace().next().filter(|p| !p.contains(['/', '\\'])) {
                if !backends::on_path(prog) {
                    anyhow::bail!("`{prog}` is not installed. Open Settings and press Install next to the backend (or set a custom command for this agent), then try again.");
                }
            }
            let mcp: Vec<serde_json::Value> = self.mcp_url_for(agent).into_iter()
                .map(|url| serde_json::json!({"type": "http", "name": "ente-browser", "url": url, "headers": []}))
                .collect();
            Arc::new(AcpClient::start_with(&cmd, &ws, resume, mcp).await?)
        };
        if !agent.model.is_empty() {
            if let Err(e) = driver.set_model(&agent.model).await {
                self.emit_turn_event(&agent.id, TurnEvent::Note { text: format!("could not set model `{}`: {e}", agent.model) });
            }
        }
        self.drivers.lock().await.insert(agent.id.clone(), driver.clone());
        Ok(driver)
    }

    /// Log a turn event and tell every client.
    fn emit_turn_event(&self, agent_id: &str, event: TurnEvent) {
        if let Ok(data) = serde_json::to_value(&event) {
            let _ = self.store.log_event(agent_id, "turn", &data);
        }
        let _ = self.events.send(Event::Turn { agent_id: agent_id.to_string(), event });
    }

    async fn turn(&self, agent_id: &str) -> anyhow::Result<()> {
        let mut agent = self.store.agent(agent_id)?.ok_or_else(|| anyhow::anyhow!("agent not found"))?;
        self.ensure_workspace(&mut agent)?;
        let reply = if agent.backend == "default" {
            let history = self.store.messages(agent_id, 40)?;
            let system = format!("You are {}. {}", agent.name, agent.instructions);
            self.provider.complete(&system, &history, &agent.model).await?
        } else {
            self.driver_turn(&agent).await?
        };
        let m = self.store.add_message(agent_id, "assistant", &reply)?;
        let _ = self.events.send(Event::Message(m));
        Ok(())
    }

    async fn driver_turn(&self, agent: &crate::Agent) -> anyhow::Result<String> {
        let driver = self.driver_for(agent).await?;
        // The provider session holds the conversation, so send only the newest user message.
        let last = self.store.messages(&agent.id, 1)?;
        let text = last.last().map(|m| m.text.clone()).unwrap_or_default();
        // The agent's instructions ride along on the first turn of a fresh session.
        let text = if agent.session_id.is_empty() && !agent.instructions.is_empty() {
            format!("{}\n\n{}", agent.instructions, text)
        } else { text };
        let ctx = TurnCtx { agent_id: agent.id.clone(), access: agent.access.clone(), broker: self.broker.clone() };
        let id = agent.id.clone();
        let res = driver.prompt(&text, &ctx, &mut |e| self.emit_turn_event(&id, e)).await;
        if !driver.alive() {
            self.drivers.lock().await.remove(&agent.id);
        }
        let reply = res?;
        let sid = driver.session_id();
        if !sid.is_empty() && sid != agent.session_id {
            self.store.set_session_id(&agent.id, &sid)?;
        }
        Ok(reply)
    }
}
