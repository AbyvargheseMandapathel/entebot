//! Customer containers. `Containers` is what the rest of the service needs; `Docker` does it with the docker command.
//! A sleeping server has no container at all, only its volume, so every start uses the current image and limits.
use crate::Plan;
use anyhow::{Context, Result, bail};
use std::{future::Future, pin::Pin, process::Stdio, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, process::Command};

pub type Fut<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen { Missing, Running, Stopped }

/// What a server says about itself (`kochukunj activity`). It runs the customer's agents, so treat it as a claim, not a
/// fact: the worst a false answer can do is keep the customer's own server on, or put it to sleep.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Activity {
    #[serde(default)] pub signed_in: bool,
    #[serde(default)] pub busy: bool,
    #[serde(default)] pub phones: u64,
    /// ms since the epoch
    #[serde(default)] pub next_run: Option<i64>,
}

pub trait Containers: Send + Sync {
    fn seen<'a>(&'a self, id: &'a str) -> Fut<'a, Seen>;
    /// Make the volume if needed and start a fresh container. `claim` signs a new server in.
    fn run<'a>(&'a self, id: &'a str, plan: &'a Plan, claim: Option<&'a str>) -> Fut<'a, ()>;
    /// Stop politely and remove the container. The data stays.
    fn stop<'a>(&'a self, id: &'a str) -> Fut<'a, ()>;
    /// Freeze a running container, or let it go on.
    fn pause<'a>(&'a self, id: &'a str, on: bool) -> Fut<'a, ()>;
    /// Remove the container and its data. Repeating it is harmless.
    fn destroy<'a>(&'a self, id: &'a str) -> Fut<'a, ()>;
    /// New CPU and memory limits for a running container.
    fn resize<'a>(&'a self, id: &'a str, plan: &'a Plan) -> Fut<'a, ()>;
    fn activity<'a>(&'a self, id: &'a str) -> Fut<'a, Activity>;
    /// Hand a model provider's key to the server over standard input. Returns what it said.
    fn set_key<'a>(&'a self, id: &'a str, provider: &'a str, key: &'a str) -> Fut<'a, String>;
    /// Fails unless the firewall really blocks containers from the host and from private networks.
    fn check_network(&self) -> Fut<'_, ()>;
}

#[derive(Clone, Debug)]
pub struct Docker {
    pub image: String, pub network: String,
    /// Addresses the containers use to reach the account service and Signal.
    pub account_url: String, pub signal_url: String,
    /// A stronger sandbox when installed, e.g. `runsc` (gVisor).
    pub runtime: Option<String>,
    /// Limit each volume to the plan's disk. Needs Docker's data on XFS mounted with `pquota`.
    pub disk_quota: bool,
}

/// Everything about a server goes into command arguments, so only ids we made ourselves are accepted.
pub(crate) fn name(id: &str) -> Result<String> {
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) { bail!("bad server id"); }
    Ok(format!("kk-{id}"))
}

const MAX_OUTPUT: u64 = 16 * 1024;

/// Runs docker and returns its answer as text. Failing is an error.
pub(crate) async fn docker(args: &[String], env: &[(&str, &str)], input: Option<&str>, limit: Duration) -> Result<String> {
    let (code, out, err) = run_docker(args, env, input.map(str::as_bytes), limit, MAX_OUTPUT).await?;
    if code != 0 { bail!("docker {}: {}", args.first().map(String::as_str).unwrap_or_default(), String::from_utf8_lossy(&err).trim()); }
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// Runs docker with a time limit and at most `max` bytes of output: its exit code, output and errors. `input` goes to
/// standard input, `env` to docker's own environment.
pub(crate) async fn run_docker(args: &[String], env: &[(&str, &str)], input: Option<&[u8]>, limit: Duration, max: u64) -> Result<(i32, Vec<u8>, Vec<u8>)> {
    let mut c = Command::new("docker");
    c.args(args).envs(env.iter().copied()).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let what = args.first().cloned().unwrap_or_default();
    tokio::time::timeout(limit, async {
        let mut child = c.spawn().context("cannot run docker")?;
        if let (Some(mut i), Some(text)) = (child.stdin.take(), input) { let _ = i.write_all(text).await; }
        let (mut out, mut err) = (vec![], vec![]);
        let (mut so, mut se) = (child.stdout.take().context("no stdout")?, child.stderr.take().context("no stderr")?);
        let (mut ho, mut he) = ((&mut so).take(max), (&mut se).take(MAX_OUTPUT));
        let _ = tokio::join!(ho.read_to_end(&mut out), he.read_to_end(&mut err));
        drop((so, se)); // more than the limit: the writer gets a closed pipe instead of blocking forever
        let st = child.wait().await?;
        Ok((st.code().unwrap_or(-1), out, err))
    }).await.with_context(|| format!("docker {what} took too long"))?
}

pub(crate) fn v(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }
pub(crate) const QUICK: Duration = Duration::from_secs(20);

/// Tried from inside a container: the host itself, the cloud metadata address, and private networks. The firewall
/// rejects with "administratively prohibited", which arrives as EHOSTUNREACH; a refusal or an open port means it is missing.
const PROBE: &str = r#"
const net=require('net');
const go=(h,p)=>new Promise(r=>{const s=net.connect({host:h,port:p,timeout:4000});
 const end=x=>{s.destroy();r(x===`EHOSTUNREACH`?null:`${h}:${p} ${x}`)};
 s.on('connect',()=>end('is reachable'));s.on('timeout',()=>end('was not rejected'));s.on('error',e=>end(e.code));});
Promise.all([go(process.argv[1],9),go(process.argv[1],22),go('169.254.169.254',80),go('10.255.255.254',9),go('192.168.255.254',9)])
 .then(a=>{const bad=a.filter(Boolean);console.log(bad.length?bad.join('; '):'blocked')});
"#;

impl Docker {
    pub fn run_args(&self, id: &str, plan: &Plan, with_claim: bool) -> Result<Vec<String>> {
        let n = name(id)?;
        let mem = format!("{}m", plan.memory_mb);
        let mut a = v(&["run", "--detach", "--init", "--name", &n, "--hostname", "kochukunj", "--label", "kochukunj.hosted=1",
            // The hosting service is the supervisor: it starts containers only after it has checked the firewall.
            "--restart", "no", "--stop-timeout", "30",
            "--network", &self.network, "--dns", "1.1.1.1", "--dns", "9.9.9.9",
            "--cpus", &plan.cpus.to_string(), "--memory", &mem, "--memory-swap", &mem, "--pids-limit", &plan.pids.to_string(), "--ulimit", "nofile=65536:65536",
            "--cap-drop", "ALL", "--security-opt", "no-new-privileges", "--read-only", "--tmpfs", "/tmp:rw,nosuid,nodev,size=512m",
            "--log-driver", "json-file", "--log-opt", "max-size=10m", "--log-opt", "max-file=2",
            // Tools the agents install keep their settings under HOME, so it must be on the volume.
            "--volume", &format!("{n}-data:/data"), "--env", "HOME=/data/home",
            "--env", &format!("KOCHUKUNJ_ACCOUNT_URL={}", self.account_url), "--env", &format!("KOCHUKUNJ_SIGNAL_URL={}", self.signal_url)]);
        if let Some(r) = &self.runtime { a.extend(v(&["--runtime", r])); }
        if with_claim { a.extend(v(&["--env", "KOCHUKUNJ_CLAIM"])); } // the value comes from docker's environment, not its arguments
        a.push(self.image.clone());
        Ok(a)
    }

    async fn remove_container(&self, n: &str) -> Result<()> {
        docker(&v(&["rm", "--force", n]), &[], None, Duration::from_secs(60)).await?;
        Ok(())
    }
    pub(crate) async fn has_volume(&self, n: &str) -> Result<bool> {
        Ok(!docker(&v(&["volume", "ls", "--quiet", "--filter", &format!("name=^{n}-data$")]), &[], None, QUICK).await?.is_empty())
    }
    /// Make the data volume unless it is there.
    pub(crate) async fn make_volume(&self, n: &str, plan: &Plan) -> Result<()> {
        if self.has_volume(n).await? { return Ok(()); }
        let mut a = v(&["volume", "create", "--label", "kochukunj.hosted=1"]);
        if self.disk_quota { a.extend(v(&["--opt", &format!("size={}g", plan.disk_gb)])); }
        a.push(format!("{n}-data"));
        docker(&a, &[], None, QUICK).await.context("cannot make the data volume (a disk limit needs Docker's data on XFS with pquota)")?;
        Ok(())
    }
    async fn see(&self, n: &str) -> Result<Seen> {
        let s = docker(&v(&["ps", "--all", "--filter", &format!("name=^/{n}$"), "--format", "{{.State}}"]), &[], None, QUICK).await?;
        Ok(match s.as_str() { "" => Seen::Missing, "running" => Seen::Running, _ => Seen::Stopped })
    }
}

async fn last_words(n: &str) -> Result<String> {
    let c = Command::new("docker").args(["logs", "--tail", "10", n]).stdin(Stdio::null()).kill_on_drop(true).output();
    let o = tokio::time::timeout(QUICK, c).await??;
    let text = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned();
    Ok(text.chars().filter(|c| !c.is_control() || *c == '\n').take(4000).collect())
}

impl Containers for Docker {
    fn seen<'a>(&'a self, id: &'a str) -> Fut<'a, Seen> { Box::pin(async move { self.see(&name(id)?).await }) }

    fn run<'a>(&'a self, id: &'a str, plan: &'a Plan, claim: Option<&'a str>) -> Fut<'a, ()> { Box::pin(async move {
        let n = name(id)?;
        if self.see(&n).await? != Seen::Missing { self.remove_container(&n).await?; }
        self.make_volume(&n, plan).await?;
        let env: Vec<(&str, &str)> = claim.map(|c| ("KOCHUKUNJ_CLAIM", c)).into_iter().collect();
        docker(&self.run_args(id, plan, claim.is_some())?, &env, None, Duration::from_secs(120)).await?;
        Ok(())
    }) }

    fn stop<'a>(&'a self, id: &'a str) -> Fut<'a, ()> { Box::pin(async move {
        let n = name(id)?;
        let seen = self.see(&n).await?;
        if seen == Seen::Stopped {
            // It ended by itself, and its log goes with it: keep the last lines for the operator.
            if let Ok(l) = last_words(&n).await { eprintln!("hosting: {n} ended, last lines:\n{l}"); }
        }
        if seen == Seen::Running { docker(&v(&["stop", "-t", "30", &n]), &[], None, Duration::from_secs(60)).await?; }
        if self.see(&n).await? != Seen::Missing { self.remove_container(&n).await?; }
        Ok(())
    }) }

    fn pause<'a>(&'a self, id: &'a str, on: bool) -> Fut<'a, ()> { Box::pin(async move {
        docker(&v(&[if on { "pause" } else { "unpause" }, &name(id)?]), &[], None, Duration::from_secs(60)).await?;
        Ok(())
    }) }

    fn destroy<'a>(&'a self, id: &'a str) -> Fut<'a, ()> { Box::pin(async move {
        let n = name(id)?;
        // A backup that is being made holds the volume too.
        for c in [n.clone(), format!("kkb-{id}")] { if self.see(&c).await? != Seen::Missing { self.remove_container(&c).await?; } }
        docker(&v(&["volume", "rm", "--force", &format!("{n}-data")]), &[], None, Duration::from_secs(120)).await?;
        Ok(())
    }) }

    fn resize<'a>(&'a self, id: &'a str, plan: &'a Plan) -> Fut<'a, ()> { Box::pin(async move {
        let mem = format!("{}m", plan.memory_mb);
        docker(&v(&["update", "--cpus", &plan.cpus.to_string(), "--memory", &mem, "--memory-swap", &mem, "--pids-limit", &plan.pids.to_string(), &name(id)?]), &[], None, QUICK).await?;
        Ok(())
    }) }

    fn activity<'a>(&'a self, id: &'a str) -> Fut<'a, Activity> { Box::pin(async move {
        let out = docker(&v(&["exec", &name(id)?, "/usr/local/bin/kochukunj", "activity"]), &[], None, QUICK).await?;
        serde_json::from_str(&out).context("the server gave an unreadable answer")
    }) }

    fn set_key<'a>(&'a self, id: &'a str, provider: &'a str, key: &'a str) -> Fut<'a, String> { Box::pin(async move {
        docker(&v(&["exec", "--interactive", &name(id)?, "/usr/local/bin/kochukunj", "setup", "--provider", provider]), &[], Some(&format!("{key}\n")), QUICK).await
    }) }

    fn check_network(&self) -> Fut<'_, ()> { Box::pin(async move {
        let icc = docker(&v(&["network", "inspect", "--format", r#"{{index .Options "com.docker.network.bridge.enable_icc"}} {{(index .IPAM.Config 0).Gateway}} {{.EnableIPv6}}"#, &self.network]), &[], None, QUICK).await
            .with_context(|| format!("the Docker network {} is missing (run deploy/hosting/setup.sh)", self.network))?;
        let f: Vec<&str> = icc.split_whitespace().collect();
        let [icc, gateway, v6] = f[..] else { bail!("the Docker network {} is not the one deploy/hosting/setup.sh makes", self.network) };
        if icc != "false" { bail!("containers on {} can reach each other (run deploy/hosting/setup.sh)", self.network); }
        if v6 != "false" { bail!("{} has IPv6, which the firewall does not cover", self.network); }
        let out = docker(&v(&["run", "--rm", "--network", &self.network, "--cap-drop", "ALL", "--read-only", "--entrypoint", "node", &self.image, "-e", PROBE, gateway]), &[], None, Duration::from_secs(60)).await?;
        if out != "blocked" { bail!("the firewall is not in place: {out} (run deploy/hosting/setup.sh)"); }
        Ok(())
    }) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d() -> Docker { Docker { image: "img".into(), network: "net".into(), account_url: "https://a".into(), signal_url: "wss://s/signal".into(), runtime: None, disk_quota: true } }
    fn plan() -> Plan { Plan { id: "p".into(), name: "P".into(), price: "price_1".into(), price_label: String::new(), cpus: 1.5, memory_mb: 2048, disk_gb: 20, pids: 512 } }

    #[test]
    fn containers_are_limited_and_unprivileged() {
        let a = d().run_args("0123456789abcdef", &plan(), true).unwrap().join(" ");
        for want in ["--cpus 1.5", "--memory 2048m", "--memory-swap 2048m", "--pids-limit 512", "--cap-drop ALL", "no-new-privileges", "--read-only", "--network net", "--restart no", "kk-0123456789abcdef-data:/data"] { assert!(a.contains(want), "{want} in {a}"); }
        for never in ["--privileged", "docker.sock", "--publish", "--network host"] { assert!(!a.contains(never), "{never}"); }
        assert!(a.ends_with("--env KOCHUKUNJ_CLAIM img"), "the claim's value is not on the command line: {a}");
    }
    #[test]
    fn only_our_own_ids_reach_the_command_line() {
        for bad in ["", "x", "0123456789abcdeF", "--privileged00000", "0123456789abcde/", "0123456789abcdef0"] { assert!(d().run_args(bad, &plan(), false).is_err(), "{bad}"); }
    }
}
