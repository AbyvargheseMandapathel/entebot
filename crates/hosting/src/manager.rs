//! Brings every server from the state it is in to the one it should be in. Each step looks at the row and at Docker
//! afresh and does what is missing, so a crash or a failed call is repaired by the next step.
use crate::{AccountApi, Config, backup::Backups, Plan, docker::{Containers, Seen}, now, store::{Billing, Server, Store}, stripe::{Checkout, Stripe, over}};
use anyhow::{Context, Result, bail};
use rusqlite::params;
use std::{collections::HashMap, sync::{Arc, Mutex}, time::{Duration, Instant}};

/// Wake this long before a scheduled task, and do not go to sleep when one is this close.
const TASK_LEAD: i64 = 120;
const TASK_NEAR: i64 = 600;
/// A new container that has not signed in after this long gets a fresh start with a fresh claim.
const CLAIM_LIMIT: i64 = 600;
const UNPAID_LIMIT: i64 = 24 * 3600;
const NETWORK_CHECK: Duration = Duration::from_secs(600);

pub struct Hosting {
    pub cfg: Config, pub db: Store, pub boxes: Arc<dyn Containers>, pub stripe: Stripe, pub account: AccountApi,
    /// `None`: backups are not set up.
    pub backups: Option<Arc<dyn Backups>>,
    /// Restoring needs the network and the disk, so only a few at a time.
    pub(crate) restoring: tokio::sync::Semaphore,
    /// One step at a time per server.
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// One reading of a subscription at a time, so an older answer never overwrites a newer one.
    syncing: tokio::sync::Mutex<()>,
    /// Buying: the capacity check and the new row belong together.
    pub(crate) buying: tokio::sync::Mutex<()>,
    network_ok: tokio::sync::Mutex<Option<Instant>>,
    slots: tokio::sync::Semaphore,
}

impl Hosting {
    pub fn new(cfg: Config, db: Store, boxes: Arc<dyn Containers>, stripe: Stripe, backups: Option<Arc<dyn Backups>>) -> Arc<Self> {
        let account = AccountApi::new(&cfg.account_internal_url, &cfg.token);
        Arc::new(Hosting { cfg, db, boxes, stripe, account, backups, restoring: tokio::sync::Semaphore::new(2), locks: Default::default(), syncing: Default::default(), buying: Default::default(), network_ok: Default::default(), slots: tokio::sync::Semaphore::new(16) })
    }
    pub fn plan(&self, id: &str) -> Option<&Plan> { self.cfg.plans.iter().find(|p| p.id == id) }

    /// Whether the plans sold so far leave memory for one more of this plan.
    pub fn has_room(&self, plan: &Plan) -> Result<bool> {
        let sold: u64 = self.db.all()?.iter().filter_map(|s| self.plan(&s.plan)).map(|p| p.memory_mb).sum();
        Ok(sold + plan.memory_mb <= self.cfg.capacity_mb)
    }

    /// The operator gives somebody a server without Stripe. It starts when they first sign in with this email.
    pub fn grant(&self, email: &str, plan: &str, name: &str) -> Result<String> {
        let (email, name) = (email.trim().to_lowercase(), name.trim());
        if !email.contains('@') || name.is_empty() || name.chars().count() > 40 { bail!("give an email address and a name of up to 40 characters"); }
        let plan = self.plan(plan).with_context(|| format!("no plan called `{plan}`; there are: {}", self.cfg.plans.iter().map(|p| p.id.as_str()).collect::<Vec<_>>().join(", ")))?;
        if !self.has_room(plan)? { bail!("no room: the servers would need more than KOCHUKUNJ_HOSTING_CAPACITY_MB"); }
        let id = crate::new_id();
        self.db.exec("INSERT INTO servers(id,account_id,email,name,plan,created,billing) VALUES(?1,'',?2,?3,?4,?5,'active')", params![id, email, name, plan.id, now()])?;
        Ok(id)
    }

    /// Ends a server given with `grant`: it stops, and its data is erased later, as for a cancelled subscription.
    pub fn end(&self, id: &str) -> Result<()> {
        let s = self.db.get(id)?.context("no such server")?;
        if !s.subscription.is_empty() { bail!("this server is paid with Stripe; cancel its subscription there"); }
        if s.account_id.is_empty() { self.db.exec("DELETE FROM servers WHERE id=?1", [id])?; return Ok(()); } // never picked up
        self.db.exec("UPDATE servers SET billing='suspended', awake=0, suspended_at=?2 WHERE id=?1 AND billing!='suspended'", params![id, now()])?;
        Ok(())
    }

    /// Servers given to this email become this account's. Signing in proved that the address is theirs.
    pub fn adopt(self: &Arc<Self>, who: &crate::Person) -> Result<()> {
        for s in self.db.of_account("")?.into_iter().filter(|s| s.email == who.email && !s.deleting) {
            let n = self.db.exec("UPDATE servers SET account_id=?2, awake=1, last_active=?3, state='starting' WHERE id=?1 AND account_id=''", params![s.id, who.id, now()])?;
            if n > 0 { self.poke(&s.id); }
        }
        Ok(())
    }

    /// Look after every server, forever.
    pub async fn run(self: Arc<Self>, every: Duration) {
        let mut t = tokio::time::interval(every);
        loop {
            t.tick().await;
            let h = self.clone();
            tokio::spawn(async move { h.tick().await }); // a slow stop does not hold up the others; busy servers are skipped
        }
    }

    pub async fn tick(self: &Arc<Self>) {
        let all = match self.db.all() { Ok(a) => a, Err(e) => { eprintln!("hosting: database: {e}"); return; } };
        self.locks.lock().unwrap().retain(|id, l| Arc::strong_count(l) > 1 || all.iter().any(|s| &s.id == id));
        let mut set = tokio::task::JoinSet::new();
        for s in all {
            let h = self.clone();
            set.spawn(async move { h.resync(&s).await; h.step(&s.id, false).await });
        }
        while set.join_next().await.is_some() {}
    }

    /// Read billing again from time to time, in case a webhook never arrived.
    async fn resync(&self, s: &Server) {
        let every = if s.billing == Billing::Awaiting { 120 } else { 3600 };
        if s.deleting || s.synced_at > now() - every { return; }
        let r = async {
            let sub = match (s.subscription.as_str(), s.checkout.as_str()) {
                ("", "") => None,
                ("", c) => match self.stripe.checkout_state(c).await? { Checkout::Paid(x) => Some(x), _ => None },
                (x, _) => Some(x.to_string()),
            };
            if let Some(x) = sub { self.apply_subscription(&x).await?; }
            self.db.exec("UPDATE servers SET synced_at=?2 WHERE id=?1", params![s.id, now()])
        }.await;
        if let Err(e) = r { eprintln!("hosting: {}: could not read billing: {e:#}", s.id); }
    }

    /// Start a step in the background, waiting for a running one to finish first.
    pub fn poke(self: &Arc<Self>, id: &str) {
        let (h, id) = (self.clone(), id.to_string());
        tokio::spawn(async move { h.step(&id, true).await });
    }

    pub(crate) fn lock(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> { self.locks.lock().unwrap().entry(id.to_string()).or_default().clone() }

    /// Do what this server needs now. `wait`: queue behind a running step instead of skipping.
    pub async fn step(&self, id: &str, wait: bool) {
        let lock = self.lock(id);
        let _one = if wait { lock.lock().await } else { match lock.try_lock() { Ok(g) => g, Err(_) => return } };
        let Ok(_slot) = self.slots.acquire().await else { return };
        if let Err(e) = self.advance(id).await {
            eprintln!("hosting: {id}: {e:#}");
            let _ = self.failed(id, "The server could not be started. We keep trying.");
        }
    }

    /// Wait longer after each failure: 15 s, 30 s, ... up to 15 minutes.
    fn failed(&self, id: &str, shown: &str) -> Result<()> {
        let n = self.db.get(id)?.map(|s| s.fails).unwrap_or(0).min(6);
        self.db.exec("UPDATE servers SET state='error', error=?2, fails=fails+1, retry_at=?3 WHERE id=?1", params![id, shown, now() + (15i64 << n).min(900)])?;
        Ok(())
    }

    async fn advance(&self, id: &str) -> Result<()> {
        let Some(s) = self.db.get(id)? else { return Ok(()) };
        let t = now();
        if s.deleting { return self.delete(&s).await; }
        if s.account_id.is_empty() { return Ok(()); } // given away, not picked up yet
        if !s.restore.is_empty() { return if s.retry_at > t { Ok(()) } else { self.restore_now(&s).await }; }
        match s.billing {
            Billing::Awaiting => {
                // Closed first, so an old payment page cannot charge for a server that no longer exists.
                if t - s.created > UNPAID_LIMIT {
                    match if s.checkout.is_empty() { None } else { self.stripe.close_checkout(&s.checkout).await? } {
                        Some(sub) if !over(&s.sub_status) => { self.apply_subscription(&sub).await?; }
                        _ => { self.db.exec("DELETE FROM servers WHERE id=?1 AND billing='awaiting'", [id])?; }
                    }
                }
                return Ok(());
            }
            Billing::Suspended => {
                if s.state != "suspended" {
                    if self.boxes.seen(id).await? != Seen::Missing { self.boxes.stop(id).await?; }
                    self.db.exec("UPDATE servers SET state='suspended', error='' WHERE id=?1", [id])?;
                }
                if s.suspended_at > 0 && t - s.suspended_at > self.cfg.keep {
                    eprintln!("hosting: {id}: unpaid for {} days, deleting it", self.cfg.keep / 86400);
                    self.db.exec("UPDATE servers SET deleting=1 WHERE id=?1 AND billing='suspended'", [id])?;
                }
                return Ok(());
            }
            Billing::Active | Billing::PastDue => {}
        }

        if !s.awake {
            if s.next_run > 0 && s.next_run - t <= TASK_LEAD {
                // Cleared, so a server that never reports again is not woken for the same task twice.
                self.db.exec("UPDATE servers SET awake=1, last_active=?2, next_run=0 WHERE id=?1", params![id, t])?;
                return self.start(&self.db.get(id)?.context("gone")?).await;
            }
            if s.state == "asleep" { return Ok(()); } // set only once the container is gone
            if self.boxes.seen(id).await? != Seen::Missing { self.boxes.stop(id).await?; }
            self.db.exec("UPDATE servers SET state='asleep', error='', fails=0, retry_at=0 WHERE id=?1 AND awake=0", [id])?;
            return Ok(());
        }
        match self.boxes.seen(id).await? {
            Seen::Missing => { if s.retry_at > t { return Ok(()); } return self.start(&s).await; }
            Seen::Stopped => {
                self.boxes.stop(id).await?; // only removes it: it has already ended
                eprintln!("hosting: {id}: the container ended by itself");
                return self.failed(id, "The server stopped unexpectedly. It is starting again.");
            }
            Seen::Running => {}
        }

        if s.applied_plan != s.plan && let Some(p) = self.plan(&s.plan) {
            self.boxes.resize(id, p).await?;
            self.db.exec("UPDATE servers SET applied_plan=?2 WHERE id=?1", params![id, p.id])?;
        }
        let mut last = s.last_active;
        let mut next = s.next_run;
        match self.boxes.activity(id).await {
            Ok(a) => {
                next = a.next_run.map(|ms| ms / 1000).unwrap_or(0);
                if a.busy || a.phones > 0 { last = t; }
                self.db.exec("UPDATE servers SET claimed=MAX(claimed,?2), next_run=?3, last_active=MAX(last_active,?4) WHERE id=?1", params![id, a.signed_in, next, last])?;
                if a.signed_in { self.db.exec("UPDATE servers SET state='running', error='', fails=0, retry_at=0 WHERE id=?1", [id])?; }
                else if t - s.started_at > CLAIM_LIMIT {
                    self.boxes.stop(id).await?;
                    return self.failed(id, "The server could not sign in. It is starting again.");
                }
            }
            // No answer counts as no use. If it stays silent it goes to sleep, and the next wake starts it afresh.
            Err(e) => eprintln!("hosting: {id}: no answer about its activity: {e:#}"),
        }
        let task_near = next > 0 && (-TASK_LEAD..TASK_NEAR).contains(&(next - t));
        if t - last >= self.cfg.idle && !task_near {
            // Only if nobody woke it since we looked.
            let slept = self.db.exec("UPDATE servers SET awake=0 WHERE id=?1 AND last_active<=?2", params![id, last])?;
            if slept > 0 {
                self.boxes.stop(id).await?;
                self.db.exec("UPDATE servers SET state='asleep' WHERE id=?1 AND awake=0", [id])?;
            }
        }
        Ok(())
    }

    async fn start(&self, s: &Server) -> Result<()> {
        let plan = self.plan(&s.plan).with_context(|| format!("no plan called `{}`", s.plan))?;
        self.check_network().await?;
        let mut claim = None;
        if !s.claimed {
            match self.account.claim(&s.account_id, &s.host_id).await? {
                Some((c, host)) => { self.db.exec("UPDATE servers SET host_id=?2 WHERE id=?1", params![s.id, host])?; claim = Some(c); }
                None => { self.db.exec("UPDATE servers SET claimed=1 WHERE id=?1", [&s.id])?; }
            }
        }
        self.db.exec("UPDATE servers SET state='starting', error='', started_at=?2, applied_plan=?3, dirty=1 WHERE id=?1", params![s.id, now(), plan.id])?;
        self.boxes.run(&s.id, plan, claim.as_deref()).await
    }

    /// Nothing starts unless the firewall has been seen working in the last few minutes.
    async fn check_network(&self) -> Result<()> {
        let mut ok = self.network_ok.lock().await;
        if ok.is_some_and(|t| t.elapsed() < NETWORK_CHECK) { return Ok(()); }
        *ok = None;
        self.boxes.check_network().await?;
        *ok = Some(Instant::now());
        Ok(())
    }

    /// Money first, then the data, then the registration, and the row last: whatever fails is repeated.
    async fn delete(&self, s: &Server) -> Result<()> {
        if !s.checkout.is_empty() && let Some(sub) = self.stripe.close_checkout(&s.checkout).await? && sub != s.subscription { self.stripe.cancel(&sub).await?; }
        if !s.subscription.is_empty() { self.stripe.cancel(&s.subscription).await?; }
        self.boxes.destroy(&s.id).await?;
        if !s.host_id.is_empty() { self.account.remove_host(&s.host_id).await?; }
        // Its backups go with the next nightly run.
        self.db.exec("INSERT OR IGNORE INTO erased(id) VALUES(?1)", [&s.id])?;
        self.db.exec("DELETE FROM servers WHERE id=?1 AND deleting=1", [&s.id])?;
        eprintln!("hosting: {}: deleted", s.id);
        Ok(())
    }

    /// Somebody wants to use this server. False when it is not paid for.
    pub fn wake(self: &Arc<Self>, s: &Server) -> Result<bool> {
        if !s.billing.may_run() || s.deleting { return Ok(false); }
        self.db.exec("UPDATE servers SET awake=1, last_active=?2 WHERE id=?1", params![s.id, now()])?;
        if !s.awake { self.poke(&s.id); }
        Ok(true)
    }

    /// Read a subscription from Stripe and store what it means for its server. The caller starts a step.
    pub async fn apply_subscription(&self, id: &str) -> Result<Option<String>> {
        let _one = self.syncing.lock().await;
        let Some(sub) = self.stripe.subscription(id).await? else { return Ok(None) };
        if sub.server_id.is_empty() { return Ok(None); } // not ours
        let Some(s) = self.db.get(&sub.server_id)? else { eprintln!("hosting: subscription {id} ({}) is for a server that does not exist", sub.status); return Ok(None) };
        if s.deleting { return Ok(None); }
        let billing = match sub.status.as_str() {
            "active" | "trialing" => Billing::Active,
            "past_due" => Billing::PastDue,
            "incomplete" => Billing::Awaiting,
            "canceled" | "unpaid" | "paused" | "incomplete_expired" => Billing::Suspended,
            other => bail!("unknown subscription status `{other}`"),
        };
        if !s.subscription.is_empty() && s.subscription != sub.id {
            // A new subscription replaces one that is over. An old one's late news changes nothing.
            if !billing.may_run() { return Ok(None); }
            if !over(&s.sub_status) { eprintln!("hosting: {}: has two live subscriptions, {} and {id}; cancel one in Stripe", s.id, s.subscription); return Ok(None); }
        }
        if billing == Billing::Suspended && s.billing == Billing::Awaiting && s.host_id.is_empty() {
            // Never paid, so there is nothing to keep; the customer can open a new payment page.
            self.db.exec("UPDATE servers SET sub_status=?2, subscription=?3 WHERE id=?1", params![s.id, sub.status, sub.id])?;
            return Ok(None);
        }
        let plan = match self.cfg.plans.iter().find(|p| p.price == sub.price) {
            Some(p) => p.id.clone(),
            None => { eprintln!("hosting: {}: no plan has the price {}; keeping `{}`", s.id, sub.price, s.plan); s.plan.clone() }
        };
        let t = now();
        let suspended_at = match billing { Billing::Suspended if s.suspended_at > 0 => s.suspended_at, Billing::Suspended => t, _ => 0 };
        let starts = billing.may_run() && !s.billing.may_run();
        self.db.exec("UPDATE servers SET billing=?2, subscription=?3, sub_status=?4, customer=?5, plan=?6, ends_at=?7, suspended_at=?8, synced_at=?9 WHERE id=?1",
            params![s.id, billing.as_str(), sub.id, sub.status, sub.customer, plan, sub.ends_at, suspended_at, t])?;
        if starts { self.db.exec("UPDATE servers SET awake=1, last_active=?2, state='starting', fails=0, retry_at=0 WHERE id=?1", params![s.id, t])?; }
        if billing == Billing::Suspended { self.db.exec("UPDATE servers SET awake=0 WHERE id=?1", [&s.id])?; }
        Ok(Some(s.id))
    }
}
