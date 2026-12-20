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
    browser: std::sync::RwLock<Option<Arc<dyn crate::browser::BrowserHost>>>,
    /// Base URL of this server (`http://127.0.0.1:port`), set once it is listening.
    mcp_base: std::sync::RwLock<Option<String>>,
    /// agent id -> secret path segment of its MCP endpoint, so one agent cannot use another's.
    mcp_tokens: std::sync::Mutex<HashMap<String, String>>,
    /// Messages waiting for their turn, per agent, oldest first. A turn answers the oldest one.
    inbox: std::sync::Mutex<HashMap<String, std::collections::VecDeque<String>>>,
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
            inbox: Default::default(),
        })
    }

    pub fn set_browser(&self, b: Arc<dyn crate::browser::BrowserHost>) { *self.browser.write().unwrap() = Some(b); }
    pub fn browser(&self) -> Option<Arc<dyn crate::browser::BrowserHost>> { self.browser.read().unwrap().clone() }
    /// This agent's own browser, when the app has a browser host.
    pub fn browser_for(&self, agent_id: &str, name: &str) -> Option<Arc<dyn crate::browser::Browser>> { self.browser().map(|h| h.for_agent(agent_id, name)) }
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
        self.broker.clear_untrusted(agent_id); // the user is steering again
        let m = self.store.add_message(agent_id, "user", text)?;
        self.inbox.lock().unwrap().entry(agent_id.to_string()).or_default().push_back(text.to_string());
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
        } else if matches!(backend, "anthropic" | "openai-compat") {
            let def = crate::chat::resolve(backend, command).ok_or_else(|| anyhow::anyhow!("unknown provider preset `{command}`"))?;
            let ep = self.endpoint(def)?;
            match ep.models().await {
                Ok(m) if !m.is_empty() => m,
                Ok(_) => vec![],
                Err(e) if def.default_model.is_empty() => return Err(e),
                Err(_) => vec![crate::acp::ModelInfo { id: def.default_model.into(), name: def.default_model.into() }],
            }
        } else {
            let cmd = backends::command_for(backend, command)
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

    /// A provider with the key and base URL saved in Settings.
    pub fn endpoint(&self, def: &'static crate::chat::ApiProvider) -> anyhow::Result<crate::chat::Endpoint> {
        let key = self.store.setting(&crate::chat::key_setting(def.id)).unwrap_or_default();
        if def.needs_key && key.is_empty() { anyhow::bail!("Add your {} API key in Settings (key icon in the sidebar) first.", def.label); }
        let base = if def.id == "custom" { self.store.setting(&crate::chat::url_setting("custom")).unwrap_or_default() } else { def.base.to_string() };
        if base.is_empty() { anyhow::bail!("Set the base URL for {} in Settings first.", def.label); }
        Ok(crate::chat::Endpoint { def, key, base: base.trim_end_matches('/').to_string() })
    }

    /// How the Claude SDK backend signs in: "apikey" (an Anthropic API key) or "account" (your own
    /// Claude login). With no explicit choice, a saved key wins.
    pub fn claude_auth(&self) -> String {
        match self.store.setting("claude.auth").as_deref() {
            Some(m @ ("apikey" | "account")) => m.to_string(),
            _ => if self.store.setting(&crate::chat::key_setting("anthropic")).is_some_and(|k| !k.is_empty()) { "apikey".into() } else { "account".into() },
        }
    }

    /// Drop every live driver (credentials changed), so the next turn picks up the new ones.
    pub async fn reset_all(&self) {
        let ids: Vec<String> = self.drivers.lock().await.keys().cloned().collect();
        for id in ids { self.reset(&id).await; }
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
        if !backends::BACKENDS.iter().any(|b| b.id == agent.backend) { anyhow::bail!("unknown backend `{}`", agent.backend); }
        // ACP requires an absolute cwd; older agents may have a relative path stored.
        let ws = std::path::absolute(&agent.workspace)?;
        let resume = Some(agent.session_id.as_str()).filter(|s| !s.is_empty());
        let backend = backends::BACKENDS.iter().find(|b| b.id == agent.backend).expect("checked above");
        if backend.protocol == "api" {
            let def = crate::chat::resolve(backend.id, &agent.command).ok_or_else(|| anyhow::anyhow!("unknown provider preset `{}`", agent.command))?;
            let ep = self.endpoint(def)?;
            // Seed with the saved conversation up to the last answered turn (the new message rides in `prompt`).
            let all = self.store.messages(&agent.id, 60)?;
            let upto = all.iter().rposition(|m| m.role == "assistant").map(|i| i + 1).unwrap_or(0);
            let system = if agent.instructions.is_empty() { String::new() } else { agent.instructions.clone() };
            let driver: Arc<dyn Driver> = Arc::new(crate::chat::ChatDriver::new(ep, system, agent.model.clone(), &all[..upto]));
            return self.finish_driver(agent, driver).await;
        }
        if backend.protocol == "sdk" {
            if !backends::catalog().iter().any(|b| b.backend.id == backend.id && b.installed) {
                anyhow::bail!("Claude (your account, SDK) is not installed. Open Settings and press Install (needs Node.js).");
            }
            let dir = backends::runtime_dir(backend.id).ok_or_else(|| anyhow::anyhow!("runtime folder is not configured"))?;
            let api_key = if self.claude_auth() == "apikey" {
                let k = self.store.setting(&crate::chat::key_setting("anthropic")).unwrap_or_default();
                if k.is_empty() { anyhow::bail!("Claude SDK is set to use an API key, but none is saved. Add your Anthropic API key in Settings."); }
                Some(k)
            } else { None };
            let driver: Arc<dyn Driver> = Arc::new(crate::sdk::SdkClient::start(&dir, &ws, resume, self.mcp_url_for(agent), api_key).await?);
            return self.finish_driver(agent, driver).await;
        }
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
        let driver: Arc<dyn Driver> = Arc::new(AcpClient::start_with(&cmd, &ws, resume, mcp).await?);
        self.finish_driver(agent, driver).await
    }

    async fn finish_driver(&self, agent: &crate::Agent, driver: Arc<dyn Driver>) -> anyhow::Result<Arc<dyn Driver>> {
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
            let queued = self.inbox.lock().unwrap().get_mut(agent_id).and_then(|q| q.pop_front());
            self.driver_turn(&agent, queued).await?
        };
        let m = self.store.add_message(agent_id, "assistant", &reply)?;
        let _ = self.events.send(Event::Message(m));
        Ok(())
    }

    async fn driver_turn(&self, agent: &crate::Agent, queued: Option<String>) -> anyhow::Result<String> {
        let driver = self.driver_for(agent).await?;
        // The provider session holds the conversation, so send only this turn's message: the oldest
        // queued one (first in, first out). After a restart the queue is empty: use the last user message.
        let text = match queued {
            Some(t) => t,
            None => self.store.messages(&agent.id, 20)?.into_iter().rev().find(|m| m.role == "user").map(|m| m.text).unwrap_or_default(),
        };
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
