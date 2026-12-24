//! SQLite is the single source of truth for agents and conversations.
use crate::{Agent, Message};
use rusqlite::{params, Connection};
use std::sync::Mutex;

/// One run of a scheduled task: when, how it went, and the tokens and cost of its turn.
#[derive(Clone, Debug, serde::Serialize, PartialEq)]
pub struct Run {
    pub id: String, pub task_id: String, pub task_name: String, pub agent_id: String,
    /// ms since the epoch; `finished` is 0 while the run is queued or working.
    pub started: i64, pub finished: i64,
    /// "running", "ok" or the error.
    pub status: String,
    pub input: u64, pub output: u64, pub cost: Option<f64>,
}

/// A prompt an agent runs on a schedule. The prompt may hold `{{secret:NAME}}` placeholders, never values.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Task {
    pub id: String, pub agent_id: String, pub name: String, pub prompt: String,
    /// `every:<minutes>`, `daily:HH:MM` or `weekdays:HH:MM`.
    pub schedule: String,
    /// The user's offset from UTC in minutes (east positive).
    pub tz: i64,
    pub enabled: bool, pub next_run: i64, pub last_run: i64, pub last_status: String,
}

pub struct Store(Mutex<Connection>, Mutex<Option<kochukunj_vault::Vault>>, bool);

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn now_ms() -> i64 { now() }

/// A fact an agent keeps across sessions. `by_agent`: it saved it itself (false: the user wrote it).
#[derive(Clone, Debug, serde::Serialize)]
pub struct Memory { pub id: String, pub agent_id: String, pub text: String, pub by_agent: bool, pub created: i64, pub updated: i64 }
fn memory_row(r: &rusqlite::Row) -> rusqlite::Result<Memory> {
    Ok(Memory { id: r.get(0)?, agent_id: r.get(1)?, text: r.get(2)?, by_agent: r.get::<_, i64>(3)? != 0, created: r.get(4)?, updated: r.get(5)? })
}

/// A group chat: agents in one thread. The lead answers messages that @mention no one and splits the work.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Team { pub id: String, pub name: String, pub members: Vec<String>, pub lead: String, pub created: i64 }

/// A page an agent made: a document or dashboard (Markdown with charts, or a whole HTML page).
#[derive(Clone, Debug, serde::Serialize)]
pub struct Page { pub id: String, pub agent_id: String, pub title: String, pub kind: String, pub content: String, pub created: i64, pub updated: i64 }
fn page_row(r: &rusqlite::Row) -> rusqlite::Result<Page> {
    Ok(Page { id: r.get(0)?, agent_id: r.get(1)?, title: r.get(2)?, kind: r.get(3)?, content: r.get(4)?, created: r.get(5)?, updated: r.get(6)? })
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct UsageRow {
    pub ts: i64, pub agent_id: String, pub backend: String, pub model: String,
    /// Uncached input; cache reads (`cached`) and cache writes are counted apart.
    pub input: u64, pub cached: u64, pub cache_write: u64, pub output: u64,
    /// The cost estimate in USD; `priced` false when some request had no known price (cost covers the rest).
    pub cost: Option<f64>, pub priced: bool,
    /// False when the backend reported no token counts for this call.
    pub reported: bool,
    pub ms: i64, pub ok: bool,
    /// Skills the agent read during the call.
    pub skills: Vec<String>,
}
/// A fresh random id (32 hex characters).
pub fn new_id() -> String { uuid::Uuid::new_v4().simple().to_string() }

impl Store {
    pub fn open(path: &str) -> anyhow::Result<Self> {
        let c = Connection::open(path)?;
        // Migrations are append-only: never edit an old one, user data lives here.
        c.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS agents(
               id TEXT PRIMARY KEY, name TEXT NOT NULL, instructions TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS messages(
               id TEXT PRIMARY KEY, agent_id TEXT NOT NULL, role TEXT NOT NULL,
               text TEXT NOT NULL, ts INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS messages_agent_ts ON messages(agent_id, ts);
             CREATE TABLE IF NOT EXISTS events(
               id INTEGER PRIMARY KEY AUTOINCREMENT, agent_id TEXT NOT NULL, ts INTEGER NOT NULL,
               kind TEXT NOT NULL, data TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS events_agent ON events(agent_id, id);
             CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS audit(
               seq INTEGER PRIMARY KEY, ts INTEGER NOT NULL, kind TEXT NOT NULL, data TEXT NOT NULL,
               prev TEXT NOT NULL, hash TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS tasks(
               id TEXT PRIMARY KEY, agent_id TEXT NOT NULL, name TEXT NOT NULL, prompt TEXT NOT NULL,
               schedule TEXT NOT NULL, tz INTEGER NOT NULL DEFAULT 0, enabled INTEGER NOT NULL DEFAULT 1,
               next_run INTEGER NOT NULL, last_run INTEGER NOT NULL DEFAULT 0, last_status TEXT NOT NULL DEFAULT '');
             CREATE TABLE IF NOT EXISTS connectors(id TEXT PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS teams(id TEXT PRIMARY KEY, name TEXT NOT NULL, members TEXT NOT NULL, lead TEXT NOT NULL, created INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS pages(
               id TEXT PRIMARY KEY, agent_id TEXT NOT NULL, title TEXT NOT NULL, kind TEXT NOT NULL, content TEXT NOT NULL,
               created INTEGER NOT NULL, updated INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS memories(
               id TEXT PRIMARY KEY, agent_id TEXT NOT NULL, text TEXT NOT NULL, by_agent INTEGER NOT NULL,
               created INTEGER NOT NULL, updated INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS memories_agent ON memories(agent_id, created);
             CREATE TABLE IF NOT EXISTS usage(
               id INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER NOT NULL, agent_id TEXT NOT NULL,
               backend TEXT NOT NULL, model TEXT NOT NULL, input INTEGER NOT NULL, output INTEGER NOT NULL,
               cost REAL, ms INTEGER NOT NULL, ok INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS usage_ts ON usage(ts);
             CREATE TABLE IF NOT EXISTS runs(
               id TEXT PRIMARY KEY, task_id TEXT NOT NULL, task_name TEXT NOT NULL, agent_id TEXT NOT NULL,
               started INTEGER NOT NULL, finished INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL,
               input INTEGER NOT NULL DEFAULT 0, output INTEGER NOT NULL DEFAULT 0, cost REAL);
             CREATE INDEX IF NOT EXISTS runs_started ON runs(started);
             CREATE TRIGGER IF NOT EXISTS audit_no_update BEFORE UPDATE ON audit BEGIN SELECT RAISE(ABORT, 'audit log is append-only'); END;
             CREATE TRIGGER IF NOT EXISTS audit_no_delete BEFORE DELETE ON audit BEGIN SELECT RAISE(ABORT, 'audit log is append-only'); END;",
        )?;
        // Append-only column migrations (SQLite has no ADD COLUMN IF NOT EXISTS).
        let have: Vec<String> = c
            .prepare("PRAGMA table_info(agents)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        let have_msg: Vec<String> = c.prepare("PRAGMA table_info(messages)")?.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<_, _>>()?;
        if !have_msg.iter().any(|h| h == "author") { c.execute("ALTER TABLE messages ADD COLUMN author TEXT NOT NULL DEFAULT ''", [])?; }
        // The usage table grew cache and skill columns after it first shipped.
        let have_usage: Vec<String> = c.prepare("PRAGMA table_info(usage)")?.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<_, _>>()?;
        for (col, def) in [("cached", "INTEGER NOT NULL DEFAULT 0"), ("cache_write", "INTEGER NOT NULL DEFAULT 0"), ("reported", "INTEGER NOT NULL DEFAULT 1"), ("priced", "INTEGER NOT NULL DEFAULT 0"), ("skills", "TEXT NOT NULL DEFAULT ''")] {
            if !have_usage.iter().any(|h| h == col) { c.execute(&format!("ALTER TABLE usage ADD COLUMN {col} {def}"), [])?; }
        }
        for (col, def) in [("backend", "'default'"), ("command", "''"), ("workspace", "''"), ("session_id", "''"), ("model", "''"), ("access", "'full'"), ("avatar", "''"), ("browser", "''"), ("fallbacks", "'[]'"), ("fallback_ask", "''"), ("connectors", "'[]'"), ("skills", "'[]'")] {
            if !have.iter().any(|h| h == col) {
                c.execute(&format!("ALTER TABLE agents ADD COLUMN {col} TEXT NOT NULL DEFAULT {def}"), [])?;
            }
        }
        // The `claude -p` backend was removed: those agents move to the Claude Code (ACP) backend and start a fresh session.
        c.execute("UPDATE agents SET backend='claude-code', session_id='' WHERE backend='claude-cli'", [])?;
        // The per-provider API backends became one `openai-compat` backend; the provider moved to `command`.
        c.execute("UPDATE agents SET command=backend, backend='openai-compat' WHERE backend IN ('openai','gemini','openrouter','groq','mistral','deepseek','xai','together','ollama','lmstudio','custom')", [])?;
        Ok(Self(Mutex::new(c), Mutex::new(None), path == ":memory:"))
    }

    /// The secret that unlocks the vault. It lives in the OS credential store (never in the database), so a copy of
    /// the database alone reveals nothing. `KOCHUKUNJ_MASTER_KEY` overrides it for headless use. None: no secure place for it.
    fn master(&self) -> Option<String> {
        if let Ok(k) = std::env::var("KOCHUKUNJ_MASTER_KEY") { if !k.is_empty() { return Some(k); } }
        if self.2 { return Some("in-memory".into()); }
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let e = keyring::Entry::new("kochukunj", "vault-master").ok()?;
            if let Ok(k) = e.get_password() { return Some(k); }
            let k = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
            e.set_password(&k).ok()?;
            return Some(k);
        }
        #[allow(unreachable_code)]
        None
    }

    /// Run `f` on the unlocked vault, saving it afterwards. Ok(None) when no master secret is available.
    fn with_vault<R>(&self, f: impl FnOnce(&mut kochukunj_vault::Vault) -> Result<R, kochukunj_vault::VaultError>) -> anyhow::Result<Option<R>> {
        let mut slot = self.1.lock().unwrap();
        if slot.is_none() {
            let Some(master) = self.master() else { return Ok(None) };
            let v = match self.setting("vault.sealed").and_then(|j| serde_json::from_str::<kochukunj_vault::Sealed>(&j).ok()) {
                Some(sealed) => { let mut v = kochukunj_vault::Vault::from_sealed(sealed); v.unlock(&master).map_err(|e| anyhow::anyhow!("could not unlock the key vault: {e}"))?; v }
                None => kochukunj_vault::Vault::create(&master).map_err(|e| anyhow::anyhow!("{e}"))?,
            };
            *slot = Some(v);
        }
        let v = slot.as_mut().unwrap();
        let r = f(v).map_err(|e| anyhow::anyhow!("{e}"))?;
        self.set_setting("vault.sealed", &serde_json::to_string(v.sealed())?)?;
        Ok(Some(r))
    }

    /// A saved API key. Older plaintext keys move into the vault the first time they are read.
    pub fn secret(&self, id: &str) -> Option<String> {
        let sid = format!("key.{id}");
        if let Ok(Some(v)) = self.with_vault(|v| Ok(v.get(&sid).ok().map(|s| s.to_string()))) { if v.is_some() { return v; } }
        let legacy = self.setting(&sid)?;
        if self.set_secret(id, &legacy).is_ok() && self.encrypted() { /* moved */ }
        Some(legacy)
    }
    pub fn set_secret(&self, id: &str, value: &str) -> anyhow::Result<()> {
        let sid = format!("key.{id}");
        let meta = kochukunj_vault::Meta { name: sid.clone(), category: "api-key".into(), expires: None };
        match self.with_vault(|v| v.put(&sid, meta, value))? {
            Some(()) => { let _ = self.delete_setting(&sid); Ok(()) } // the plaintext copy goes
            None => self.set_setting(&sid, value),
        }
    }
    pub fn delete_secret(&self, id: &str) -> anyhow::Result<()> {
        let sid = format!("key.{id}");
        let _ = self.with_vault(|v| { let _ = v.delete(&sid); Ok(()) });
        self.delete_setting(&sid)
    }
    pub fn has_secret(&self, id: &str) -> bool { self.secret(id).is_some_and(|k| !k.is_empty()) }
    /// Whether keys are encrypted at rest here (false: no OS credential store, keys stay as plain settings).
    pub fn encrypted(&self) -> bool { self.1.lock().unwrap().is_some() || self.master().is_some() }

    /// Passwords, tokens and other secrets that tasks use, by name. They live only in the vault; with no
    /// secure place for the master secret they cannot be saved at all (never as plain settings).
    pub fn put_vault(&self, name: &str, value: &str) -> anyhow::Result<()> {
        if !crate::schedule::valid_name(name) { anyhow::bail!("a secret name uses letters, digits, - _ . only"); }
        let id = format!("vault.{name}");
        let meta = kochukunj_vault::Meta { name: id.clone(), category: "task".into(), expires: None };
        self.with_vault(|v| v.put(&id, meta, value))?.ok_or_else(|| anyhow::anyhow!("no secure place for the vault key on this computer"))
    }
    pub fn get_vault(&self, name: &str) -> Option<String> {
        let id = format!("vault.{name}");
        self.with_vault(|v| Ok(v.get(&id).ok().map(|s| s.to_string()))).ok().flatten().flatten()
    }
    pub fn delete_vault(&self, name: &str) -> anyhow::Result<()> {
        let id = format!("vault.{name}");
        self.with_vault(|v| { let _ = v.delete(&id); Ok(()) })?;
        Ok(())
    }
    /// Secrets KochuKunj keeps for itself (the remote-access session and host key). Same vault, but never listed
    /// with the user's own secrets. With no secure place for the master secret they are refused, not stored plain.
    pub fn put_internal(&self, name: &str, value: &str) -> anyhow::Result<()> {
        let id = format!("internal.{name}");
        let meta = kochukunj_vault::Meta { name: id.clone(), category: "internal".into(), expires: None };
        self.with_vault(|v| v.put(&id, meta, value))?.ok_or_else(|| anyhow::anyhow!("no secure place for keys on this computer (set KOCHUKUNJ_MASTER_KEY for headless use)"))
    }
    pub fn get_internal(&self, name: &str) -> Option<String> {
        let id = format!("internal.{name}");
        self.with_vault(|v| Ok(v.get(&id).ok().map(|s| s.to_string()))).ok().flatten().flatten()
    }
    pub fn delete_internal(&self, name: &str) -> anyhow::Result<()> {
        let id = format!("internal.{name}");
        self.with_vault(|v| { let _ = v.delete(&id); Ok(()) })?;
        Ok(())
    }
    /// Names only, never values.
    pub fn vault_names(&self) -> Vec<String> {
        self.with_vault(|v| Ok(v.list().into_iter().filter_map(|(k, _)| k.strip_prefix("vault.").map(String::from)).collect()))
            .ok().flatten().unwrap_or_default()
    }

    pub fn add_task(&self, t: &Task) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO tasks(id,agent_id,name,prompt,schedule,tz,enabled,next_run) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![t.id, t.agent_id, t.name, t.prompt, t.schedule, t.tz, t.enabled, t.next_run])?;
        Ok(())
    }
    /// One model call: who made it, on what, the tokens it used, its cost estimate and how long it took.
    pub fn add_usage(&self, r: &UsageRow) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO usage(ts,agent_id,backend,model,input,output,cost,ms,ok,cached,cache_write,reported,priced,skills) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![r.ts, r.agent_id, r.backend, r.model, r.input as i64, r.output as i64, r.cost, r.ms, r.ok as i64, r.cached as i64, r.cache_write as i64, r.reported as i64, r.priced as i64, r.skills.join(",")])?;
        Ok(())
    }
    /// When usage counting began (the first recorded call), if it has.
    pub fn usage_started(&self) -> Option<i64> { self.0.lock().unwrap().query_row("SELECT MIN(ts) FROM usage", [], |r| r.get::<_, Option<i64>>(0)).ok().flatten() }
    /// Model calls since `since` (ms), oldest first.
    pub fn usage_since(&self, since: i64) -> Vec<UsageRow> {
        let c = self.0.lock().unwrap();
        let Ok(mut s) = c.prepare("SELECT ts,agent_id,backend,model,input,output,cost,ms,ok,cached,cache_write,reported,priced,skills FROM usage WHERE ts>=?1 ORDER BY ts") else { return vec![] };
        s.query_map([since], |r| Ok(UsageRow {
            ts: r.get(0)?, agent_id: r.get(1)?, backend: r.get(2)?, model: r.get(3)?, input: r.get::<_, i64>(4)? as u64, output: r.get::<_, i64>(5)? as u64,
            cost: r.get(6)?, ms: r.get(7)?, ok: r.get::<_, i64>(8)? != 0, cached: r.get::<_, i64>(9)? as u64, cache_write: r.get::<_, i64>(10)? as u64,
            reported: r.get::<_, i64>(11)? != 0, priced: r.get::<_, i64>(12)? != 0,
            skills: r.get::<_, String>(13)?.split(',').filter(|s| !s.is_empty()).map(String::from).collect(),
        }))
            .map(|i| i.flatten().collect()).unwrap_or_default()
    }
    pub fn tasks(&self) -> Vec<Task> {
        let c = self.0.lock().unwrap();
        let Ok(mut s) = c.prepare("SELECT id,agent_id,name,prompt,schedule,tz,enabled,next_run,last_run,last_status FROM tasks ORDER BY name") else { return vec![] };
        s.query_map([], |r| Ok(Task { id: r.get(0)?, agent_id: r.get(1)?, name: r.get(2)?, prompt: r.get(3)?, schedule: r.get(4)?, tz: r.get(5)?, enabled: r.get::<_, i64>(6)? != 0, next_run: r.get(7)?, last_run: r.get(8)?, last_status: r.get(9)? }))
            .map(|i| i.flatten().collect()).unwrap_or_default()
    }
    pub fn task(&self, id: &str) -> Option<Task> { self.tasks().into_iter().find(|t| t.id == id) }
    pub fn set_task_enabled(&self, id: &str, on: bool, next_run: i64) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute("UPDATE tasks SET enabled=?2, next_run=?3 WHERE id=?1", params![id, on as i64, next_run])?;
        Ok(())
    }
    pub fn task_ran(&self, id: &str, ran: i64, next_run: i64, status: &str) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute("UPDATE tasks SET last_run=?2, next_run=?3, last_status=?4 WHERE id=?1", params![id, ran, next_run, status])?;
        Ok(())
    }
    pub fn add_run(&self, r: &Run) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO runs(id,task_id,task_name,agent_id,started,finished,status,input,output,cost) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![r.id, r.task_id, r.task_name, r.agent_id, r.started, r.finished, r.status, r.input as i64, r.output as i64, r.cost])?;
        Ok(())
    }
    pub fn finish_run(&self, id: &str, finished: i64, status: &str, input: u64, output: u64, cost: Option<f64>) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute("UPDATE runs SET finished=?2, status=?3, input=?4, output=?5, cost=?6 WHERE id=?1",
            params![id, finished, status, input as i64, output as i64, cost])?;
        Ok(())
    }
    /// The newest runs first, at most `limit`.
    pub fn runs(&self, limit: usize) -> Vec<Run> {
        let c = self.0.lock().unwrap();
        let Ok(mut s) = c.prepare("SELECT id,task_id,task_name,agent_id,started,finished,status,input,output,cost FROM runs ORDER BY started DESC LIMIT ?1") else { return vec![] };
        s.query_map([limit as i64], |r| Ok(Run { id: r.get(0)?, task_id: r.get(1)?, task_name: r.get(2)?, agent_id: r.get(3)?, started: r.get(4)?, finished: r.get(5)?,
            status: r.get(6)?, input: r.get::<_, i64>(7)? as u64, output: r.get::<_, i64>(8)? as u64, cost: r.get(9)? }))
            .map(|i| i.flatten().collect()).unwrap_or_default()
    }
    /// A run left "running" when the app closed never finished.
    pub fn close_stale_runs(&self) {
        let _ = self.0.lock().unwrap().execute("UPDATE runs SET status='interrupted: the app closed', finished=started WHERE finished=0", []);
    }
    pub fn delete_task(&self, id: &str) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute("DELETE FROM tasks WHERE id=?1", params![id])?;
        Ok(())
    }

    pub fn connectors(&self) -> Vec<crate::mcp::Connector> {
        let c = self.0.lock().unwrap();
        let Ok(mut s) = c.prepare("SELECT data FROM connectors") else { return vec![] };
        let mut v: Vec<crate::mcp::Connector> = s.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().filter_map(|d| serde_json::from_str(&d).ok()).collect()).unwrap_or_default();
        v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        v
    }
    pub fn connector(&self, id: &str) -> Option<crate::mcp::Connector> { self.connectors().into_iter().find(|c| c.id == id) }
    pub fn save_connector(&self, k: &crate::mcp::Connector) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute("INSERT INTO connectors(id,data) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET data=?2", params![k.id, serde_json::to_string(k)?])?;
        Ok(())
    }
    pub fn delete_connector(&self, id: &str) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute("DELETE FROM connectors WHERE id=?1", params![id])?;
        Ok(())
    }

    pub fn setting(&self, key: &str) -> Option<String> {
        self.0.lock().unwrap().query_row("SELECT value FROM settings WHERE key=?1", params![key], |r| r.get(0)).ok()
    }
    pub fn set_setting(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, value])?;
        Ok(())
    }
    pub fn delete_setting(&self, key: &str) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute("DELETE FROM settings WHERE key=?1", params![key])?;
        Ok(())
    }

    /// `workspace` is the resolved folder for this agent (the caller picks the default).
    pub fn create_agent(&self, name: &str, instructions: &str, backend: &str, command: &str, workspace: &str) -> anyhow::Result<Agent> {
        let a = Agent {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            instructions: instructions.into(),
            backend: backend.into(),
            command: command.into(),
            model: String::new(),
            access: "full".into(),
            avatar: String::new(),
            browser: false,
            workspace: workspace.into(),
            session_id: String::new(),
            fallbacks: vec![],
            fallback_ask: false,
            connectors: vec![],
            skills: vec![],
        };
        self.0.lock().unwrap().execute(
            "INSERT INTO agents(id,name,instructions,backend,command,workspace,session_id) VALUES(?1,?2,?3,?4,?5,?6,'')",
            params![a.id, a.name, a.instructions, a.backend, a.command, a.workspace],
        )?;
        Ok(a)
    }

    /// Replace an agent's editable settings. A new backend/command/model/workspace starts a
    /// fresh provider session, so the stored session id is cleared.
    pub fn update_agent(&self, a: &Agent) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute(
            "UPDATE agents SET name=?2,instructions=?3,backend=?4,command=?5,workspace=?6,model=?7,session_id=?8,access=?9,avatar=?10,browser=?11,fallbacks=?12,fallback_ask=?13,connectors=?14,skills=?15 WHERE id=?1",
            params![a.id, a.name, a.instructions, a.backend, a.command, a.workspace, a.model, a.session_id, a.access, a.avatar, if a.browser { "1" } else { "" }, serde_json::to_string(&a.fallbacks).unwrap_or_else(|_| "[]".into()), if a.fallback_ask { "1" } else { "" }, serde_json::to_string(&a.connectors).unwrap_or_else(|_| "[]".into()), serde_json::to_string(&a.skills).unwrap_or_else(|_| "[]".into())],
        )?;
        Ok(())
    }

    /// Remove an agent with its messages and event log. The audit chain is append-only and is kept.
    pub fn delete_agent(&self, id: &str) -> anyhow::Result<()> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM messages WHERE agent_id=?1", params![id])?;
        tx.execute("DELETE FROM events WHERE agent_id=?1", params![id])?;
        tx.execute("DELETE FROM tasks WHERE agent_id=?1", params![id])?;
        tx.execute("DELETE FROM runs WHERE agent_id=?1", params![id])?;
        tx.execute("DELETE FROM memories WHERE agent_id=?1", params![id])?;
        tx.execute("DELETE FROM agents WHERE id=?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    /// Persist one audit entry. The table rejects updates and deletes (see the triggers above).
    pub fn audit_append(&self, e: &kochukunj_audit::Entry) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO audit(seq,ts,kind,data,prev,hash) VALUES(?1,?2,?3,?4,?5,?6)",
            params![e.seq as i64, e.ts, e.kind, e.data, e.prev, e.hash],
        )?;
        Ok(())
    }

    /// The whole audit chain in order.
    pub fn audit_load(&self) -> anyhow::Result<Vec<kochukunj_audit::Entry>> {
        let c = self.0.lock().unwrap();
        let mut s = c.prepare("SELECT seq,ts,kind,data,prev,hash FROM audit ORDER BY seq")?;
        let rows = s.query_map([], |r| Ok(kochukunj_audit::Entry {
            seq: r.get::<_, i64>(0)? as u64, ts: r.get(1)?, kind: r.get(2)?, data: r.get(3)?, prev: r.get(4)?, hash: r.get(5)?,
        }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Append to the per-agent event log (tool use, permissions). Messages live in `messages`.
    pub fn log_event(&self, agent_id: &str, kind: &str, data: &serde_json::Value) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO events(agent_id,ts,kind,data) VALUES(?1,?2,?3,?4)",
            params![agent_id, now(), kind, data.to_string()],
        )?;
        Ok(())
    }

    /// Last `limit` log rows, oldest first.
    pub fn events(&self, agent_id: &str, limit: usize) -> anyhow::Result<Vec<crate::StoredEvent>> {
        let c = self.0.lock().unwrap();
        let mut s = c.prepare(
            "SELECT id,agent_id,ts,kind,data FROM (SELECT * FROM events WHERE agent_id=?1 ORDER BY id DESC LIMIT ?2) ORDER BY id ASC",
        )?;
        let rows = s.query_map(params![agent_id, limit as i64], |r| {
            let data: String = r.get(4)?;
            Ok(crate::StoredEvent { id: r.get(0)?, agent_id: r.get(1)?, ts: r.get(2)?, kind: r.get(3)?,
                data: serde_json::from_str(&data).unwrap_or(serde_json::Value::Null) })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_session_id(&self, id: &str, session_id: &str) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute("UPDATE agents SET session_id=?2 WHERE id=?1", params![id, session_id])?;
        Ok(())
    }

    pub fn agents(&self) -> anyhow::Result<Vec<Agent>> {
        let c = self.0.lock().unwrap();
        let mut s = c.prepare("SELECT id,name,instructions,backend,command,workspace,session_id,model,access,avatar,browser,fallbacks,fallback_ask,connectors,skills FROM agents ORDER BY name")?;
        let rows = s.query_map([], |r| {
            Ok(Agent { id: r.get(0)?, name: r.get(1)?, instructions: r.get(2)?, backend: r.get(3)?, command: r.get(4)?, workspace: r.get(5)?, session_id: r.get(6)?, model: r.get(7)?, access: r.get(8)?, avatar: r.get(9)?, browser: r.get::<_, String>(10)? == "1", fallbacks: serde_json::from_str(&r.get::<_, String>(11)?).unwrap_or_default(), fallback_ask: r.get::<_, String>(12)? == "1", connectors: serde_json::from_str(&r.get::<_, String>(13)?).unwrap_or_default(), skills: serde_json::from_str(&r.get::<_, String>(14)?).unwrap_or_default() })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn agent(&self, id: &str) -> anyhow::Result<Option<Agent>> {
        Ok(self.agents()?.into_iter().find(|a| a.id == id))
    }

    pub fn add_message(&self, agent_id: &str, role: &str, text: &str) -> anyhow::Result<Message> { self.add_message_by(agent_id, role, text, "") }
    /// A message with an author: in a group chat, the agent that wrote it.
    pub fn add_message_by(&self, agent_id: &str, role: &str, text: &str, author: &str) -> anyhow::Result<Message> {
        let m = Message {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.into(),
            role: role.into(),
            text: text.into(),
            ts: now(),
            author: author.into(),
        };
        self.0.lock().unwrap().execute(
            "INSERT INTO messages(id,agent_id,role,text,ts,author) VALUES(?1,?2,?3,?4,?5,?6)",
            params![m.id, m.agent_id, m.role, m.text, m.ts, m.author],
        )?;
        Ok(m)
    }

    /// Messages from every chat that contain `q`, newest first, with the agent's name.
    pub fn search(&self, q: &str, limit: usize) -> anyhow::Result<Vec<(Message, String)>> {
        let like = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let c = self.0.lock().unwrap();
        let mut s = c.prepare(
            "SELECT m.id,m.agent_id,m.role,m.text,m.ts,a.name FROM messages m JOIN agents a ON a.id=m.agent_id
             WHERE m.role IN ('user','assistant') AND m.text LIKE ?1 ESCAPE '\\' ORDER BY m.ts DESC LIMIT ?2")?;
        let rows = s.query_map(params![like, limit as i64], |r| Ok((Message { id: r.get(0)?, agent_id: r.get(1)?, role: r.get(2)?, text: r.get(3)?, ts: r.get(4)?, author: String::new() }, r.get::<_, String>(5)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Delete a user message and everything after it (and the tool log from that moment). Returns the deleted message.
    /// Errors, deleting nothing, for any other role.
    pub fn delete_messages_from(&self, agent_id: &str, message_id: &str) -> anyhow::Result<Option<Message>> {
        let c = self.0.lock().unwrap();
        let m = c.query_row("SELECT id,agent_id,role,text,ts FROM messages WHERE id=?1 AND agent_id=?2", params![message_id, agent_id],
            |r| Ok(Message { id: r.get(0)?, agent_id: r.get(1)?, role: r.get(2)?, text: r.get(3)?, ts: r.get(4)?, author: String::new() })).ok();
        let Some(m) = m else { return Ok(None) };
        if m.role != "user" { anyhow::bail!("only your own messages can be edited"); } // nothing is deleted
        c.execute("DELETE FROM messages WHERE agent_id=?1 AND ts>=?2", params![agent_id, m.ts])?;
        c.execute("DELETE FROM events WHERE agent_id=?1 AND ts>=?2", params![agent_id, m.ts])?;
        Ok(Some(m))
    }

    /// The newest message worth previewing in a chat list: not the small event lines ("remembered: …", "asked @X").
    pub fn last_preview(&self, agent_id: &str) -> Option<Message> {
        self.0.lock().unwrap().query_row(
            "SELECT id,agent_id,role,text,ts,author FROM messages WHERE agent_id=?1 AND role<>'event' ORDER BY ts DESC, rowid DESC LIMIT 1", params![agent_id],
            |r| Ok(Message { id: r.get(0)?, agent_id: r.get(1)?, role: r.get(2)?, text: r.get(3)?, ts: r.get(4)?, author: r.get(5)? })).ok()
    }

    /// Last `limit` messages, oldest first.
    pub fn messages(&self, agent_id: &str, limit: usize) -> anyhow::Result<Vec<Message>> {
        let c = self.0.lock().unwrap();
        let mut s = c.prepare(
            "SELECT id,agent_id,role,text,ts,author FROM (
               SELECT *, rowid AS rid FROM messages WHERE agent_id=?1 ORDER BY ts DESC, rowid DESC LIMIT ?2
             ) ORDER BY ts ASC, rid ASC",
        )?;
        let rows = s.query_map(params![agent_id, limit as i64], |r| {
            Ok(Message { id: r.get(0)?, agent_id: r.get(1)?, role: r.get(2)?, text: r.get(3)?, ts: r.get(4)?, author: r.get(5)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ---- memory ----
    /// An agent's memories, oldest first.
    pub fn memories(&self, agent_id: &str) -> Vec<Memory> {
        let c = self.0.lock().unwrap();
        let Ok(mut s) = c.prepare("SELECT id,agent_id,text,by_agent,created,updated FROM memories WHERE agent_id=?1 ORDER BY created, rowid") else { return vec![] };
        s.query_map(params![agent_id], memory_row).map(|i| i.flatten().collect()).unwrap_or_default()
    }
    pub fn memory(&self, id: &str) -> Option<Memory> {
        self.0.lock().unwrap().query_row("SELECT id,agent_id,text,by_agent,created,updated FROM memories WHERE id=?1", params![id], memory_row).ok()
    }
    pub fn save_memory(&self, m: &Memory) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO memories(id,agent_id,text,by_agent,created,updated) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(id) DO UPDATE SET text=?3, updated=?6",
            params![m.id, m.agent_id, m.text, m.by_agent as i64, m.created, m.updated])?;
        Ok(())
    }
    pub fn delete_memory(&self, id: &str) -> anyhow::Result<()> { self.0.lock().unwrap().execute("DELETE FROM memories WHERE id=?1", params![id])?; Ok(()) }
    pub fn clear_memories(&self, agent_id: &str) -> anyhow::Result<()> { self.0.lock().unwrap().execute("DELETE FROM memories WHERE agent_id=?1", params![agent_id])?; Ok(()) }

    // ---- group chats ----
    pub fn teams(&self) -> Vec<Team> {
        let c = self.0.lock().unwrap();
        let Ok(mut s) = c.prepare("SELECT id,name,members,lead,created FROM teams ORDER BY name") else { return vec![] };
        s.query_map([], |r| Ok(Team { id: r.get(0)?, name: r.get(1)?, members: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(), lead: r.get(3)?, created: r.get(4)? }))
            .map(|i| i.flatten().collect()).unwrap_or_default()
    }
    pub fn team(&self, id: &str) -> Option<Team> {
        self.0.lock().unwrap().query_row("SELECT id,name,members,lead,created FROM teams WHERE id=?1", params![id],
            |r| Ok(Team { id: r.get(0)?, name: r.get(1)?, members: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(), lead: r.get(3)?, created: r.get(4)? })).ok()
    }
    pub fn save_team(&self, t: &Team) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO teams(id,name,members,lead,created) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET name=?2, members=?3, lead=?4",
            params![t.id, t.name, serde_json::to_string(&t.members)?, t.lead, t.created])?;
        Ok(())
    }
    pub fn delete_team(&self, id: &str) -> anyhow::Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("DELETE FROM teams WHERE id=?1", params![id])?;
        c.execute("DELETE FROM messages WHERE agent_id=?1", params![id])?;
        Ok(())
    }

    // ---- pages ----
    pub fn pages(&self, agent_id: Option<&str>) -> Vec<Page> {
        let c = self.0.lock().unwrap();
        let Ok(mut s) = c.prepare("SELECT id,agent_id,title,kind,'',created,updated FROM pages WHERE ?1 IS NULL OR agent_id=?1 ORDER BY updated DESC") else { return vec![] };
        s.query_map(params![agent_id], page_row).map(|i| i.flatten().collect()).unwrap_or_default()
    }
    pub fn page(&self, id: &str) -> Option<Page> {
        self.0.lock().unwrap().query_row("SELECT id,agent_id,title,kind,content,created,updated FROM pages WHERE id=?1", params![id], page_row).ok()
    }
    pub fn save_page(&self, p: &Page) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO pages(id,agent_id,title,kind,content,created,updated) VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(id) DO UPDATE SET title=?3, kind=?4, content=?5, updated=?7",
            params![p.id, p.agent_id, p.title, p.kind, p.content, p.created, p.updated])?;
        Ok(())
    }
    pub fn delete_page(&self, id: &str) -> anyhow::Result<()> { self.0.lock().unwrap().execute("DELETE FROM pages WHERE id=?1", params![id])?; Ok(()) }
}
