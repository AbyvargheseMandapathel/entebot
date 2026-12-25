//! Desktop side of KochuKunj Remote. One outbound connection to Signal; for each phone that joins:
//! mutual authentication, an end-to-end encrypted channel, then allowlisted RPC into the local
//! API and a stream of runtime events. Nothing listens on the network.
//!
//! - `account`: the account service (sign-in, enrolment, pairing codes, phones)
//! - `signal_path`: the connection to Signal and the three paths a phone can use
//! - `session`: one phone's authenticated session, the same on every path
//! - `relay`, `rtc`: the encrypted relay and the direct WebRTC path
//! - `push`: notifications to phones; `policy`: what a phone may call; `tls`: transport checks
mod account;
pub mod policy;
pub mod push;
mod relay;
pub mod rtc;
mod session;
mod signal_path;
pub mod tls;

pub use account::{Config, devices, email_start, email_verify, enroll, enroll_as, pairing_url, pairing_url_as, redeem_claim, revoke_device};
pub(crate) use account::http_client;
pub use session::{dispatch, phones_connected};

use axum::Router;
use kochukunj_core::runtime::Runtime;
use serde::Serialize;
use std::{sync::Arc, time::Duration};

/// What the desktop UI shows about the link to Signal.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LinkStatus { Connecting, Online, Offline { error: String } }
pub type Status = Arc<std::sync::Mutex<LinkStatus>>;
pub fn new_status() -> Status { Arc::new(std::sync::Mutex::new(LinkStatus::Offline { error: String::new() })) }
pub(crate) fn set(s: &Status, v: LinkStatus) { *s.lock().unwrap() = v; }

/// How often the desktop pings Signal, and how long without any sign of life before it calls the link dead and
/// reconnects. After Wi-Fi changes or a sleep, the old connection dies without a word; this finds out.
#[derive(Clone, Copy)]
pub struct Timing { pub ping: Duration, pub idle: Duration, pub max_retry: Duration }
impl Default for Timing { fn default() -> Self { Timing { ping: Duration::from_secs(15), idle: Duration::from_secs(40), max_retry: Duration::from_secs(30) } } }

/// Run forever, reconnecting with backoff.
pub async fn run(cfg: Config, rt: Arc<Runtime>, api: Router, status: Status) { run_timed(cfg, rt, api, status, Timing::default()).await }

pub async fn run_timed(cfg: Config, rt: Arc<Runtime>, api: Router, status: Status, timing: Timing) {
    // Ends with this task: aborting remote access stops the pushes too.
    struct Abort(tokio::task::JoinHandle<()>);
    impl Drop for Abort { fn drop(&mut self) { self.0.abort(); } }
    let _push = Abort(tokio::spawn(push::watch(cfg.clone(), rt.clone())));
    let mut wait = 1u64;
    loop {
        let started = std::time::Instant::now();
        set(&status, LinkStatus::Connecting);
        let end = signal_path::connect(&cfg, &rt, &api, &status, timing).await;
        let error = match end { Ok(()) => "Disconnected from the relay.".to_string(), Err(e) => { eprintln!("remote: {e:#}"); e.to_string() } };
        set(&status, LinkStatus::Offline { error });
        if started.elapsed() > Duration::from_secs(60) { wait = 1; }
        tokio::time::sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(timing.max_retry.as_secs().max(1));
    }
}

/// One connection to Signal, until it drops.
pub async fn connect_once(cfg: &Config, rt: &Arc<Runtime>, api: &Router) -> anyhow::Result<()> {
    signal_path::connect(cfg, rt, api, &new_status(), Timing::default()).await
}

/// Like `connect_once` with explicit timing (tests use short intervals).
pub async fn connect_timed(cfg: &Config, rt: &Arc<Runtime>, api: &Router, timing: Timing) -> anyhow::Result<()> {
    signal_path::connect(cfg, rt, api, &new_status(), timing).await
}
