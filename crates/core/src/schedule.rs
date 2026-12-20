//! Scheduled tasks: when one runs next, and `{{secret:NAME}}` placeholders in its prompt.
//! A task's saved prompt never holds a secret value, only the placeholder; the value is read from the vault at run time.

const MIN: i64 = 60_000;
const DAY: i64 = 86_400_000;

/// Whether `s` is a schedule this module understands: `once:<epoch ms>`, `every:<minutes>`, `daily:HH:MM` or `weekdays:HH:MM`.
pub fn valid(s: &str) -> bool { next_run(s, 0, 0).is_some() }

/// The next run after `after` (ms since the epoch). `tz` is the user's offset from UTC in minutes (east positive),
/// so "daily 09:00" means 09:00 where they are.
pub fn next_run(schedule: &str, tz: i64, after: i64) -> Option<i64> {
    let (kind, arg) = schedule.split_once(':')?;
    if kind == "once" { let at: i64 = arg.parse().ok()?; return (at > after).then_some(at); }
    if kind == "every" {
        let n: i64 = arg.parse().ok()?;
        return (1..=525_600).contains(&n).then(|| after + n * MIN);
    }
    let (h, m) = arg.split_once(':')?;
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    if !(0..24).contains(&h) || !(0..60).contains(&m) || !(-840..=840).contains(&tz) { return None; }
    let weekdays = match kind { "daily" => false, "weekdays" => true, _ => return None };
    let local = after + tz * MIN;
    let mut day = local.div_euclid(DAY) * DAY;
    for _ in 0..8 {
        let at = day + (h * 60 + m) * MIN;
        let dow = (day.div_euclid(DAY) + 4).rem_euclid(7); // 0 = Sunday; day 0 was a Thursday
        if at > local && (!weekdays || (1..=5).contains(&dow)) { return Some(at - tz * MIN); }
        day += DAY;
    }
    None
}

/// The secret names a prompt asks for, in order, without repeats.
pub fn placeholders(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut rest = text;
    while let Some(i) = rest.find("{{secret:") {
        let after = &rest[i + 9..];
        let Some(j) = after.find("}}") else { break };
        let name = &after[..j];
        if valid_name(name) && !out.iter().any(|n| n == name) { out.push(name.to_string()); }
        rest = &after[j + 2..];
    }
    out
}

pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// The prompt with each placeholder replaced by `lookup(name)`. Err names the first secret that is missing.
pub fn resolve(text: &str, lookup: impl Fn(&str) -> Option<String>) -> Result<String, String> {
    let mut out = text.to_string();
    for n in placeholders(text) {
        let v = lookup(&n).ok_or(n.clone())?;
        out = out.replace(&format!("{{{{secret:{n}}}}}"), &v);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const H: i64 = 60 * MIN;
    #[test] fn once_runs_one_time() {
        assert_eq!(next_run("once:5000", 0, 1000), Some(5000));
        assert_eq!(next_run("once:5000", 0, 5000), None);
    }
    #[test] fn every_n_minutes() {
        assert_eq!(next_run("every:30", 0, 1000), Some(1000 + 30 * MIN));
        assert_eq!(next_run("every:0", 0, 0), None);
        assert_eq!(next_run("hourly", 0, 0), None);
    }
    #[test] fn daily_uses_the_users_clock() {
        // 1970-01-01 08:00 UTC; the user is at UTC+2, so it is 10:00 for them and 09:00 already passed.
        assert_eq!(next_run("daily:09:00", 120, 8 * H), Some(24 * H + 7 * H)); // tomorrow 09:00 local = 07:00 UTC
        assert_eq!(next_run("daily:11:00", 120, 8 * H), Some(9 * H));          // today 11:00 local = 09:00 UTC
        assert_eq!(next_run("daily:25:00", 0, 0), None);
    }
    #[test] fn weekdays_skip_the_weekend() {
        // Friday 1970-01-02 12:00 UTC -> next 09:00 is Monday 1970-01-05.
        assert_eq!(next_run("weekdays:09:00", 0, 24 * H + 12 * H), Some(4 * 24 * H + 9 * H));
    }
    #[test] fn placeholders_resolve_and_report_missing() {
        let t = "login with {{secret:gh-token}} and {{secret:gh-token}} then {{secret:pw}}";
        assert_eq!(placeholders(t), vec!["gh-token", "pw"]);
        let r = resolve(t, |n| Some(format!("<{n}>"))).unwrap();
        assert_eq!(r, "login with <gh-token> and <gh-token> then <pw>");
        assert_eq!(resolve(t, |n| (n == "pw").then(|| "x".into())), Err("gh-token".into()));
        assert_eq!(placeholders("{{secret:bad name}}"), Vec::<String>::new());
    }
}
