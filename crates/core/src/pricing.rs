//! API-equivalent prices, to estimate what model calls would cost at list price (USD per million tokens).
//! An estimate, not a bill: subscription plans, tool and media fees are not counted, and unknown models stay
//! unpriced. Rates follow the providers' pricing pages (Anthropic, OpenAI, Google, xAI), as of the dates below.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates { pub input: f64, pub cached: f64, pub cache_write: Option<f64>, pub output: f64 }

#[derive(Clone, Copy, Debug)]
struct Price {
    short: Rates,
    /// Requests with at least `from` input tokens are billed at the long-context rates.
    long: Option<(u64, Rates)>,
    /// A price change: from this day (YYYY-MM-DD, UTC) the short rates are these.
    change: Option<(&'static str, Rates)>,
}

const fn r(input: f64, cached: f64, cache_write: f64, output: f64) -> Rates { Rates { input, cached, cache_write: Some(cache_write), output } }
const fn rn(input: f64, cached: f64, output: f64) -> Rates { Rates { input, cached, cache_write: None, output } }
/// Anthropic: cache writes cost twice the input rate.
const fn claude(input: f64, cached: f64, output: f64) -> Price { Price { short: r(input, cached, input * 2.0, output), long: None, change: None } }
const fn flat(rates: Rates) -> Price { Price { short: rates, long: None, change: None } }

const OPENAI_LONG: u64 = 272_001;
const GROK_LONG: u64 = 200_000;

fn table(model: &str) -> Option<Price> {
    Some(match model {
        // Anthropic
        "claude-fable-5-2" => claude(8.0, 0.2, 40.0),
        "claude-fable-5-1" => claude(10.0, 0.25, 50.0),
        "claude-fable-5" => claude(10.0, 1.0, 50.0),
        "claude-opus-5-6" | "claude-opus-5-5" => claude(4.0, 0.2, 20.0),
        "claude-opus-5" | "claude-opus-4-8" | "claude-opus-4-7" | "claude-opus-4-6" => claude(5.0, 0.5, 25.0),
        "claude-sonnet-5-6" | "claude-sonnet-5-5" => claude(2.0, 0.1, 10.0),
        "claude-sonnet-5" => claude(2.0, 0.2, 10.0),
        "claude-sonnet-4-6" | "claude-sonnet-4-5" => claude(3.0, 0.3, 15.0),
        "claude-haiku-5-5" => Price { short: r(0.1, 0.01, 0.2, 0.5), long: Some((100_001, r(0.5, 0.05, 1.0, 2.5))), change: None },
        "claude-haiku-4-5" => claude(1.0, 0.1, 5.0),
        // OpenAI (Codex and the API)
        "gpt-6-astra" => Price { short: r(10.0, 1.0, 12.5, 50.0), long: Some((OPENAI_LONG, r(20.0, 2.0, 25.0, 75.0))), change: None },
        "gpt-6.3-astra" | "gpt-6.2-astra" => Price { short: r(8.0, 0.4, 10.0, 40.0), long: Some((OPENAI_LONG, r(16.0, 0.8, 20.0, 60.0))), change: None },
        "gpt-6.2-sol" | "gpt-6.1-sol" => Price { short: r(2.0, 0.1, 2.5, 10.0), long: Some((OPENAI_LONG, r(4.0, 0.2, 5.0, 15.0))), change: None },
        "gpt-6.1-terra" => Price { short: r(1.0, 0.05, 1.25, 5.0), long: Some((OPENAI_LONG, r(2.0, 0.1, 2.5, 7.5))), change: None },
        "gpt-6-sol" => Price { short: r(2.0, 0.2, 2.5, 10.0), long: Some((OPENAI_LONG, r(4.0, 0.4, 5.0, 15.0))), change: None },
        "gpt-6-luna" => Price { short: r(0.1, 0.01, 0.125, 0.5), long: Some((OPENAI_LONG, r(0.2, 0.02, 0.25, 0.75))), change: None },
        "gpt-5.6-sol" => Price { short: r(4.0, 0.4, 5.0, 20.0), long: Some((OPENAI_LONG, r(8.0, 0.8, 10.0, 30.0))), change: None },
        "gpt-5.6-terra" => Price { short: r(2.0, 0.2, 2.5, 12.0), long: Some((OPENAI_LONG, r(4.0, 0.4, 5.0, 18.0))), change: None },
        "gpt-5.6-luna" => Price { short: r(0.2, 0.02, 0.25, 1.2), long: Some((OPENAI_LONG, r(0.4, 0.04, 0.5, 1.8))), change: None },
        "gpt-5.5" => Price { short: r(5.0, 0.5, 5.0, 30.0), long: Some((OPENAI_LONG, r(10.0, 1.0, 10.0, 45.0))), change: None },
        "gpt-4o" => flat(rn(2.5, 1.25, 10.0)),
        "gpt-4o-mini" => flat(rn(0.15, 0.075, 0.6)),
        // xAI
        "grok-4.6" => Price { short: rn(2.0, 0.5, 6.0), long: Some((GROK_LONG, rn(4.0, 1.0, 12.0))), change: None },
        "grok-build-0.1" => Price { short: rn(1.0, 0.2, 2.0), long: Some((GROK_LONG, rn(2.0, 0.4, 4.0))), change: None },
        // Google
        "gemini-4-argon" | "gemini-4-carbon" => Price { short: rn(2.0, 0.1, 10.0), long: None, change: Some(("2026-12-01", rn(4.0, 0.2, 20.0))) },
        "gemini-4-hydrogen" => flat(rn(1.5, 0.075, 7.5)),
        "gemini-4-neon" | "gemini-pro-orchestrator-neon" => flat(rn(3.0, 0.15, 15.0)),
        "gemini-3.8-flash" => Price { short: rn(0.75, 0.075, 3.75), long: None, change: Some(("2027-01-01", rn(1.5, 0.15, 7.5))) },
        _ => return None,
    })
}

/// The id a price is listed under: no router prefix ("anthropic/"), no "[1m]", no date stamp, no effort suffix.
pub fn normalize(model: &str) -> String {
    let mut m = model.trim().to_lowercase();
    if let Some((_, rest)) = m.rsplit_once('/') { m = rest.to_string(); }
    m = m.trim_end_matches("[1m]").to_string();
    // claude-sonnet-4-5-20250929 -> claude-sonnet-4-5
    if let Some((head, tail)) = m.rsplit_once('-') { if tail.len() == 8 && tail.chars().all(|c| c.is_ascii_digit()) { m = head.to_string(); } }
    for e in ["-minimal", "-low", "-medium", "-high"] { if let Some(h) = m.strip_suffix(e) { if table(h).is_some() { m = h.to_string(); } } }
    m
}

/// Is this a model on this computer (no API bill)?
pub fn is_local(backend: &str) -> bool { matches!(backend.to_lowercase().as_str(), "ollama" | "lmstudio") }

/// Cost of one request, or None when the model has no listed price (or cache writes it has no rate for).
/// `day`: YYYY-MM-DD (UTC) the call was made, for price changes.
pub fn cost(backend: &str, model: &str, uncached: u64, cached: u64, cache_write: u64, output: u64, day: &str) -> Option<f64> {
    if is_local(backend) { return Some(0.0); }
    let p = table(&normalize(model))?;
    let input = uncached + cached + cache_write;
    let mut rates = match p.change { Some((on, c)) if day >= on => c, _ => p.short };
    if let Some((from, long)) = p.long { if input >= from { rates = long; } }
    if cache_write > 0 && rates.cache_write.is_none() { return None; }
    Some((uncached as f64 * rates.input + cached as f64 * rates.cached + cache_write as f64 * rates.cache_write.unwrap_or(0.0) + output as f64 * rates.output) / 1_000_000.0)
}

/// Which company's plan covers a model, for the savings view: claude, codex (ChatGPT), gemini, grok; else "".
pub fn plan_family(model: &str) -> &'static str {
    let m = normalize(model);
    if m.starts_with("claude") { "claude" } else if m.starts_with("gpt") || m.starts_with("o3") || m.starts_with("o4") || m.starts_with("codex") { "codex" }
    else if m.starts_with("gemini") { "gemini" } else if m.starts_with("grok") { "grok" } else { "" }
}

/// Today as YYYY-MM-DD (UTC), from milliseconds since 1970.
pub fn day_of(ms: i64) -> String {
    // Civil-from-days (Howard Hinnant), so there is no date crate to pull in.
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prices() {
        // 1M uncached in + 1M out on Opus 5.5 = 4 + 20.
        assert!((cost("Claude", "claude-opus-5-5", 1_000_000, 0, 0, 1_000_000, "2026-12-24").unwrap() - 24.0).abs() < 1e-9);
        assert_eq!(normalize("anthropic/claude-sonnet-4-5-20250929"), "claude-sonnet-4-5");
        assert_eq!(normalize("claude-opus-5-5[1m]"), "claude-opus-5-5");
        assert!(cost("openai", "mystery-model", 10, 0, 0, 10, "2026-12-24").is_none());
        assert_eq!(cost("ollama", "llama3.2", 10, 0, 0, 10, "2026-12-24"), Some(0.0));
        // Long context on GPT-6 astra.
        assert!((cost("codex", "gpt-6-astra", 300_000, 0, 0, 0, "2026-12-24").unwrap() - 6.0).abs() < 1e-9);
        // Gemini price change.
        assert!((cost("gemini", "gemini-4-argon", 1_000_000, 0, 0, 0, "2026-12-02").unwrap() - 4.0).abs() < 1e-9);
        assert_eq!(plan_family("gpt-6-sol"), "codex");
        assert_eq!(day_of(0), "1970-01-01");
        assert_eq!(day_of(1_798_070_400_000), "2026-12-24");
    }
}
