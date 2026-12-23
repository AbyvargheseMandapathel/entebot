//! Usage: every model call is recorded (agent, backend, model, tokens with cache reads and writes apart,
//! an API-price estimate, time), and summed here for the Usage screen and the agents' `get_usage` tool:
//! totals, per agent, per model, per skill, per day, and per day per provider.
use crate::store::{now_ms, Store, UsageRow};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Default, Serialize, Clone)]
pub struct Sum {
    pub calls: u64,
    pub failed: u64,
    /// Uncached input, cache reads, cache writes, output.
    pub input: u64, pub cached: u64, pub cache_write: u64, pub output: u64,
    /// Tokens without cache reads (each request re-reads the cached conversation, so reads dwarf the rest).
    pub tokens: u64,
    /// Every token processed, cache reads included.
    pub processed: u64,
    /// Estimated cost of the priced calls, in USD.
    pub cost: f64,
    /// Calls with token counts but no known price, and calls with no token counts at all.
    pub unpriced: u64, pub missing: u64,
    pub ms: i64,
}
impl Sum {
    fn add(&mut self, r: &UsageRow) {
        self.calls += 1;
        self.failed += (!r.ok) as u64;
        self.input += r.input; self.cached += r.cached; self.cache_write += r.cache_write; self.output += r.output;
        self.tokens += r.input + r.cache_write + r.output;
        self.processed += r.input + r.cached + r.cache_write + r.output;
        self.cost += r.cost.unwrap_or(0.0);
        if r.reported && !r.priced { self.unpriced += 1; }
        if !r.reported { self.missing += 1; }
        self.ms += r.ms;
    }
}

/// `days` back (1–366), days ending at the user's midnight (`tz`: minutes east of UTC), all agents or one.
pub fn summary(store: &Store, days: i64, tz: i64, agent: Option<&str>) -> Value {
    let days = days.clamp(1, 366);
    let tz_ms = tz.clamp(-14 * 60, 14 * 60) * 60_000;
    let today = (now_ms() + tz_ms).div_euclid(86_400_000);
    let first = today - days + 1;
    let rows: Vec<UsageRow> = store.usage_since(first * 86_400_000 - tz_ms).into_iter().filter(|r| agent.is_none_or(|a| r.agent_id == a)).collect();
    let names: HashMap<String, String> = store.agents().unwrap_or_default().into_iter().map(|a| (a.id, a.name)).collect();

    let mut total = Sum::default();
    let mut by_agent: BTreeMap<String, Sum> = BTreeMap::new();
    let mut by_model: BTreeMap<(String, String), Sum> = BTreeMap::new();
    let mut by_day: BTreeMap<i64, Sum> = BTreeMap::new();
    let mut provider_day: BTreeMap<(i64, String), (u64, f64)> = BTreeMap::new();
    let mut family_day: BTreeMap<(i64, String), f64> = BTreeMap::new();
    let mut skills: BTreeMap<String, (Sum, BTreeSet<String>)> = BTreeMap::new();
    let mut missing_from: BTreeSet<String> = BTreeSet::new();
    for r in &rows {
        let day = (r.ts + tz_ms).div_euclid(86_400_000);
        total.add(r);
        by_agent.entry(r.agent_id.clone()).or_default().add(r);
        by_model.entry((r.backend.clone(), r.model.clone())).or_default().add(r);
        by_day.entry(day).or_default().add(r);
        let p = provider_day.entry((day, r.backend.clone())).or_default();
        p.0 += r.input + r.cache_write + r.output;
        p.1 += r.cost.unwrap_or(0.0);
        let fam = crate::pricing::plan_family(&r.model);
        if !fam.is_empty() { *family_day.entry((day, fam.to_string())).or_default() += r.cost.unwrap_or(0.0); }
        for s in &r.skills { let e = skills.entry(s.clone()).or_default(); e.0.add(r); e.1.insert(r.agent_id.clone()); }
        if !r.reported { missing_from.insert(r.backend.clone()); }
    }
    let day_ms = |d: i64| d * 86_400_000 - tz_ms;
    let share = |part: &Sum| json!({
        "tokens": if total.tokens > 0 { part.tokens as f64 / total.tokens as f64 } else { 0.0 },
        "cost": if total.cost > 0.0 { part.cost / total.cost } else { 0.0 },
    });
    let big = |s: &Sum| std::cmp::Reverse(((s.cost * 1e6) as u64, s.tokens, s.calls));

    let mut agents: Vec<(String, Sum)> = by_agent.into_iter().collect();
    agents.sort_by_key(|(_, s)| big(s));
    let mut models: Vec<((String, String), Sum)> = by_model.into_iter().collect();
    models.sort_by_key(|(_, s)| big(s));
    let mut skill_rows: Vec<(String, (Sum, BTreeSet<String>))> = skills.into_iter().collect();
    skill_rows.sort_by_key(|(_, (s, _))| big(s));
    // Providers in order of size, so their colours stay put while the range changes little.
    let mut providers: Vec<(String, u64, f64)> = Vec::new();
    for ((_, p), (t, c)) in &provider_day {
        match providers.iter_mut().find(|x| &x.0 == p) { Some(x) => { x.1 += t; x.2 += c; } None => providers.push((p.clone(), *t, *c)) }
    }
    providers.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal).then(b.1.cmp(&a.1)));

    json!({
        "days": days,
        "agent": agent,
        "collection_started_ms": store.usage_started(),
        "updated_ms": rows.last().map(|r| r.ts),
        "total": total,
        "agents": agents.iter().map(|(id, s)| json!({"agent_id": id, "name": names.get(id).cloned().unwrap_or_else(|| "(deleted agent)".into()), "usage": s, "share": share(s)})).collect::<Vec<_>>(),
        "models": models.iter().map(|((b, m), s)| json!({"backend": b, "model": m, "family": crate::pricing::plan_family(m), "local": crate::pricing::is_local(b), "usage": s, "share": share(s)})).collect::<Vec<_>>(),
        "skills": skill_rows.iter().map(|(k, (s, who))| json!({"skill": k, "loads": s.calls, "tokens": s.tokens, "cost": s.cost, "agents": who.len(), "share": share(s)})).collect::<Vec<_>>(),
        "providers": providers.iter().map(|p| p.0.clone()).collect::<Vec<_>>(),
        "by_day": (first..=today).map(|d| json!({"day_ms": day_ms(d), "usage": by_day.remove(&d).unwrap_or_default()})).collect::<Vec<_>>(),
        "provider_daily": provider_day.iter().map(|((d, p), (t, c))| json!({"day_ms": day_ms(*d), "provider": p, "tokens": t, "cost": c})).collect::<Vec<_>>(),
        "family_daily": family_day.iter().map(|((d, f), c)| json!({"day_ms": day_ms(*d), "family": f, "cost": c})).collect::<Vec<_>>(),
        "missing_from": missing_from,
    })
}

/// Usage of the model call in progress for one agent.
#[derive(Default)]
pub(crate) struct UsageAcc {
    pub(crate) backend: String, pub(crate) model: String,
    pub(crate) input: u64, pub(crate) cached: u64, pub(crate) cache_write: u64, pub(crate) output: u64,
    pub(crate) cost: Option<f64>, pub(crate) requests: u32, pub(crate) unpriced: u32,
    pub(crate) skills: std::collections::BTreeSet<String>,
}
impl UsageAcc {
    pub(crate) fn add(&mut self, input: u64, cached: u64, cache_write: u64, output: u64, cost: Option<f64>, model: Option<String>) {
        if let Some(m) = model.filter(|m| !m.is_empty()) { self.model = m; }
        self.input += input; self.cached += cached; self.cache_write += cache_write; self.output += output; self.requests += 1;
        // The backend's own figure wins; otherwise the list price.
        let c = cost.or_else(|| crate::pricing::cost(&self.backend, &self.model, input, cached, cache_write, output, &crate::pricing::day_of(crate::store::now_ms())));
        match c { Some(c) => self.cost = Some(self.cost.unwrap_or(0.0) + c), None => self.unpriced += 1 }
    }
    /// A tool call or a message that names a skill: ".agents/skills/<id>/..." or "/<id> ..." at the start.
    pub(crate) fn saw(&mut self, text: &str) {
        let mut rest = text;
        while let Some(i) = rest.find("skills/") {
            rest = &rest[i + 7..];
            let id: String = rest.chars().take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-').collect();
            if crate::skills::valid_slug(&id) { self.skills.insert(id); }
        }
        if let Some(cmd) = text.strip_prefix('/') {
            let id: String = cmd.chars().take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-').collect();
            if crate::skills::valid_slug(&id) { self.skills.insert(id); }
        }
    }
}


#[cfg(test)]
mod tests {
    use crate::store::{now_ms, Store, UsageRow};
    fn row(agent: &str, backend: &str, model: &str, input: u64, cached: u64, output: u64, cost: Option<f64>, reported: bool, skills: &[&str]) -> UsageRow {
        UsageRow { ts: now_ms(), agent_id: agent.into(), backend: backend.into(), model: model.into(), input, cached, cache_write: 0, output, cost, priced: cost.is_some(), reported, ms: 1000, ok: true, skills: skills.iter().map(|s| s.to_string()).collect() }
    }
    #[test]
    fn sums_everything() {
        let s = Store::open(":memory:").unwrap();
        s.add_usage(&row("a1", "Claude", "claude-opus-5-5", 100, 900, 20, Some(0.5), true, &["pdf"])).unwrap();
        s.add_usage(&row("a1", "openai", "mystery", 10, 0, 5, None, true, &[])).unwrap();
        s.add_usage(&row("a2", "Codex", "gpt-6-sol", 0, 0, 0, None, false, &["pdf"])).unwrap();
        let v = super::summary(&s, 7, 0, None);
        assert_eq!(v["total"]["calls"], 3);
        assert_eq!(v["total"]["tokens"], 135); // no cache reads
        assert_eq!(v["total"]["processed"], 1035);
        assert_eq!(v["total"]["unpriced"], 1);
        assert_eq!(v["total"]["missing"], 1);
        assert_eq!(v["agents"][0]["agent_id"], "a1");
        assert_eq!(v["models"][0]["family"], "claude");
        assert_eq!(v["skills"][0]["skill"], "pdf");
        assert_eq!(v["skills"][0]["agents"], 2);
        assert_eq!(v["missing_from"][0], "Codex");
        assert_eq!(v["by_day"].as_array().unwrap().len(), 7);
        assert_eq!(super::summary(&s, 7, 0, Some("a2"))["total"]["calls"], 1);
    }
}
