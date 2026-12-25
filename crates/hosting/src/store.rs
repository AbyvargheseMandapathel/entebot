//! The servers people rent, in SQLite. One row per server until it is deleted.
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Params, Row, params};
use std::sync::Mutex;

/// What the subscription allows. `Awaiting`: not paid yet. `Suspended`: stopped, data kept for a while.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing { Awaiting, Active, PastDue, Suspended }
impl Billing {
    pub fn as_str(self) -> &'static str { match self { Self::Awaiting => "awaiting", Self::Active => "active", Self::PastDue => "past_due", Self::Suspended => "suspended" } }
    fn parse(s: &str) -> Self { match s { "active" => Self::Active, "past_due" => Self::PastDue, "suspended" => Self::Suspended, _ => Self::Awaiting } }
    /// Whether the server may run. A late payment gets the time Stripe takes to retry the card.
    pub fn may_run(self) -> bool { matches!(self, Self::Active | Self::PastDue) }
}

#[derive(Clone, Debug)]
pub struct Server {
    pub id: String, pub account_id: String, pub email: String, pub name: String, pub plan: String,
    /// Chosen by the account service with the first claim. `claimed`: the container has signed in with it.
    pub host_id: String, pub claimed: bool,
    pub billing: Billing, pub customer: String, pub subscription: String, pub sub_status: String, pub checkout: String,
    /// Seconds since the epoch; 0 means never / not set. `ends_at`: the customer cancelled, paid until then.
    pub ends_at: i64, pub suspended_at: i64, pub synced_at: i64, pub created: i64,
    /// Whether the container should be running. `state` is what we last saw, for display.
    pub awake: bool, pub state: String, pub error: String,
    pub started_at: i64, pub last_active: i64,
    /// Next scheduled task inside the server, in seconds.
    pub next_run: i64,
    pub applied_plan: String, pub fails: i64, pub retry_at: i64, pub deleting: bool,
    /// When the last good backup was made, and whether the server may have changed since.
    pub backed_up: i64, pub dirty: bool,
    /// The backup being put back, and whether replacing the data has begun.
    pub restore: String, pub replacing: bool,
}

const COLS: &str = "id,account_id,email,name,plan,host_id,claimed,billing,customer,subscription,sub_status,checkout,ends_at,suspended_at,synced_at,created,awake,state,error,started_at,last_active,next_run,applied_plan,fails,retry_at,deleting,backed_up,dirty,restore,replacing";
/// Columns that came later, for a list of servers made before them.
const LATER: [(&str, &str); 4] = [("backed_up", "INTEGER NOT NULL DEFAULT 0"), ("dirty", "INTEGER NOT NULL DEFAULT 1"), ("restore", "TEXT NOT NULL DEFAULT ''"), ("replacing", "INTEGER NOT NULL DEFAULT 0")];

fn row(r: &Row) -> rusqlite::Result<Server> {
    Ok(Server {
        id: r.get(0)?, account_id: r.get(1)?, email: r.get(2)?, name: r.get(3)?, plan: r.get(4)?, host_id: r.get(5)?, claimed: r.get(6)?,
        billing: Billing::parse(&r.get::<_, String>(7)?), customer: r.get(8)?, subscription: r.get(9)?, sub_status: r.get(10)?, checkout: r.get(11)?,
        ends_at: r.get(12)?, suspended_at: r.get(13)?, synced_at: r.get(14)?, created: r.get(15)?, awake: r.get(16)?, state: r.get(17)?, error: r.get(18)?,
        started_at: r.get(19)?, last_active: r.get(20)?, next_run: r.get(21)?, applied_plan: r.get(22)?, fails: r.get(23)?, retry_at: r.get(24)?, deleting: r.get(25)?,
        backed_up: r.get(26)?, dirty: r.get(27)?, restore: r.get(28)?, replacing: r.get(29)?,
    })
}

pub struct Store(Mutex<Connection>);

impl Store {
    pub fn open(path: &str) -> Result<Self> {
        let db = if path == ":memory:" { Connection::open_in_memory()? } else { Connection::open(path)? };
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS servers(
            id TEXT PRIMARY KEY, account_id TEXT NOT NULL, email TEXT NOT NULL, name TEXT NOT NULL, plan TEXT NOT NULL,
            host_id TEXT NOT NULL DEFAULT '', claimed INTEGER NOT NULL DEFAULT 0, billing TEXT NOT NULL DEFAULT 'awaiting',
            customer TEXT NOT NULL DEFAULT '', subscription TEXT NOT NULL DEFAULT '', sub_status TEXT NOT NULL DEFAULT '', checkout TEXT NOT NULL DEFAULT '',
            ends_at INTEGER NOT NULL DEFAULT 0, suspended_at INTEGER NOT NULL DEFAULT 0, synced_at INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL,
            awake INTEGER NOT NULL DEFAULT 0, state TEXT NOT NULL DEFAULT 'new', error TEXT NOT NULL DEFAULT '',
            started_at INTEGER NOT NULL DEFAULT 0, last_active INTEGER NOT NULL DEFAULT 0, next_run INTEGER NOT NULL DEFAULT 0,
            applied_plan TEXT NOT NULL DEFAULT '', fails INTEGER NOT NULL DEFAULT 0, retry_at INTEGER NOT NULL DEFAULT 0, deleting INTEGER NOT NULL DEFAULT 0);
            CREATE INDEX IF NOT EXISTS servers_account ON servers(account_id);
            CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS erased(id TEXT PRIMARY KEY);")?;
        let have: Vec<String> = db.prepare("SELECT name FROM pragma_table_info('servers')")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for (c, kind) in LATER { if !have.iter().any(|h| h == c) { db.execute_batch(&format!("ALTER TABLE servers ADD COLUMN {c} {kind}"))?; } }
        db.busy_timeout(std::time::Duration::from_secs(5))?; // the operator's commands use it beside the service
        Ok(Store(Mutex::new(db)))
    }
    pub fn add(&self, id: &str, account: &str, email: &str, name: &str, plan: &str, now: i64) -> Result<()> {
        self.exec("INSERT INTO servers(id,account_id,email,name,plan,created) VALUES(?1,?2,?3,?4,?5,?6)", params![id, account, email, name, plan, now])?;
        Ok(())
    }
    /// Runs one statement; the number of rows says whether a conditional update applied.
    pub fn exec(&self, sql: &str, p: impl Params) -> Result<usize> { Ok(self.0.lock().unwrap().execute(sql, p)?) }
    fn one(&self, cond: &str, v: &str) -> Result<Option<Server>> {
        Ok(self.0.lock().unwrap().query_row(&format!("SELECT {COLS} FROM servers WHERE {cond}"), [v], row).optional()?)
    }
    pub fn get(&self, id: &str) -> Result<Option<Server>> { self.one("id=?1", id) }
    pub fn by_host(&self, host: &str) -> Result<Option<Server>> { if host.is_empty() { return Ok(None); } self.one("host_id=?1", host) }
    pub fn all(&self) -> Result<Vec<Server>> {
        let db = self.0.lock().unwrap();
        let mut st = db.prepare(&format!("SELECT {COLS} FROM servers ORDER BY created, id"))?;
        Ok(st.query_map([], row)?.collect::<Result<_, _>>()?)
    }
    /// A small value by name; empty when it was never set.
    pub fn meta(&self, k: &str) -> Result<String> { Ok(self.0.lock().unwrap().query_row("SELECT v FROM meta WHERE k=?1", [k], |r| r.get(0)).optional()?.unwrap_or_default()) }
    pub fn set_meta(&self, k: &str, v: &str) -> Result<()> { self.exec("INSERT INTO meta(k,v) VALUES(?1,?2) ON CONFLICT(k) DO UPDATE SET v=?2", [k, v])?; Ok(()) }
    /// Deleted servers whose backups are still there.
    pub fn erased(&self) -> Result<Vec<String>> { Ok(self.0.lock().unwrap().prepare("SELECT id FROM erased")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?) }
    /// The whole database as a file's content.
    pub fn copy(&self) -> Result<Vec<u8>> {
        let path = std::env::temp_dir().join(format!("kochukunj-{}.db", crate::new_id()));
        let r = self.exec("VACUUM INTO ?1", [path.to_str().unwrap_or_default()]).and_then(|_| Ok(std::fs::read(&path)?));
        let _ = std::fs::remove_file(&path);
        r
    }
    /// Copy the servers of another database (opened with `open` before) into this one, all or none.
    pub fn take_over(&self, path: &str) -> Result<()> {
        let mut db = self.0.lock().unwrap();
        db.execute("ATTACH ?1 AS old", [path])?;
        let r = (|| {
            let tx = db.transaction()?;
            tx.execute(&format!("INSERT INTO servers({COLS}) SELECT {COLS} FROM old.servers"), [])?;
            tx.execute("INSERT OR IGNORE INTO erased SELECT id FROM old.erased", [])?;
            tx.commit()
        })();
        db.execute("DETACH old", [])?;
        Ok(r?)
    }
    pub fn of_account(&self, account: &str) -> Result<Vec<Server>> { Ok(self.all()?.into_iter().filter(|s| s.account_id == account).collect()) }
}
