//! SQLite is the single source of truth for agents and conversations.
use crate::{Agent, Message};
use rusqlite::{params, Connection};
use std::sync::Mutex;

pub struct Store(Mutex<Connection>);

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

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
             CREATE TRIGGER IF NOT EXISTS audit_no_update BEFORE UPDATE ON audit BEGIN SELECT RAISE(ABORT, 'audit log is append-only'); END;
             CREATE TRIGGER IF NOT EXISTS audit_no_delete BEFORE DELETE ON audit BEGIN SELECT RAISE(ABORT, 'audit log is append-only'); END;",
        )?;
        // Append-only column migrations (SQLite has no ADD COLUMN IF NOT EXISTS).
        let have: Vec<String> = c
            .prepare("PRAGMA table_info(agents)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        for (col, def) in [("backend", "'default'"), ("command", "''"), ("workspace", "''"), ("session_id", "''"), ("model", "''"), ("access", "'full'"), ("avatar", "''"), ("browser", "''"), ("fallbacks", "'[]'"), ("fallback_ask", "''")] {
            if !have.iter().any(|h| h == col) {
                c.execute(&format!("ALTER TABLE agents ADD COLUMN {col} TEXT NOT NULL DEFAULT {def}"), [])?;
            }
        }
        // The `claude -p` backend was removed: those agents move to the Claude Code (ACP) backend and start a fresh session.
        c.execute("UPDATE agents SET backend='claude-code', session_id='' WHERE backend='claude-cli'", [])?;
        // The per-provider API backends became one `openai-compat` backend; the provider moved to `command`.
        c.execute("UPDATE agents SET command=backend, backend='openai-compat' WHERE backend IN ('openai','gemini','openrouter','groq','mistral','deepseek','xai','together','ollama','lmstudio','custom')", [])?;
        Ok(Self(Mutex::new(c)))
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
            "UPDATE agents SET name=?2,instructions=?3,backend=?4,command=?5,workspace=?6,model=?7,session_id=?8,access=?9,avatar=?10,browser=?11,fallbacks=?12,fallback_ask=?13 WHERE id=?1",
            params![a.id, a.name, a.instructions, a.backend, a.command, a.workspace, a.model, a.session_id, a.access, a.avatar, if a.browser { "1" } else { "" }, serde_json::to_string(&a.fallbacks).unwrap_or_else(|_| "[]".into()), if a.fallback_ask { "1" } else { "" }],
        )?;
        Ok(())
    }

    /// Remove an agent with its messages and event log. The audit chain is append-only and is kept.
    pub fn delete_agent(&self, id: &str) -> anyhow::Result<()> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM messages WHERE agent_id=?1", params![id])?;
        tx.execute("DELETE FROM events WHERE agent_id=?1", params![id])?;
        tx.execute("DELETE FROM agents WHERE id=?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    /// Persist one audit entry. The table rejects updates and deletes (see the triggers above).
    pub fn audit_append(&self, e: &ente_audit::Entry) -> anyhow::Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO audit(seq,ts,kind,data,prev,hash) VALUES(?1,?2,?3,?4,?5,?6)",
            params![e.seq as i64, e.ts, e.kind, e.data, e.prev, e.hash],
        )?;
        Ok(())
    }

    /// The whole audit chain in order.
    pub fn audit_load(&self) -> anyhow::Result<Vec<ente_audit::Entry>> {
        let c = self.0.lock().unwrap();
        let mut s = c.prepare("SELECT seq,ts,kind,data,prev,hash FROM audit ORDER BY seq")?;
        let rows = s.query_map([], |r| Ok(ente_audit::Entry {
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
        let mut s = c.prepare("SELECT id,name,instructions,backend,command,workspace,session_id,model,access,avatar,browser,fallbacks,fallback_ask FROM agents ORDER BY name")?;
        let rows = s.query_map([], |r| {
            Ok(Agent { id: r.get(0)?, name: r.get(1)?, instructions: r.get(2)?, backend: r.get(3)?, command: r.get(4)?, workspace: r.get(5)?, session_id: r.get(6)?, model: r.get(7)?, access: r.get(8)?, avatar: r.get(9)?, browser: r.get::<_, String>(10)? == "1", fallbacks: serde_json::from_str(&r.get::<_, String>(11)?).unwrap_or_default(), fallback_ask: r.get::<_, String>(12)? == "1" })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn agent(&self, id: &str) -> anyhow::Result<Option<Agent>> {
        Ok(self.agents()?.into_iter().find(|a| a.id == id))
    }

    pub fn add_message(&self, agent_id: &str, role: &str, text: &str) -> anyhow::Result<Message> {
        let m = Message {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.into(),
            role: role.into(),
            text: text.into(),
            ts: now(),
        };
        self.0.lock().unwrap().execute(
            "INSERT INTO messages(id,agent_id,role,text,ts) VALUES(?1,?2,?3,?4,?5)",
            params![m.id, m.agent_id, m.role, m.text, m.ts],
        )?;
        Ok(m)
    }

    /// Last `limit` messages, oldest first.
    pub fn messages(&self, agent_id: &str, limit: usize) -> anyhow::Result<Vec<Message>> {
        let c = self.0.lock().unwrap();
        let mut s = c.prepare(
            "SELECT id,agent_id,role,text,ts FROM (
               SELECT * FROM messages WHERE agent_id=?1 ORDER BY ts DESC LIMIT ?2
             ) ORDER BY ts ASC",
        )?;
        let rows = s.query_map(params![agent_id, limit as i64], |r| {
            Ok(Message { id: r.get(0)?, agent_id: r.get(1)?, role: r.get(2)?, text: r.get(3)?, ts: r.get(4)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
