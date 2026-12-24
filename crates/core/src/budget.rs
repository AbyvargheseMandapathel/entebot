//! Daily spend limits. A budget caps what one agent (or every agent together) may spend in a day, by the
//! usage cost estimates. When it is reached the agent either stops or asks first; asking goes through the
//! permission broker, so it reaches the phone as a notification like any other request.

use crate::store::Store;
use serde::{Deserialize, Serialize};

const KEY: &str = "budgets";
const DAY: i64 = 86_400_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Budget {
    /// One agent, or None for all agents together.
    #[serde(default)]
    pub agent: Option<String>,
    /// USD per day.
    pub daily: f64,
    /// "stop" or "ask".
    pub action: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Settings {
    #[serde(default)]
    pub budgets: Vec<Budget>,
    /// The user's offset from UTC in minutes (east positive), so "a day" starts at their midnight.
    #[serde(default)]
    pub tz: i64,
}

pub fn load(store: &Store) -> Settings {
    store.setting(KEY).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

pub fn save(store: &Store, s: &Settings) -> anyhow::Result<()> {
    for b in &s.budgets {
        anyhow::ensure!(b.daily.is_finite() && b.daily > 0.0, "a daily limit must be more than $0");
        anyhow::ensure!(matches!(b.action.as_str(), "stop" | "ask"), "a budget either stops or asks");
    }
    anyhow::ensure!((-840..=840).contains(&s.tz), "time zone offset out of range");
    store.set_setting(KEY, &serde_json::to_string(s)?)
}

/// The start of the user's day containing `now` (ms since the epoch).
pub fn day_start(now: i64, tz: i64) -> i64 {
    let local = now + tz * 60_000;
    local - local.rem_euclid(DAY) - tz * 60_000
}

/// Spend today, for one agent or (None) everyone.
pub fn spent_today(store: &Store, agent: Option<&str>, tz: i64, now: i64) -> f64 {
    store.usage_since(day_start(now, tz)).iter()
        .filter(|r| agent.is_none_or(|a| r.agent_id == a))
        .filter_map(|r| r.cost).sum()
}

/// A budget this agent has reached today: the budget and what was spent against it. The agent's own budget
/// is checked first, then the one for everyone.
pub fn reached(store: &Store, agent: &str, now: i64) -> Option<(Budget, f64)> {
    let s = load(store);
    let own = s.budgets.iter().find(|b| b.agent.as_deref() == Some(agent));
    let all = s.budgets.iter().find(|b| b.agent.is_none());
    for b in [own, all].into_iter().flatten() {
        let spent = spent_today(store, b.agent.as_deref(), s.tz, now);
        if spent >= b.daily { return Some((b.clone(), spent)); }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::UsageRow;

    fn spend(s: &Store, agent: &str, ts: i64, cost: f64) {
        s.add_usage(&UsageRow { ts, agent_id: agent.into(), backend: "b".into(), model: "m".into(), input: 1, cached: 0, cache_write: 0, output: 1,
            cost: Some(cost), priced: true, reported: true, ms: 1, ok: true, skills: vec![] }).unwrap();
    }

    #[test]
    fn day_starts_at_local_midnight() {
        // 2026-12-24 01:00 in UTC+5:30 is 2026-12-23 19:30 UTC; the day began at 2026-12-23 18:30 UTC.
        let utc_1930 = 1_766_518_200_000; // 2026-12-23T19:30:00Z
        assert_eq!(day_start(utc_1930, 330), utc_1930 - 3_600_000);
        assert_eq!(day_start(utc_1930, 0), utc_1930 - 19 * 3_600_000 - 1_800_000);
    }

    #[test]
    fn reached_checks_own_then_everyone() {
        let s = Store::open(":memory:").unwrap();
        let now = 1_766_518_200_000;
        spend(&s, "a", now - 1000, 0.6);
        spend(&s, "b", now - 1000, 0.5);
        spend(&s, "a", now - 2 * DAY, 50.0); // an earlier day does not count
        assert!(reached(&s, "a", now).is_none());
        save(&s, &Settings { budgets: vec![Budget { agent: Some("a".into()), daily: 0.5, action: "stop".into() }], tz: 0 }).unwrap();
        assert_eq!(reached(&s, "a", now).map(|(b, _)| b.action), Some("stop".into()));
        assert!(reached(&s, "b", now).is_none());
        save(&s, &Settings { budgets: vec![Budget { agent: None, daily: 1.0, action: "ask".into() }], tz: 0 }).unwrap();
        let (b, spent) = reached(&s, "b", now).unwrap();
        assert_eq!(b.action, "ask");
        assert!((spent - 1.1).abs() < 1e-9);
        assert!(save(&s, &Settings { budgets: vec![Budget { agent: None, daily: 0.0, action: "ask".into() }], tz: 0 }).is_err());
    }
}
