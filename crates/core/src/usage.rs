//! Usage: every model call is recorded (agent, backend, model, tokens, cost when known, time), and summed
//! here per agent, per model and per day for the Usage screen and the agents' `get_usage` tool.
use crate::store::{now_ms, Store, UsageRow};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

#[derive(Default, Serialize)]
pub struct Sum { pub calls: u64, pub failed: u64, pub input: u64, pub output: u64, pub cost: f64, pub ms: i64 }
impl Sum {
    fn add(&mut self, r: &UsageRow) { self.calls += 1; self.failed += (!r.ok) as u64; self.input += r.input; self.output += r.output; self.cost += r.cost.unwrap_or(0.0); self.ms += r.ms; }
}

/// Totals over the last `days`, per agent and per model (biggest first) and per day (every day, empty ones too).
/// `tz`: minutes east of UTC, so days end at the user's midnight.
pub fn summary(store: &Store, days: i64, tz: i64) -> Value {
    let days = days.clamp(1, 366);
    let tz = tz.clamp(-14 * 60, 14 * 60) * 60_000;
    let rows = store.usage_since(now_ms() - days * 86_400_000);
    let names: HashMap<String, String> = store.agents().unwrap_or_default().into_iter().map(|a| (a.id, a.name)).collect();
    let (mut total, mut by_agent, mut by_model, mut by_day) = (Sum::default(), BTreeMap::<String, Sum>::new(), BTreeMap::<(String, String), Sum>::new(), BTreeMap::<i64, Sum>::new());
    for r in &rows {
        total.add(r);
        by_agent.entry(r.agent_id.clone()).or_default().add(r);
        by_model.entry((r.backend.clone(), r.model.clone())).or_default().add(r);
        by_day.entry((r.ts + tz).div_euclid(86_400_000)).or_default().add(r);
    }
    let mut agents: Vec<Value> = by_agent.into_iter().map(|(id, s)| json!({"agent_id": id, "name": names.get(&id).cloned().unwrap_or_else(|| "(deleted agent)".into()), "usage": s})).collect();
    let mut models: Vec<Value> = by_model.into_iter().map(|((b, m), s)| json!({"backend": b, "model": m, "usage": s})).collect();
    let key = |v: &Value| std::cmp::Reverse((v["usage"]["input"].as_u64().unwrap_or(0) + v["usage"]["output"].as_u64().unwrap_or(0), v["usage"]["calls"].as_u64().unwrap_or(0)));
    agents.sort_by_key(key);
    models.sort_by_key(key);
    let today = (now_ms() + tz).div_euclid(86_400_000);
    let by_day: Vec<Value> = (today - days + 1..=today).map(|d| json!({"day_ms": d * 86_400_000 - tz, "usage": by_day.remove(&d).unwrap_or_default()})).collect();
    json!({"days": days, "total": total, "agents": agents, "models": models, "by_day": by_day})
}

#[cfg(test)]
mod tests {
    #[test]
    fn sums_by_agent_and_model() {
        let s = crate::store::Store::open(":memory:").unwrap();
        s.add_usage("a1", "Claude", "opus", 100, 20, Some(0.5), 1000, true).unwrap();
        s.add_usage("a1", "Claude", "sonnet", 10, 5, None, 500, false).unwrap();
        s.add_usage("a2", "Ollama", "llama3", 7, 3, None, 200, true).unwrap();
        let v = super::summary(&s, 7, 0);
        assert_eq!(v["total"]["calls"], 3);
        assert_eq!(v["total"]["failed"], 1);
        assert_eq!(v["agents"][0]["agent_id"], "a1");
        assert_eq!(v["agents"][0]["usage"]["input"], 110);
        assert_eq!(v["models"][0]["model"], "opus");
        assert_eq!(v["by_day"].as_array().unwrap().len(), 7);
        assert_eq!(v["by_day"][6]["usage"]["calls"], 3);
    }
}
