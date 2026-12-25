//! Nightly copies of every server's data, kept away from this machine. `Backups` is what the service needs; `Restic`
//! does it with restic (https://restic.net) in a container: encrypted here, and only what changed is sent.
//!
//! A server's data is copied twice. First while it runs, which may take long and gives a copy that can be torn. Then
//! again while it is paused, which takes seconds because little has changed. Only the second kind is ever restored: its
//! databases look as they would after a power cut, which SQLite repairs when it opens them.
use crate::{Hosting, Plan, docker::{Docker, Fut, QUICK, Seen, docker, name, run_docker, v}, new_id, now, store::Store};
use anyhow::{Context, Result, bail};
use rusqlite::params;
use std::{sync::Arc, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { /// Copied while the server ran. Never restored.
    Warm, /// A nightly copy.
    Whole, /// What was there before a restore replaced it.
    BeforeRestore }
impl Kind { fn tag(self) -> &'static str { match self { Self::Warm => "warm", Self::Whole => "whole", Self::BeforeRestore => "before-restore" } } }

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Snapshot {
    pub id: String, pub time: String,
    /// The server's id, or `hosting` for the list of servers.
    #[serde(rename = "hostname")] pub server: String,
    #[serde(default)] pub tags: Vec<String>,
}
impl Snapshot {
    pub fn is(&self, k: Kind) -> bool { self.tags.iter().any(|t| t == k.tag()) }
    pub fn short(&self) -> &str { self.id.get(..8).unwrap_or(&self.id) }
}

pub trait Backups: Send + Sync {
    /// Make the place for backups. Only when the operator asks: a wrong address must not look like an empty start.
    fn init(&self) -> Fut<'_, ()>;
    /// Copy a server's data. False: it has none.
    fn save<'a>(&'a self, id: &'a str, plan: &'a Plan, kind: Kind) -> Fut<'a, bool>;
    /// Every copy, oldest first.
    fn list(&self) -> Fut<'_, Vec<Snapshot>>;
    /// Make the server's data exactly what it was. Its container must be gone. Repeating it finishes one that failed.
    fn restore<'a>(&'a self, id: &'a str, plan: &'a Plan, snapshot: &'a str) -> Fut<'a, ()>;
    /// The list of servers itself, as a SQLite file.
    fn save_db(&self, file: Vec<u8>) -> Fut<'_, ()>;
    fn load_db<'a>(&'a self, snapshot: &'a str) -> Fut<'a, Vec<u8>>;
    /// Drop old copies, and every copy of the servers in `erase`.
    fn tidy<'a>(&'a self, erase: &'a [String]) -> Fut<'a, ()>;
    /// End what an earlier run of this service left behind.
    fn clean(&self) -> Fut<'_, ()>;
}

/// The settings restic reads from its environment. Values never appear on a command line.
pub const ENV: [&str; 5] = ["RESTIC_REPOSITORY", "RESTIC_PASSWORD", "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY", "AWS_DEFAULT_REGION"];
const DB: &str = "hosting";
const LABEL: &str = "kochukunj.backup=1";
const MAX_REPLY: u64 = 64 << 20;
const HOUR: Duration = Duration::from_secs(3600);

pub struct Restic { pub docker: Docker, pub image: String, /// Pairs from `ENV`.
    pub env: Vec<(String, String)> }

impl Restic {
    /// `on`: a volume to work on, and whether it may be changed.
    fn args(&self, cname: &str, on: Option<(&str, bool)>, stdin: bool, restic: &[&str]) -> Vec<String> {
        let mut a = v(&["run", "--rm", "--name", cname, "--label", LABEL, "--cpu-shares", "256", "--security-opt", "no-new-privileges", "--cap-drop", "ALL",
            "--read-only", "--tmpfs", "/tmp", "--volume", "kochukunj-backup-cache:/cache", "--env", "RESTIC_CACHE_DIR=/cache"]);
        for (k, _) in &self.env { a.extend(v(&["--env", k])); }
        if stdin { a.push("--interactive".into()); }
        if let Some((n, write)) = on {
            // Root without rights cannot read other users' files, so it gets back exactly the rights this needs.
            for c in if write { &["DAC_OVERRIDE", "CHOWN", "FOWNER"][..] } else { &["DAC_READ_SEARCH"][..] } { a.extend(v(&["--cap-add", c])); }
            a.extend(v(&["--volume", &format!("{n}-data:/data{}", if write { "" } else { ":ro" })]));
        }
        a.push(self.image.clone());
        a.extend(v(restic));
        a
    }

    /// Runs restic. `ok`: exit codes that count as success.
    async fn go(&self, id: Option<&str>, on: Option<(&str, bool)>, input: Option<&[u8]>, limit: Duration, ok: &[i32], restic: &[&str]) -> Result<Vec<u8>> {
        // One container per server, so that a new run ends one that was left behind.
        let cname = format!("kkb-{}", id.map(String::from).unwrap_or_else(new_id));
        if id.is_some() { remove(&cname).await?; }
        let env: Vec<(&str, &str)> = self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let what = restic.first().copied().unwrap_or_default();
        match run_docker(&self.args(&cname, on, input.is_some(), restic), &env, input, limit, MAX_REPLY).await {
            Ok((code, out, _)) if ok.contains(&code) => Ok(out),
            Ok((code, _, err)) => bail!("restic {what} ended with {code}: {}", String::from_utf8_lossy(&err).trim()),
            // Ending the docker command does not end the container.
            Err(e) => { let _ = remove(&cname).await; Err(e.context(format!("restic {what}"))) }
        }
    }
}

async fn remove(cname: &str) -> Result<()> {
    if !docker(&v(&["ps", "--all", "--quiet", "--filter", &format!("name=^/{cname}$")]), &[], None, QUICK).await?.is_empty() {
        docker(&v(&["rm", "--force", cname]), &[], None, Duration::from_secs(60)).await?;
    }
    Ok(())
}

impl Backups for Restic {
    fn init(&self) -> Fut<'_, ()> { Box::pin(async move { self.go(None, None, None, QUICK * 6, &[0], &["init"]).await.map(|_| ()) }) }

    fn save<'a>(&'a self, id: &'a str, plan: &'a Plan, kind: Kind) -> Fut<'a, bool> { Box::pin(async move {
        let n = name(id)?;
        if !self.docker.has_volume(&n).await? { return Ok(false); }
        // A file larger than the plan's disk has holes. Reading it could take forever.
        let largest = format!("{}G", plan.disk_gb);
        // The server waits during the last copy, so that one gets less time. Exit code 3: a file changed or vanished.
        let (limit, ok, lock) = if kind == Kind::Warm { (HOUR * 2, &[0, 3][..], "5m") } else { (HOUR / 6, &[0][..], "1m") };
        self.go(Some(id), Some((&n, false)), None, limit, ok, &["backup", "/data", "--quiet", "--no-scan", "--host", id, "--tag", kind.tag(), "--retry-lock", lock,
            "--exclude-larger-than", &largest, "--exclude", "/data/home/.cache", "--exclude", "/data/home/.npm/_cacache"]).await?;
        Ok(true)
    }) }

    fn list(&self) -> Fut<'_, Vec<Snapshot>> { Box::pin(async move {
        let mut l: Vec<Snapshot> = serde_json::from_slice(&self.go(None, None, None, QUICK * 6, &[0], &["snapshots", "--json", "--no-lock"]).await?).context("restic gave an unreadable list")?;
        l.sort_by(|a, b| a.time.cmp(&b.time)); // restic lists by time already; all times come from this machine
        Ok(l)
    }) }

    fn restore<'a>(&'a self, id: &'a str, plan: &'a Plan, snapshot: &'a str) -> Fut<'a, ()> { Box::pin(async move {
        let n = name(id)?;
        self.docker.make_volume(&n, plan).await?;
        self.go(Some(id), Some((&n, true)), None, HOUR * 4, &[0], &["restore", &format!("{snapshot}:/data"), "--target", "/data", "--delete", "--quiet", "--retry-lock", "5m"]).await?;
        Ok(())
    }) }

    fn save_db(&self, file: Vec<u8>) -> Fut<'_, ()> { Box::pin(async move {
        self.go(None, None, Some(&file), HOUR / 6, &[0], &["backup", "--stdin", "--stdin-filename", "hosting.db", "--quiet", "--host", DB, "--tag", Kind::Whole.tag(), "--retry-lock", "5m"]).await?;
        Ok(())
    }) }
    fn load_db<'a>(&'a self, snapshot: &'a str) -> Fut<'a, Vec<u8>> { Box::pin(async move { self.go(None, None, None, HOUR / 6, &[0], &["dump", snapshot, "/hosting.db", "--no-lock"]).await }) }

    fn tidy<'a>(&'a self, erase: &'a [String]) -> Fut<'a, ()> { Box::pin(async move {
        let t = HOUR / 6;
        self.go(None, None, None, t, &[0], &["unlock"]).await?; // only locks of runs that are over
        let gone: Vec<String> = self.list().await?.into_iter().filter(|s| erase.contains(&s.server)).map(|s| s.id).collect();
        for ids in gone.chunks(100) {
            let mut a = vec!["forget", "--quiet", "--retry-lock", "5m"];
            a.extend(ids.iter().map(String::as_str));
            self.go(None, None, None, t, &[0], &a).await?;
        }
        for (tag, keep) in [(Kind::Whole, &["--keep-daily", "7", "--keep-weekly", "4"][..]), (Kind::Warm, &["--keep-last", "1"]), (Kind::BeforeRestore, &["--keep-within", "7d"])] {
            let mut a = vec!["forget", "--quiet", "--retry-lock", "5m", "--group-by", "host", "--tag", tag.tag()];
            a.extend(keep);
            self.go(None, None, None, t, &[0], &a).await?;
        }
        self.go(None, None, None, HOUR * 2, &[0], &["prune", "--quiet", "--retry-lock", "5m"]).await?;
        Ok(())
    }) }

    fn clean(&self) -> Fut<'_, ()> { Box::pin(async move {
        for c in docker(&v(&["ps", "--all", "--quiet", "--filter", &format!("label={LABEL}")]), &[], None, QUICK).await?.lines() {
            docker(&v(&["rm", "--force", c]), &[], None, Duration::from_secs(60)).await?;
        }
        Ok(())
    }) }
}

/// When the last nightly backup was due.
fn due(t: i64, hour: i64) -> i64 { (t - hour * 3600).div_euclid(86400) * 86400 + hour * 3600 }

/// Keys in the store's `meta` table.
pub const ASKED: &str = "backup_asked";
pub const RESULT: &str = "backup_result";
const DONE: &str = "backup_done";
const RETRY: &str = "backup_retry";

impl Hosting {
    fn backups(&self) -> Result<&Arc<dyn Backups>> { self.backups.as_ref().context("backups are off (set KOCHUKUNJ_BACKUP_REPOSITORY and KOCHUKUNJ_BACKUP_PASSWORD)") }

    /// Back up every night, forever. Call it before any server is started.
    pub async fn run_backups(self: Arc<Self>, every: Duration) {
        let mut t = tokio::time::interval(every);
        loop {
            t.tick().await;
            if let Err(e) = self.backup_tick().await { eprintln!("hosting: ERROR: backup: {e:#}"); }
        }
    }

    /// Runs the backup when it is due or was asked for. After trouble it is tried again an hour later, for what is missing.
    pub async fn backup_tick(&self) -> Result<()> {
        if self.backups.is_none() { return Ok(()); }
        let (t, asked) = (now(), !self.db.meta(ASKED)?.is_empty());
        let number = |k: &str| -> Result<i64> { Ok(self.db.meta(k)?.parse().unwrap_or(0)) };
        let due = due(t, self.cfg.backup_hour);
        if !asked && (number(DONE)? >= due || t < number(RETRY)?) { return Ok(()); }
        let r = self.backup_all(if asked { i64::MAX } else { due }).await;
        match &r {
            Ok(n) => { self.db.set_meta(DONE, &t.to_string())?; self.db.set_meta(RESULT, &format!("Done. Servers copied: {n}."))?; eprintln!("hosting: backup done, servers copied: {n}"); }
            Err(e) => { self.db.set_meta(RETRY, &(now() + 3600).to_string())?; self.db.set_meta(RESULT, &format!("FAILED: {e:#}"))?; }
        }
        self.db.set_meta(ASKED, "")?;
        r.map(|_| ())
    }

    /// Copies every server used since its last copy, unless that is newer than `since`. One in trouble does not stop the rest.
    async fn backup_all(&self, since: i64) -> Result<usize> {
        let b = self.backups()?;
        b.list().await.context("cannot reach the backups")?;
        let (mut copied, mut bad) = (0, vec![]);
        for s in self.db.all()?.into_iter().filter(|s| s.dirty && s.backed_up < since) {
            match self.backup_one(&s.id).await {
                Ok(true) => copied += 1,
                Ok(false) => {}
                Err(e) => { eprintln!("hosting: ERROR: {}: not backed up: {e:#}", s.id); bad.push(s.id); }
            }
        }
        // Last, so that it knows about the copies just made.
        b.save_db(self.db.copy()?).await.context("cannot back up the list of servers")?;
        let erase = self.db.erased()?;
        b.tidy(&erase).await.context("cannot remove old backups")?;
        for id in &erase { self.db.exec("DELETE FROM erased WHERE id=?1", [id])?; }
        if !bad.is_empty() { bail!("not backed up: {}", bad.join(", ")); }
        Ok(copied)
    }

    async fn backup_one(&self, id: &str) -> Result<bool> {
        let b = self.backups()?;
        // Before it has signed in there is nothing worth keeping, and a restored one could not sign in.
        let wanted = || -> Result<Option<crate::store::Server>> { Ok(self.db.get(id)?.filter(|s| s.claimed && !s.deleting && s.restore.is_empty())) };
        let Some(s) = wanted()? else { return Ok(false) };
        let plan = self.plan(&s.plan).with_context(|| format!("no plan called `{}`", s.plan))?;
        // The long one, while the server may run, sleep and wake as it likes.
        if !b.save(id, plan, Kind::Warm).await? { return Ok(false); }

        let lock = self.lock(id);
        let _one = lock.lock().await;
        if wanted()?.is_none() {
            if self.db.get(id)?.is_none() { self.boxes.destroy(id).await?; } // deleted meanwhile; copying may have made its volume again
            return Ok(false);
        }
        let t = now();
        let running = self.boxes.seen(id).await? == Seen::Running;
        if running { self.boxes.pause(id, true).await?; }
        let r = b.save(id, plan, Kind::Whole).await;
        // If this fails, the next step finds it paused and starts it afresh.
        if running && let Err(e) = self.boxes.pause(id, false).await { eprintln!("hosting: {id}: could not go on after its backup: {e:#}"); }
        if !r? { return Ok(false); }
        // A sleeping server does not change, so it is not copied again until it has run.
        self.db.exec("UPDATE servers SET backed_up=?2, dirty=?3 WHERE id=?1", params![id, t, running])?;
        Ok(true)
    }

    /// The copy to restore: the one asked for, or the newest nightly one. It must be this server's own.
    async fn find(&self, id: &str, snapshot: Option<&str>) -> Result<Snapshot> {
        let mut own: Vec<Snapshot> = self.backups()?.list().await?.into_iter().filter(|s| s.server == id && !s.is(Kind::Warm)).collect();
        match snapshot {
            None => own.retain(|s| s.is(Kind::Whole)),
            Some(x) => { own.retain(|s| x.len() >= 8 && s.id.starts_with(x)); if own.len() > 1 { bail!("give more of the backup's id"); } }
        }
        own.pop().context("no such backup of this server (see `kochukunj-hosting backups ID`)")
    }

    /// The operator puts a server back. The running service does it, because only that can keep the server off meanwhile.
    pub async fn ask_restore(&self, id: &str, snapshot: Option<&str>) -> Result<Snapshot> {
        self.db.get(id)?.context("no such server")?;
        let snap = self.find(id, snapshot).await?;
        if self.db.exec("UPDATE servers SET restore=?2, fails=0, retry_at=0 WHERE id=?1 AND deleting=0", params![id, snap.id])? == 0 { bail!("this server is being deleted"); }
        Ok(snap)
    }

    /// One step of `advance`, which holds the server's lock. Until it has worked, the server does not start.
    pub(crate) async fn restore_now(&self, s: &crate::store::Server) -> Result<()> {
        let b = self.backups()?;
        let plan = self.plan(&s.plan).with_context(|| format!("no plan called `{}`", s.plan))?;
        self.db.exec("UPDATE servers SET state='restoring', error='' WHERE id=?1", [&s.id])?;
        if self.boxes.seen(&s.id).await? != Seen::Missing { self.boxes.stop(&s.id).await?; }
        let Ok(_few) = self.restoring.try_acquire() else { return Ok(()) }; // its turn comes
        if !s.replacing {
            // Restoring the wrong copy can be undone. After this the data may be half replaced, so it is not copied again.
            b.save(&s.id, plan, Kind::BeforeRestore).await.context("cannot keep a copy of what is there now")?;
            self.db.exec("UPDATE servers SET replacing=1 WHERE id=?1", [&s.id])?;
        }
        b.restore(&s.id, plan, &s.restore).await?;
        // Unless another copy was asked for meanwhile: then the next step puts that one back.
        self.db.exec("UPDATE servers SET restore='', replacing=0, dirty=1, state='starting', fails=0, retry_at=0 WHERE id=?1 AND restore=?2", [&s.id, &s.restore])?;
        eprintln!("hosting: {}: restored", s.id);
        Ok(())
    }

    /// On a new machine: take over the list of servers, and have the service restore each one before it starts.
    /// Returns every server, and whether it has a backup.
    pub async fn recover(&self) -> Result<Vec<(crate::store::Server, bool)>> {
        if !self.db.all()?.is_empty() { bail!("this machine already has servers; `recover` is only for a new one"); }
        let snaps = self.backups()?.list().await?;
        let newest = |host: &str| snaps.iter().rev().find(|s| s.server == host && s.is(Kind::Whole)).map(|s| s.id.clone());
        let file = self.backups()?.load_db(&newest(DB).context("the backups hold no list of servers")?).await?;
        let path = std::env::temp_dir().join(format!("kochukunj-{}.db", new_id()));
        let r = (|| {
            std::fs::write(&path, file)?;
            let p = path.to_str().context("bad temporary folder")?;
            let old = Store::open(p)?; // also brings an older list up to date
            let mut all = vec![];
            for s in old.all()? {
                let snap = newest(&s.id);
                if let Some(x) = &snap { old.exec("UPDATE servers SET restore=?2, replacing=1 WHERE id=?1", [&s.id, x])?; }
                old.exec("UPDATE servers SET state='new', error='', fails=0, retry_at=0 WHERE id=?1", [&s.id])?;
                all.push((s, snap.is_some()));
            }
            drop(old);
            self.db.take_over(p)?;
            Ok(all)
        })();
        for end in ["", "-wal", "-shm"] { let mut f = path.clone().into_os_string(); f.push(end); let _ = std::fs::remove_file(f); }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_once_a_day_at_the_hour() {
        let day = 86400 * 20000;
        assert_eq!(due(day + 3 * 3600, 3), day + 3 * 3600);
        assert_eq!(due(day + 3 * 3600 - 1, 3), day - 86400 + 3 * 3600);
        assert_eq!(due(day + 86399, 0), day);
    }

    #[test]
    fn secrets_stay_off_the_command_line_and_backups_cannot_write() {
        let docker = Docker { image: "img".into(), network: "net".into(), account_url: String::new(), signal_url: String::new(), runtime: None, disk_quota: true };
        let r = Restic { docker, image: "restic".into(), env: vec![("RESTIC_PASSWORD".into(), "hunter2".into())] };
        let a = r.args("kkb-x", Some(("kk-x", false)), false, &["backup"]).join(" ");
        assert!(a.contains("--env RESTIC_PASSWORD") && !a.contains("hunter2"), "{a}");
        assert!(a.contains("kk-x-data:/data:ro") && !a.contains("DAC_OVERRIDE"), "{a}");
        assert!(r.args("kkb-x", Some(("kk-x", true)), false, &["restore"]).join(" ").contains("kk-x-data:/data "));
    }
}
