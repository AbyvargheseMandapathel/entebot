//! Runtime: one FIFO queue + worker task per agent, events broadcast to all clients.
use crate::{acp::AcpClient, backends, broker::Broker, driver::{Driver, TurnCtx, TurnEvent}, provider::Provider, store::Store, Event};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::{broadcast, mpsc, Mutex};

/// Per agent, the group chat it is answering for; per group, how many members are working and how many
/// handoffs happened since the user's last message there.
#[derive(Default)]
pub(crate) struct TeamState { serving: HashMap<String, String>, busy: HashMap<String, usize>, pub(crate) rounds: HashMap<String, usize> }


/// What every agent is told about drawing in its replies (the web app renders these fences).
const RICH_REPLIES: &str = "Your replies are shown as Markdown. When numbers are easier to read as a chart, add a fenced block with the language `chart` holding JSON: {\"type\":\"bar\"|\"line\"|\"area\"|\"pie\"|\"donut\",\"title\":\"…\",\"unit\":\"%\",\"stacked\":false,\"labels\":[\"Jan\",\"Feb\"],\"series\":[{\"name\":\"Sales\",\"data\":[12,19]}]}. Use real data only, one value scale per chart, at most 8 series. For a flowchart, sequence diagram, timeline or other diagram, use a fenced `mermaid` block. Keep the table or numbers in the text too when they matter.\n\nWhen the user asks you to change your model, name, skills, connectors or browser (\"switch to Opus\"), use get_my_settings and update_my_settings instead of telling them where the setting is.\n\nFor a dashboard, report or document the user will come back to or share, make a page with save_page (Markdown with chart and mermaid blocks, or a whole HTML page) and link it in your reply as [Title](/pages/<id>). Update the same page (same id) when the data changes.";

/// A task one agent handed to another: the answer goes back to `from`.
#[derive(Clone, Debug)]
pub struct Handoff { pub from: String, /// Every agent upstream, `from` included.
    pub chain: Vec<String>,
    /// Started by the user's @mention: the answer is shown in the chat without waking `from` for a turn.
    pub quiet: bool,
    /// Part of a group chat: the answer is also posted in that group's thread.
    pub team: Option<String> }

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
    /// Per agent, aligned with `inbox`: Some when the message is a task another agent handed over.
    marks: std::sync::Mutex<HashMap<String, std::collections::VecDeque<Option<Handoff>>>>,
    /// Beside each queued message: the scheduled-task run it belongs to, if any (for run history).
    run_tags: std::sync::Mutex<HashMap<String, std::collections::VecDeque<Option<String>>>>,
    /// (agent, day start) pairs where the user chose to keep going past a budget that asks.
    budget_ok: std::sync::Mutex<std::collections::HashSet<(String, i64)>>,
    /// The handoff chain an agent is serving right now (empty for the user's own messages).
    serving: std::sync::Mutex<HashMap<String, Vec<String>>>,
    /// Agents whose next turn runs without a provider session (after an edit): it gets the conversation as context.
    rehydrate: std::sync::Mutex<std::collections::HashSet<String>>,
    /// Agents with a turn in progress.
    busy: std::sync::Mutex<std::collections::HashSet<String>>,
    /// The group chat each agent is answering for right now, and how many of each group's members are working.
    /// Group-chat bookkeeping (see `TeamState`).
    pub(crate) teams: std::sync::Mutex<TeamState>,
    /// Browser take-over state, per agent.
    pub(crate) browser_ctl: std::sync::Mutex<crate::takeover::BrowserCtl>,
    /// Woken on every take-over change, so waiting agents do not poll.
    pub(crate) browser_changed: tokio::sync::Notify,
    /// Handoffs inside each group since the user's last message there (a cap stops agents passing work around forever).
    /// Agents that changed their own settings during a turn: when it ends, Some(true) also starts a new session.
    after_turn: std::sync::Mutex<HashMap<String, bool>>,
    /// What the model call running for each agent has used so far.
    usage_acc: std::sync::Mutex<HashMap<String, crate::usage::UsageAcc>>,
    /// Live connections to connectors (MCP servers), by connector id. Shared by every agent that uses one.
    mcp_conns: Mutex<HashMap<String, Arc<crate::mcp::McpConn>>>,
    /// Browser sign-ins in progress, by OAuth `state`.
    oauth_pending: std::sync::Mutex<HashMap<String, crate::mcp_oauth::Pending>>,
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
            marks: Default::default(),
            run_tags: Default::default(),
            budget_ok: Default::default(),
            serving: Default::default(),
            rehydrate: Default::default(),
            busy: Default::default(),
            teams: Default::default(),
            browser_ctl: Default::default(),
            browser_changed: tokio::sync::Notify::new(),
            after_turn: Default::default(),
            usage_acc: Default::default(),
            mcp_conns: Default::default(),
            oauth_pending: Default::default(),
        })
    }

    pub fn set_browser(&self, b: Arc<dyn crate::browser::BrowserHost>) { *self.browser.write().unwrap() = Some(b); }
    pub fn browser(&self) -> Option<Arc<dyn crate::browser::BrowserHost>> { self.browser.read().unwrap().clone() }
    /// This agent's own browser, when the app has a browser host.
    pub fn browser_for(&self, agent_id: &str, name: &str) -> Option<Arc<dyn crate::browser::Browser>> { self.browser().map(|h| h.for_agent(agent_id, name)) }
    pub fn set_mcp_base(&self, url: String) { *self.mcp_base.write().unwrap() = Some(url); }

    /// The agent may use the browser and this app has one.
    pub fn browser_on(&self, agent: &crate::Agent) -> bool { agent.browser && self.browser().is_some() }

    // ---- instructions and skills ----

    /// Instructions every agent follows, before its own.
    pub fn global_instructions(&self) -> String { self.store.setting("instructions.global").unwrap_or_default() }
    pub fn skills_dir(&self) -> std::path::PathBuf { crate::skills::library(&self.workspaces) }

    /// Global instructions, the agent's own, what it is told about its skills, then how replies can show charts.
    pub fn instructions_for(&self, agent: &crate::Agent) -> String { self.instructions_parts(agent, true) }
    fn instructions_without_memory(&self, agent: &crate::Agent) -> String { self.instructions_parts(agent, false) }
    fn instructions_parts(&self, agent: &crate::Agent, memory: bool) -> String {
        let mem = if memory { crate::memory::prompt_block(&self.store, &agent.id) } else { String::new() };
        [self.global_instructions(), agent.instructions.clone(), mem, crate::skills::prompt_block(&self.skills_dir(), &agent.skills), RICH_REPLIES.to_string()]
            .into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n")
    }

    /// Copy the agent's skills into its workspace (and take away the ones switched off).
    fn sync_skills(&self, agent: &crate::Agent) {
        if let Err(e) = crate::skills::sync(&self.skills_dir(), std::path::Path::new(&agent.workspace), &agent.skills) {
            self.emit_turn_event(&agent.id, TurnEvent::Note { text: format!("could not copy skills into the workspace: {e}") });
        }
    }

    /// After the library or the global instructions change: every agent picks them up on its next turn.
    pub async fn setup_changed(&self) { self.reset_all().await; }

    // ---- connectors (MCP servers) ----

    pub fn agent_connectors(&self, agent: &crate::Agent) -> Vec<crate::mcp::Connector> {
        if agent.connectors.is_empty() { return vec![]; }
        self.store.connectors().into_iter().filter(|k| k.enabled && agent.connectors.contains(&k.id)).collect()
    }

    /// A live connection to a connector, started on first use.
    pub async fn connector_conn(&self, k: &crate::mcp::Connector) -> anyhow::Result<Arc<crate::mcp::McpConn>> {
        if let Some(c) = self.mcp_conns.lock().await.get(&k.id).filter(|c| c.alive()) { return Ok(c.clone()); }
        // A local (stdio) connector runs a program on this computer: only commands the user allowed.
        if k.kind == "stdio" && !self.stdio_allowed(&k.command) {
            anyhow::bail!("{} runs a program on this computer and its command is not allowed yet. Open Connectors and press Allow.", k.name);
        }
        let mut secrets: Vec<(String, String)> = k.secrets.iter()
            .filter_map(|n| self.store.secret(&crate::mcp::secret_id(&k.id, n)).map(|v| (n.clone(), v))).collect();
        if k.oauth { secrets.push(("Authorization".into(), format!("Bearer {}", self.oauth_token(k).await?))); }
        let _ = std::fs::create_dir_all(&self.workspaces);
        let c = Arc::new(crate::mcp::McpConn::connect(k, secrets, &self.workspaces).await?);
        self.mcp_conns.lock().await.insert(k.id.clone(), c.clone());
        Ok(c)
    }

    // ---- browser sign-in (MCP OAuth) ----

    pub fn oauth_tokens(&self, id: &str) -> Option<crate::mcp_oauth::Tokens> {
        self.store.secret(&crate::mcp_oauth::vault_id(id)).and_then(|s| serde_json::from_str(&s).ok())
    }

    /// A current access token, refreshed when it is about to expire.
    async fn oauth_token(&self, k: &crate::mcp::Connector) -> anyhow::Result<String> {
        let t = self.oauth_tokens(&k.id).ok_or_else(|| anyhow::anyhow!("{} is not signed in: open Connectors and press Sign in", k.name))?;
        if !crate::mcp_oauth::stale(&t) { return Ok(t.access_token); }
        let t = crate::mcp_oauth::refresh(&t).await.map_err(|e| anyhow::anyhow!("{}: the sign-in expired ({e}). Sign in again.", k.name))?;
        self.store.set_secret(&crate::mcp_oauth::vault_id(&k.id), &serde_json::to_string(&t)?)?;
        Ok(t.access_token)
    }

    /// Begin a browser sign-in; returns the page to open. `redirect_uri` comes back to this server.
    pub async fn oauth_start(&self, k: &crate::mcp::Connector, redirect_uri: &str) -> anyhow::Result<String> {
        if !self.store.encrypted() { anyhow::bail!("There is no secure place to keep sign-in tokens on this computer."); }
        let (url, state, pending) = crate::mcp_oauth::start(&k.id, &k.url, redirect_uri).await?;
        let mut p = self.oauth_pending.lock().unwrap();
        p.retain(|_, v| crate::store::now_ms() - v.started < 15 * 60_000); // forget sign-ins nobody finished
        p.insert(state, pending);
        Ok(url)
    }

    /// The browser came back with a code: save the tokens. Returns the connector's name.
    pub async fn oauth_finish(&self, state: &str, code: &str) -> anyhow::Result<String> {
        let p = self.oauth_pending.lock().unwrap().remove(state).ok_or_else(|| anyhow::anyhow!("this sign-in link is unknown or too old; start again from KochuKunj"))?;
        let k = self.store.connector(&p.connector).ok_or_else(|| anyhow::anyhow!("the connector was deleted"))?;
        let t = crate::mcp_oauth::finish(&p, code).await?;
        self.store.set_secret(&crate::mcp_oauth::vault_id(&k.id), &serde_json::to_string(&t)?)?;
        self.drop_connector(&k.id).await;
        self.reset_all().await; // agents list tools when they start: let them see this connector's
        self.broker.audit_note("connector_signed_in", serde_json::json!({"id": k.id, "name": k.name}));
        Ok(k.name)
    }

    pub async fn oauth_signout(&self, id: &str) {
        let _ = self.store.delete_secret(&crate::mcp_oauth::vault_id(id));
        self.drop_connector(id).await;
    }

    /// Close a connector's connection (after it was edited or deleted); the next use reconnects.
    pub async fn drop_connector(&self, id: &str) { self.mcp_conns.lock().await.remove(id); }

    /// Connect from scratch and list the tools: the Test button.
    pub async fn test_connector(&self, k: &crate::mcp::Connector) -> anyhow::Result<Vec<serde_json::Value>> {
        self.drop_connector(&k.id).await;
        self.connector_conn(k).await?.tools().await
    }

    /// The connector tools an agent sees, named `<connector>__<tool>`. A connector that fails is left out.
    pub async fn connector_tools(&self, agent_id: &str) -> Vec<serde_json::Value> {
        let Some(agent) = self.store.agent(agent_id).ok().flatten() else { return vec![] };
        let mut out = Vec::new();
        for k in self.agent_connectors(&agent) {
            let tools = match self.connector_conn(&k).await { Ok(c) => c.tools().await, Err(e) => Err(e) };
            match tools {
                Ok(ts) => for t in ts {
                    let name = t["name"].as_str().unwrap_or("");
                    let desc = t["description"].as_str().unwrap_or("");
                    out.push(serde_json::json!({
                        "name": crate::mcp::exposed(&k.name, name),
                        "description": format!("[{}] {}", k.name, desc),
                        "inputSchema": if t["inputSchema"].is_object() { t["inputSchema"].clone() } else { serde_json::json!({"type":"object"}) },
                        "annotations": t["annotations"].clone(),
                    }));
                },
                Err(e) => self.emit_turn_event(agent_id, TurnEvent::Note { text: format!("connector {} is unavailable: {e}", k.name) }),
            }
        }
        out
    }

    /// Run a connector tool for an agent, after the policy engine (and, when needed, the user) allows it.
    /// None when `name` is not one of this agent's connector tools.
    pub async fn call_connector_tool(&self, agent_id: &str, name: &str, args: &serde_json::Value) -> Option<serde_json::Value> {
        let fail = |m: String| serde_json::json!({"content":[{"type":"text","text":m}],"isError":true});
        let agent = self.store.agent(agent_id).ok().flatten()?;
        if !name.contains("__") { return None; }
        for k in self.agent_connectors(&agent) {
            if !name.starts_with(&format!("{}__", crate::mcp::slug(&k.name))) { continue; }
            let conn = match self.connector_conn(&k).await { Ok(c) => c, Err(e) => return Some(fail(format!("{} is unavailable: {e}", k.name))) };
            let tools = match conn.tools().await { Ok(t) => t, Err(e) => return Some(fail(format!("{}: {e}", k.name))) };
            let Some(tool) = tools.iter().find(|t| crate::mcp::exposed(&k.name, t["name"].as_str().unwrap_or("")) == name) else { continue };
            let real = tool["name"].as_str().unwrap_or("").to_string();
            let risk = crate::mcp::risk(tool);
            // An ACP agent at "Ask first" asks the user itself; the others leave asking to KochuKunj.
            let acp = backends::BACKENDS.iter().any(|b| b.id == agent.backend && b.protocol == "acp");
            let auto = if agent.access == "full" || (agent.access == "ask" && acp) { kochukunj_policy::Risk::Medium } else { kochukunj_policy::Risk::Low };
            let preview: String = args.to_string().chars().take(200).collect();
            let action = kochukunj_policy::Action {
                agent_id: agent_id.into(), tool: format!("mcp.{}", crate::mcp::slug(&k.name)), action: real.clone(), resource: k.name.clone(),
                workspace: agent.workspace.clone(), mode: kochukunj_policy::ExecMode::Sandbox, origin: kochukunj_policy::Origin::Agent, risk,
            };
            if !self.broker.authorize_tool(action, &format!("Use {}: {} {}", k.name, real, preview), Some(auto)).await {
                return Some(fail("This action was not approved (declined by the user or blocked by policy).".into()));
            }
            // What a connector returns comes from outside: treat it like page text.
            self.broker.mark_untrusted(agent_id);
            return Some(match conn.call(&real, args).await { Ok(r) => r, Err(e) => fail(format!("{} failed: {e}", k.name)) });
        }
        None
    }

    /// The agent that owns an MCP endpoint token.
    pub fn agent_for_token(&self, token: &str) -> Option<String> {
        self.mcp_tokens.lock().unwrap().iter().find(|(_, t)| t.as_str() == token).map(|(a, _)| a.clone())
    }

    /// MCP endpoint URL for an agent that may use the browser (None: not allowed or not available).
    pub fn mcp_url_for(&self, agent: &crate::Agent) -> Option<String> {
        if !self.browser_on(agent) && self.agent_connectors(agent).is_empty() { return None; }
        let base = self.mcp_base.read().unwrap().clone()?;
        let mut t = self.mcp_tokens.lock().unwrap();
        let token = t.entry(agent.id.clone()).or_insert_with(|| uuid::Uuid::new_v4().simple().to_string());
        Some(format!("{base}/mcp/{token}"))
    }

    /// Persist the user message, then wake the agent's worker. Messages are
    /// saved before processing, so a crash never loses a queued request.
    pub async fn send(self: &Arc<Self>, agent_id: &str, text: &str) -> anyhow::Result<()> { self.send_as(agent_id, text, text).await }

    /// Like `send`, but the agent receives `actual` while the chat history keeps `shown`. Scheduled tasks use it so
    /// a secret filled in from the vault is never written to the saved conversation.
    async fn send_as(self: &Arc<Self>, agent_id: &str, shown: &str, actual: &str) -> anyhow::Result<()> { self.send_marked(agent_id, shown, actual, None).await }

    pub(crate) async fn send_marked(self: &Arc<Self>, agent_id: &str, shown: &str, actual: &str, mark: Option<Handoff>) -> anyhow::Result<()> {
        self.enqueue(agent_id, shown, actual, mark, None).await
    }

    async fn enqueue(self: &Arc<Self>, agent_id: &str, shown: &str, actual: &str, mark: Option<Handoff>, run: Option<String>) -> anyhow::Result<()> {
        self.broker.clear_untrusted(agent_id); // the user is steering again
        let m = self.store.add_message(agent_id, "user", shown)?;
        self.inbox.lock().unwrap().entry(agent_id.to_string()).or_default().push_back(actual.to_string());
        self.marks.lock().unwrap().entry(agent_id.to_string()).or_default().push_back(mark);
        self.run_tags.lock().unwrap().entry(agent_id.to_string()).or_default().push_back(run);
        let _ = self.events.send(Event::Message(m));
        let mut qs = self.queues.lock().await;
        let tx = qs.entry(agent_id.to_string()).or_insert_with(|| self.spawn_worker(agent_id.to_string()));
        let _ = tx.send(());
        Ok(())
    }

    /// Check for due tasks every 5 seconds while the app is open. A task that came due while the app was closed
    /// runs once when it starts.
    pub fn start_scheduler(self: &Arc<Self>) {
        self.store.close_stale_runs();
        let rt = self.clone();
        tokio::spawn(async move {
            loop {
                rt.run_due_tasks().await;
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        });
    }
    /// The group chat `agent_id` is answering for right now, if any.
    pub(crate) fn serving_team(&self, agent_id: &str) -> Option<String> { self.teams.lock().unwrap().serving.get(agent_id).cloned() }
    /// `agent_id` started (Some) or finished (None) a turn for a group: the group shows "working" while any member is.
    fn team_turn(&self, agent_id: &str, team: &str, on: bool) {
        let mut s = self.teams.lock().unwrap();
        if on { s.serving.insert(agent_id.to_string(), team.to_string()); } else { s.serving.remove(agent_id); }
        let n = s.busy.entry(team.to_string()).or_insert(0);
        let before = *n;
        *n = if on { *n + 1 } else { n.saturating_sub(1) };
        if (before == 0) != (*n == 0) { let _ = self.events.send(Event::Thinking { agent_id: team.to_string(), on: *n > 0 }); }
    }
    /// The handoff chain `agent_id` is serving right now.
    pub(crate) fn serving_chain(&self, agent_id: &str) -> Vec<String> { self.serving.lock().unwrap().get(agent_id).cloned().unwrap_or_default() }
    /// Whether any agent is working or has a message waiting. A hosted server sleeps only when this is false.
    pub fn active(&self) -> bool {
        !self.busy.lock().unwrap().is_empty() || self.inbox.lock().unwrap().values().any(|q| !q.is_empty())
    }
    /// When the next scheduled task is due (ms since the epoch).
    pub fn next_task(&self) -> Option<i64> { self.store.tasks().into_iter().filter(|t| t.enabled).map(|t| t.next_run).min() }
    pub async fn run_due_tasks(self: &Arc<Self>) {
        let now = crate::store::now_ms();
        for t in self.store.tasks().into_iter().filter(|t| t.enabled && t.next_run <= now) { let _ = self.run_task(&t.id).await; }
    }
    /// Run a task now: fill its secrets in from the vault, send the prompt, and schedule the next run.
    pub async fn run_task(self: &Arc<Self>, id: &str) -> anyhow::Result<()> {
        let t = self.store.task(id).ok_or_else(|| anyhow::anyhow!("task not found"))?;
        let now = crate::store::now_ms();
        let once = t.schedule.starts_with("once:");
        let next = crate::schedule::next_run(&t.schedule, t.tz, now).unwrap_or(now + 86_400_000);
        let names = crate::schedule::placeholders(&t.prompt);
        let run_id = format!("r{:x}{:x}", now, rand_u16());
        let run = crate::store::Run { id: run_id.clone(), task_id: t.id.clone(), task_name: t.name.clone(), agent_id: t.agent_id.clone(),
            started: now, finished: 0, status: "running".into(), input: 0, output: 0, cost: None };
        let _ = self.store.add_run(&run);
        let result = match crate::schedule::resolve(&t.prompt, |n| self.store.get_vault(n)) {
            Err(missing) => Err(anyhow::anyhow!("the secret `{missing}` is not in the vault")),
            Ok(actual) => self.enqueue(&t.agent_id, &t.prompt, &actual, None, Some(run_id.clone())).await,
        };
        if let Err(e) = &result { let _ = self.store.finish_run(&run_id, crate::store::now_ms(), &e.to_string(), 0, 0, None); }
        // Names only: the audit log never sees a value.
        self.broker.audit_note("task_run", serde_json::json!({"task": t.name, "agent": t.agent_id, "secrets": names, "ok": result.is_ok()}));
        let status = match &result { Ok(()) => "ok".to_string(), Err(e) => e.to_string() };
        self.store.task_ran(id, now, next, &status)?;
        if once { self.store.set_task_enabled(id, false, next)?; } // a one-time task is done after its run
        if let Err(e) = &result { let _ = self.events.send(Event::Error { agent_id: t.agent_id.clone(), error: format!("Task \"{}\": {e}", t.name) }); }
        result
    }

    /// Go back to just before a user message: it and everything after it are deleted, the agent forgets them
    /// (its provider session restarts and gets the earlier conversation as context). Returns the deleted message.
    pub async fn rewind(&self, agent_id: &str, message_id: &str) -> anyhow::Result<crate::Message> {
        if self.busy.lock().unwrap().contains(agent_id) {
            self.cancel(agent_id).await;
            for _ in 0..100 {
                if !self.busy.lock().unwrap().contains(agent_id) { break; }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            if self.busy.lock().unwrap().contains(agent_id) { anyhow::bail!("the agent is still busy; try again in a moment"); }
        }
        let m = self.store.delete_messages_from(agent_id, message_id)?.ok_or_else(|| anyhow::anyhow!("message not found"))?;
        if m.role != "user" { anyhow::bail!("only your own messages can be edited"); }
        self.inbox.lock().unwrap().remove(agent_id);
        self.marks.lock().unwrap().remove(agent_id);
        self.store.set_session_id(agent_id, "")?;
        self.reset(agent_id).await;
        self.rehydrate.lock().unwrap().insert(agent_id.to_string());
        Ok(m)
    }

    /// Before a turn: has this agent reached a daily budget? "stop" refuses the turn; "ask" asks the user
    /// once per day (a permission request, so the phone is notified too).
    async fn check_budget(&self, agent_id: &str) -> anyhow::Result<()> {
        let now = crate::store::now_ms();
        let Some((b, spent)) = crate::budget::reached(&self.store, agent_id, now) else { return Ok(()) };
        let tz = crate::budget::load(&self.store).tz;
        let day = (agent_id.to_string(), crate::budget::day_start(now, tz));
        if self.budget_ok.lock().unwrap().contains(&day) { return Ok(()); }
        let whose = if b.agent.is_some() { "this agent's" } else { "the all-agents" };
        let line = format!("Budget reached: ${spent:.2} spent today against {whose} limit of ${:.2} a day", b.daily);
        self.broker.audit_note("budget_reached", serde_json::json!({"agent": agent_id, "spent": spent, "daily": b.daily, "action": b.action}));
        if b.action == "ask" {
            let opts = vec![
                crate::broker::PermissionOption { id: "allow".into(), name: "Keep going today".into(), kind: "allow_once".into() },
                crate::broker::PermissionOption { id: "reject".into(), name: "Stop".into(), kind: "reject_once".into() },
            ];
            // A real question even for agents with full access: "ask" access level makes the policy park it.
            if self.broker.request(agent_id, "ask", &format!("{line}. Keep going?"), opts).await.as_deref() == Some("allow") {
                self.budget_ok.lock().unwrap().insert(day);
                return Ok(());
            }
        }
        anyhow::bail!("{line}. Raise or remove the limit in Budgets to continue.")
    }

    fn spawn_worker(self: &Arc<Self>, agent_id: String) -> mpsc::UnboundedSender<()> {
        let (tx, mut rx) = mpsc::unbounded_channel::<()>();
        let rt = self.clone();
        tokio::spawn(async move {
            // One wake-up per queued user message, handled strictly in order.
            while rx.recv().await.is_some() {
                let _ = rt.events.send(Event::Thinking { agent_id: agent_id.clone(), on: true });
                rt.busy.lock().unwrap().insert(agent_id.clone());
                let mark = rt.marks.lock().unwrap().get_mut(&agent_id).and_then(|q| q.pop_front()).flatten();
                let run = rt.run_tags.lock().unwrap().get_mut(&agent_id).and_then(|q| q.pop_front()).flatten();
                let started = crate::store::now_ms();
                match &mark { Some(h) => { rt.serving.lock().unwrap().insert(agent_id.clone(), h.chain.clone()); } None => { rt.serving.lock().unwrap().remove(&agent_id); } }
                let team = mark.as_ref().and_then(|h| h.team.clone());
                if let Some(t) = &team { rt.team_turn(&agent_id, t, true); }
                let res = rt.turn(&agent_id).await;
                if let Some(run) = &run {
                    // The run's tokens and cost: every model call this agent made during the turn (fallbacks too).
                    let calls: Vec<_> = rt.store.usage_since(started).into_iter().filter(|u| u.agent_id == agent_id).collect();
                    let cost = calls.iter().filter_map(|u| u.cost).fold(None, |a: Option<f64>, c| Some(a.unwrap_or(0.0) + c));
                    let status = match &res { Ok(()) => "ok".to_string(), Err(e) => e.to_string() };
                    let _ = rt.store.finish_run(run, crate::store::now_ms(), &status,
                        calls.iter().map(|u| u.input + u.cached + u.cache_write).sum(), calls.iter().map(|u| u.output).sum(), cost);
                }
                rt.busy.lock().unwrap().remove(&agent_id);
                rt.serving.lock().unwrap().remove(&agent_id);
                if let Some(t) = &team { rt.team_turn(&agent_id, t, false); }
                let pending = rt.after_turn.lock().unwrap().remove(&agent_id);
                if let Some(new_session) = pending { rt.apply_settings(&agent_id, new_session).await; }
                if let Some(h) = mark { crate::handoff::reply(&rt, &agent_id, &h, res.as_ref().err().map(|e| e.to_string())).await; }
                if let Err(e) = res {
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
        } else if backends::BACKENDS.iter().any(|b| b.id == backend && b.protocol == "sdk") {
            // The Claude SDK has no model-list call of its own: use the API key's live list when there is one.
            let key = self.store.secret("anthropic").unwrap_or_default();
            let live = match (self.claude_auth() == "apikey" && !key.is_empty(), crate::chat::provider("anthropic")) {
                (true, Some(def)) => crate::chat::Endpoint { def, key, base: def.base.to_string() }.models().await.unwrap_or_default(),
                _ => vec![],
            };
            if live.is_empty() { crate::provider::builtin_models() } else { live }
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
        let key = self.store.secret(def.id).unwrap_or_default();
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
            _ => if self.store.has_secret("anthropic") { "apikey".into() } else { "account".into() },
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

    /// An agent changed its own settings (from a tool, mid-turn). Applied once the turn ends, so the
    /// running turn is not cut off; at once when nothing is running.
    pub async fn reset_after_turn(&self, agent_id: &str, new_session: bool) {
        if self.busy.lock().unwrap().contains(agent_id) {
            let mut m = self.after_turn.lock().unwrap();
            let e = m.entry(agent_id.to_string()).or_insert(false);
            *e |= new_session;
        } else {
            self.apply_settings(agent_id, new_session).await;
        }
    }
    async fn apply_settings(&self, agent_id: &str, new_session: bool) {
        if new_session { let _ = self.store.set_session_id(agent_id, ""); }
        self.reset(agent_id).await;
    }

    /// Drop an agent's live driver (its settings changed). Dropping kills an ACP process.
    pub async fn reset(&self, agent_id: &str) {
        self.broker.cancel_agent(agent_id);
        let prefix = format!("{agent_id}#");
        self.drivers.lock().await.retain(|k, _| k != agent_id && !k.starts_with(&prefix));
    }

    /// Stop an agent's running turn and anything it waits on. False when nothing is running.
    pub async fn cancel(&self, agent_id: &str) -> bool {
        self.broker.cancel_agent(agent_id);
        let prefix = format!("{agent_id}#");
        let drivers = self.drivers.lock().await;
        let mut any = false;
        for (k, d) in drivers.iter() { if (k == agent_id || k.starts_with(&prefix)) && d.alive() { any |= d.cancel(); } }
        any
    }

    /// The agent's driver: reuse the live one, or start the right kind for its backend.
    /// The registry lock is not held while a backend starts (npx can take minutes).
    async fn driver_for(&self, agent: &crate::Agent, key: &str) -> anyhow::Result<Arc<dyn Driver>> {
        if let Some(d) = self.drivers.lock().await.get(key).filter(|d| d.alive()) {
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
            self.sync_skills(agent);
            let mut system = self.instructions_for(agent);
            if !system.is_empty() { system.push_str("\n\n"); }
            system.push_str("You work in your own workspace folder and can use tools to list, read and write files there. Files the user attaches are saved in the `attachments` folder of your workspace; images are also shown to you directly.");
            if self.browser_on(agent) { system.push_str(" You can also browse the web with the browser_* tools: they open KochuKunj's own browser panel. When you start a local server, give the plain URL instead of opening it."); }
            let driver: Arc<dyn Driver> = Arc::new(crate::chat::ChatDriver::new(ep, system, agent.model.clone(), &all[..upto]).with_tools(crate::chat::ChatTools {
                workspace: std::path::PathBuf::from(&agent.workspace), mcp_url: self.mcp_url_for(agent), browser: self.browser_on(agent),
                extra: self.connector_tools(&agent.id).await,
            }));
            return self.finish_driver(agent, key, driver).await;
        }
        if backend.protocol == "sdk" {
            if !backends::catalog().iter().any(|b| b.backend.id == backend.id && b.installed) {
                anyhow::bail!("Claude (your account, SDK) is not installed. Open Settings and press Install (needs Node.js).");
            }
            let dir = backends::runtime_dir(backend.id).ok_or_else(|| anyhow::anyhow!("runtime folder is not configured"))?;
            let api_key = if self.claude_auth() == "apikey" {
                let k = self.store.secret("anthropic").unwrap_or_default();
                if k.is_empty() { anyhow::bail!("Claude SDK is set to use an API key, but none is saved. Add your Anthropic API key in Settings."); }
                Some(k)
            } else { None };
            self.sync_skills(agent);
            let driver: Arc<dyn Driver> = Arc::new(crate::sdk::SdkClient::start(&dir, &ws, resume, self.mcp_url_for(agent), self.browser_on(agent), api_key).await?);
            return self.finish_driver(agent, key, driver).await;
        }
        let cmd = backends::command_for(&agent.backend, &agent.command)
            .ok_or_else(|| anyhow::anyhow!("unknown backend `{}`", agent.backend))?;
        if let Some(prog) = cmd.split_whitespace().next().filter(|p| !p.contains(['/', '\\'])) {
            if !backends::on_path(prog) {
                anyhow::bail!("`{prog}` is not installed. Open Settings and press Install next to the backend (or set a custom command for this agent), then try again.");
            }
        }
        self.sync_skills(agent);
        let mcp: Vec<serde_json::Value> = self.mcp_url_for(agent).into_iter()
            .map(|url| serde_json::json!({"type": "http", "name": "kochukunj-browser", "url": url, "headers": []}))
            .collect();
        let driver: Arc<dyn Driver> = Arc::new(AcpClient::start_with(&cmd, &ws, resume, mcp).await?);
        self.finish_driver(agent, key, driver).await
    }

    async fn finish_driver(&self, agent: &crate::Agent, key: &str, driver: Arc<dyn Driver>) -> anyhow::Result<Arc<dyn Driver>> {
        if !agent.model.is_empty() {
            if let Err(e) = driver.set_model(&agent.model).await {
                self.emit_turn_event(&agent.id, TurnEvent::Note { text: format!("could not set model `{}`: {e}", agent.model) });
            }
        }
        self.drivers.lock().await.insert(key.to_string(), driver.clone());
        Ok(driver)
    }

    /// Log a turn event and tell every client.
    fn emit_turn_event(&self, agent_id: &str, event: TurnEvent) {
        if let TurnEvent::Usage { input, cached, cache_write, output, cost, model } = event {
            if let Some(a) = self.usage_acc.lock().unwrap().get_mut(agent_id) { a.add(input, cached, cache_write, output, cost, model); }
            return;
        }
        if let (TurnEvent::Tool { title }, Some(a)) = (&event, self.usage_acc.lock().unwrap().get_mut(agent_id)) { a.saw(title); }
        if let (false, Ok(data)) = (matches!(event, TurnEvent::Delta { .. }), serde_json::to_value(&event)) {
            let _ = self.store.log_event(agent_id, "turn", &data);
        }
        let _ = self.events.send(Event::Turn { agent_id: agent_id.to_string(), event });
    }

    async fn turn(&self, agent_id: &str) -> anyhow::Result<()> {
        let mut agent = self.store.agent(agent_id)?.ok_or_else(|| anyhow::anyhow!("agent not found"))?;
        self.check_budget(agent_id).await?;
        self.ensure_workspace(&mut agent)?;
        // The provider session holds the conversation, so send only this turn's message: the oldest queued
        // one (first in, first out). After a restart the queue is empty: use the last user message.
        let queued = self.inbox.lock().unwrap().get_mut(agent_id).and_then(|q| q.pop_front());
        let text = match queued {
            Some(t) => t,
            None => self.store.messages(agent_id, 20)?.into_iter().rev().find(|m| m.role == "user").map(|m| m.text).unwrap_or_default(),
        };
        let first = if self.rehydrate.lock().unwrap().remove(agent_id) { agent.session_id.clear(); self.with_context(&agent, agent_id, &text) } else { text.clone() };
        let reply = match self.attempt(&agent, agent_id, &first, true).await {
            Ok(r) => r,
            Err(e) if agent.fallbacks.is_empty() || e.to_string().to_lowercase().contains("cancel") => return Err(e),
            Err(first) => {
                // The priority chain: try each fallback in order, with the recent conversation for context.
                let mut last = first;
                let mut got = None;
                for (i, fb) in agent.fallbacks.iter().enumerate().take(crate::MAX_FALLBACKS) {
                    self.emit_turn_event(agent_id, TurnEvent::Note { text: format!("{} failed ({}). Trying fallback {}: {}{}", self.label(&agent.backend, &agent.command), last.to_string().lines().next().unwrap_or(""), i + 1, self.label(&fb.backend, &fb.command), if fb.model.is_empty() { String::new() } else { format!(" · {}", fb.model) }) });
                    if agent.fallback_ask {
                        let title = format!("{} failed: {}. Switch to backup {}: {}{}?", self.label(&agent.backend, &agent.command), last.to_string().lines().next().unwrap_or(""), i + 1, self.label(&fb.backend, &fb.command), if fb.model.is_empty() { String::new() } else { format!(" · {}", fb.model) });
                        let opts = vec![
                            crate::broker::PermissionOption { id: "allow".into(), name: "Switch".into(), kind: "allow_once".into() },
                            crate::broker::PermissionOption { id: "reject".into(), name: "Don't switch".into(), kind: "reject_once".into() },
                        ];
                        if self.broker.request(agent_id, "ask", &title, opts).await.as_deref() != Some("allow") {
                            return Err(anyhow::anyhow!("{} failed and switching to a backup was declined: {}", self.label(&agent.backend, &agent.command), last.to_string().lines().next().unwrap_or("")));
                        }
                    }
                    let mut a2 = agent.clone();
                    a2.backend = fb.backend.clone(); a2.command = fb.command.clone(); a2.model = fb.model.clone(); a2.session_id.clear();
                    let key = format!("{agent_id}#{i}");
                    let t = self.with_context(&a2, agent_id, &text);
                    match self.attempt(&a2, &key, &t, false).await {
                        Ok(r) => { got = Some(r); break; }
                        Err(e) if e.to_string().to_lowercase().contains("cancel") => return Err(e),
                        Err(e) => last = e,
                    }
                }
                match got { Some(r) => r, None => return Err(anyhow::anyhow!("every model failed. Last error: {last}")) }
            }
        };
        let m = self.store.add_message(agent_id, "assistant", &reply)?;
        let _ = self.events.send(Event::Message(m));
        Ok(())
    }

    fn label(&self, backend: &str, command: &str) -> String {
        match backend {
            "default" => "Built-in".into(),
            "openai-compat" => if command.is_empty() { "openai".into() } else { command.to_string() },
            b => backends::BACKENDS.iter().find(|x| x.id == b).map(|x| x.label.to_string()).unwrap_or_else(|| b.to_string()),
        }
    }

    /// A fallback has no session of its own, so give a CLI the recent conversation along with the message.
    /// Chat-style API backends rebuild the conversation from the saved messages themselves.
    fn with_context(&self, a: &crate::Agent, agent_id: &str, text: &str) -> String {
        let api = a.backend == "default" || backends::BACKENDS.iter().any(|b| b.id == a.backend && b.protocol == "api");
        if api { return text.to_string(); }
        let recent = self.store.messages(agent_id, 12).unwrap_or_default();
        let lines: Vec<String> = recent.iter().rev().skip(1).rev().filter(|m| m.role == "user" || m.role == "assistant")
            .map(|m| format!("{}: {}", if m.role == "user" { "User" } else { "Assistant" }, m.text.chars().take(1500).collect::<String>())).collect();
        if lines.is_empty() { text.to_string() } else { format!("Earlier in this conversation (another model was answering):\n{}\n\nCurrent message from the user:\n{}", lines.join("\n"), text) }
    }

    /// One try with one backend, recorded in usage (tokens when the backend reports them, always the time).
    async fn attempt(&self, agent: &crate::Agent, key: &str, text: &str, primary: bool) -> anyhow::Result<String> {
        // A model left empty means the backend's default: name it when the provider has one, so it can be priced.
        let model = if !agent.model.is_empty() { agent.model.clone() } else {
            crate::chat::resolve(&agent.backend, &agent.command).map(|d| d.default_model.to_string()).filter(|m| !m.is_empty()).unwrap_or_default()
        };
        let mut acc = crate::usage::UsageAcc { backend: self.label(&agent.backend, &agent.command), model, ..Default::default() };
        acc.saw(text); // "/pdf ..." asks for a skill
        self.usage_acc.lock().unwrap().insert(agent.id.clone(), acc);
        let start = std::time::Instant::now();
        let r = self.attempt_once(agent, key, text, primary).await;
        if let Some(a) = self.usage_acc.lock().unwrap().remove(&agent.id) {
            let skills: Vec<String> = a.skills.into_iter().filter(|s| agent.skills.contains(s)).collect();
            let row = crate::store::UsageRow {
                ts: crate::store::now_ms(), agent_id: agent.id.clone(), backend: a.backend, model: if a.model.is_empty() { "(default)".into() } else { a.model },
                input: a.input, cached: a.cached, cache_write: a.cache_write, output: a.output,
                cost: a.cost, priced: a.requests > 0 && a.unpriced == 0, reported: a.requests > 0,
                ms: start.elapsed().as_millis() as i64, ok: r.is_ok(), skills,
            };
            let _ = self.store.add_usage(&row);
        }
        r
    }

    /// One try with one backend. Only the primary keeps its provider session id.
    async fn attempt_once(&self, agent: &crate::Agent, key: &str, text: &str, primary: bool) -> anyhow::Result<String> {
        if agent.backend == "default" {
            let mut history = self.store.messages(&agent.id, 40)?;
            // The saved copy of this turn may hold a placeholder where `text` has the real value.
            if primary { if let Some(m) = history.iter_mut().rev().find(|m| m.role == "user") { m.text = text.to_string(); } }
            let system = format!("You are {}. {}", agent.name, self.instructions_for(agent));
            return self.provider.complete(&system, &history, &agent.model).await;
        }
        let driver = self.driver_for(agent, key).await?;
        // The agent's instructions ride along on the first turn of a fresh session; when its skills or the
        // global instructions change later, the next turn carries them again.
        let setup = self.instructions_for(agent);
        let sig_key = format!("setup.sent.{}", agent.id);
        // What counts as a change worth re-sending: everything except memories the agent saved itself (it already
        // knows those); a memory the user added or edited does count.
        let sig_src = format!("{}\n{}", self.instructions_without_memory(agent),
            self.store.memories(&agent.id).iter().filter(|m| !m.by_agent).map(|m| format!("{}:{}", m.id, m.text)).collect::<Vec<_>>().join("\n"));
        let sig = format!("{:x}", { use std::hash::{Hash, Hasher}; let mut h = std::collections::hash_map::DefaultHasher::new(); sig_src.hash(&mut h); h.finish() });
        let changed = primary && !agent.session_id.is_empty() && self.store.setting(&sig_key).is_some_and(|s| s != sig);
        if primary { let _ = self.store.set_setting(&sig_key, &sig); }
        let mut prefix = if changed { format!("[KochuKunj: your instructions or skills changed. From now on:]\n{setup}") } else { setup };
        if agent.browser && agent.backend != "claude-sdk" {
            if !prefix.is_empty() { prefix.push_str("\n\n"); }
            prefix.push_str("You run inside KochuKunj. To browse the web use the browser tools: they open KochuKunj's own browser panel. Never launch the system browser or a shell command to open a page. When you start a local server or finish a page, give the plain URL in your reply instead of opening it; the user clicks it.");
        }
        // API providers already have all of this in their system prompt (and keep no session id).
        let api = backends::BACKENDS.iter().any(|b| b.id == agent.backend && b.protocol == "api");
        let text = if !api && (agent.session_id.is_empty() || changed) && !prefix.is_empty() { format!("{}\n\n{}", prefix, text) } else { text.to_string() };
        let ctx = TurnCtx { agent_id: agent.id.clone(), access: agent.access.clone(), broker: self.broker.clone() };
        let id = agent.id.clone();
        let res = driver.prompt(&text, &ctx, &mut |e| self.emit_turn_event(&id, e)).await;
        if !driver.alive() { self.drivers.lock().await.remove(key); }
        let reply = res?;
        let sid = driver.session_id();
        if primary && !sid.is_empty() && sid != agent.session_id { self.store.set_session_id(&agent.id, &sid)?; }
        Ok(reply)
    }
}

fn rand_u16() -> u16 { (uuid::Uuid::new_v4().as_u128() & 0xffff) as u16 }
