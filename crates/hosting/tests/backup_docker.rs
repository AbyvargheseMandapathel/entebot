//! Backups with real containers. Needs Docker, so it only runs when asked for:
//!   docker run -d --rm --name kk-rest -p 18000:8000 -e DISABLE_AUTHENTICATION=1 restic/rest-server
//!   KK_TEST_REPO=rest:http://host.docker.internal:18000/ cargo test -p kochukunj-hosting --test backup_docker -- --ignored
use kochukunj_hosting::{Plan, backup::{Backups, Kind, Restic}, docker::{Containers, Docker, Seen}, plans, store::Store};
use std::process::Command;

fn sh(args: &[&str]) -> String {
    let o = Command::new("docker").args(args).output().unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().into()
}
struct Gone(String);
impl Drop for Gone { fn drop(&mut self) { let _ = Command::new("docker").args(["rm", "-f", &self.0]).output(); let _ = Command::new("docker").args(["volume", "rm", "-f", &format!("{}-data", self.0)]).output(); } }

/// Writes two tables that must always agree, as fast as it can.
const WRITER: &str = "
import sqlite3
c=sqlite3.connect('/data/x.db',isolation_level=None); c.execute('PRAGMA journal_mode=WAL')
c.execute('create table if not exists a(n)'); c.execute('create table if not exists b(n)')
i=0
while True:
    c.execute('begin'); c.execute('insert into a values(?)',(i,)); c.execute('insert into b values(?)',(i,)); c.execute('commit'); i+=1
";
const CHECK: &str = "
import sqlite3,os
c=sqlite3.connect('/data/x.db'); q=lambda s:c.execute(s).fetchone()[0]
s=os.stat('/data/secret')
print(q('pragma integrity_check'), q('select count(*) from a')==q('select count(*) from b')>0, q('select max(n) from a'), s.st_uid, oct(s.st_mode)[-3:], os.path.exists('/data/later'), os.path.exists('/data/huge'))
";

#[tokio::test]
#[ignore = "needs Docker and KK_TEST_REPO"]
async fn a_busy_server_comes_back_whole() {
    let id = "feedfeedfeed0001";
    let n = format!("kk-{id}");
    let _gone = Gone(n.clone());
    let docker = Docker { image: "python:3-alpine".into(), network: "bridge".into(), account_url: String::new(), signal_url: String::new(), runtime: None, disk_quota: false };
    let p: Plan = plans(r#"[{"id":"s","name":"S","price":"p","price_label":"x","cpus":1,"memory_mb":512,"disk_gb":1}]"#).unwrap().remove(0);
    let r = Restic { docker: docker.clone(), image: "restic/restic:0.18.1".into(), env: vec![("RESTIC_REPOSITORY".into(), std::env::var("KK_TEST_REPO").unwrap()), ("RESTIC_PASSWORD".into(), "a password only for this test".into())] };

    assert!(r.list().await.is_err(), "a place that was never made is an error, not an empty list");
    r.init().await.unwrap();
    assert!(!r.save(id, &p, Kind::Whole).await.unwrap(), "no data");
    let vol = format!("{n}-data:/data");
    // like a real one: owned by the user inside, files only that user can read, and a file with a hole
    sh(&["run", "--rm", "-v", &vol, "python:3-alpine", "sh", "-c", "chown 10001 /data && echo key > /data/secret && chown 10001 /data/secret && chmod 600 /data/secret && truncate -s 900G /data/huge"]);
    sh(&["run", "-d", "--name", &n, "--user", "10001", "--cap-drop", "ALL", "-v", &vol, "python:3-alpine", "python", "-c", WRITER]);
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    let t = std::time::Instant::now();
    assert!(r.save(id, &p, Kind::Warm).await.unwrap());
    let warm = t.elapsed();
    let t = std::time::Instant::now();
    docker.pause(id, true).await.unwrap();
    assert_eq!(docker.seen(id).await.unwrap(), Seen::Stopped, "one left paused is started afresh");
    assert!(r.save(id, &p, Kind::Whole).await.unwrap());
    docker.pause(id, false).await.unwrap();
    eprintln!("first copy {warm:?}, paused for {:?}", t.elapsed());
    assert_eq!(docker.seen(id).await.unwrap(), Seen::Running);
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    sh(&["exec", &n, "touch", "/data/later"]);
    docker.stop(id).await.unwrap();
    let look = |v: &str| { let o = sh(&["run", "--rm", "--user", "10001", "-v", v, "python:3-alpine", "python", "-c", CHECK]); o.split(' ').map(String::from).collect::<Vec<_>>() };
    let now = look(&vol);

    let l = r.list().await.unwrap();
    assert_eq!(l.iter().map(|s| (s.server.as_str(), s.is(Kind::Whole))).collect::<Vec<_>>(), [(id, false), (id, true)]);
    let whole = l[1].id.clone();
    assert!(r.save(id, &p, Kind::BeforeRestore).await.unwrap());
    r.restore(id, &p, &whole).await.unwrap();
    let back = look(&vol);
    assert_eq!((&back[0][..], &back[1][..], &back[3..]), ("ok", "True", &["10001", "600", "False", "False"].map(String::from)[..]), "{back:?}");
    assert!(back[2].parse::<u64>().unwrap() < now[2].parse::<u64>().unwrap(), "older than what was there: {back:?} {now:?}");

    // the disk is gone
    docker.destroy(id).await.unwrap();
    r.restore(id, &p, &whole).await.unwrap();
    assert_eq!(look(&vol), back);

    // the list of servers
    let db = Store::open(":memory:").unwrap();
    db.add(id, "acc", "e@example.com", "Mine", "s", 1).unwrap();
    let file = db.copy().unwrap();
    r.save_db(file.clone()).await.unwrap();
    let snap = r.list().await.unwrap().into_iter().find(|s| s.server == "hosting").unwrap();
    assert!(r.load_db(&snap.id).await.unwrap() == file);

    r.tidy(&[]).await.unwrap();
    assert_eq!(r.list().await.unwrap().len(), 4, "today's stay");
    r.tidy(&[id.into()]).await.unwrap();
    assert_eq!(r.list().await.unwrap().iter().map(|s| s.server.as_str()).collect::<Vec<_>>(), ["hosting"]);
    r.clean().await.unwrap();
}
