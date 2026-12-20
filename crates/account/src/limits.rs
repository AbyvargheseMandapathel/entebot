use std::{collections::{HashMap, VecDeque}, sync::Mutex, time::{Duration, Instant}};

/// Sliding-window limiter kept in memory. One instance per process; fine for a single account service.
#[derive(Default)]
pub struct RateLimiter { hits: Mutex<HashMap<String, VecDeque<Instant>>> }

impl RateLimiter {
    /// Records an attempt. `Err(seconds)` says how long until one would be allowed.
    pub fn hit(&self, key: &str, max: usize, window: Duration) -> Result<(), u64> {
        let now = Instant::now();
        let mut m = self.hits.lock().unwrap();
        if m.len() > 50_000 { m.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) < Duration::from_secs(3600))); } // bound memory
        let q = m.entry(key.to_string()).or_default();
        while q.front().is_some_and(|t| now.duration_since(*t) >= window) { q.pop_front(); }
        if q.len() >= max { return Err(window.saturating_sub(now.duration_since(*q.front().unwrap())).as_secs().max(1)); }
        q.push_back(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocks_after_the_limit_and_keys_are_independent() {
        let l = RateLimiter::default();
        let w = Duration::from_secs(60);
        for _ in 0..3 { l.hit("a", 3, w).unwrap(); }
        assert!(l.hit("a", 3, w).is_err());
        assert!(l.hit("b", 3, w).is_ok());
        let r = RateLimiter::default();
        r.hit("x", 1, Duration::from_millis(30)).unwrap();
        assert!(r.hit("x", 1, Duration::from_millis(30)).is_err());
        std::thread::sleep(Duration::from_millis(40));
        assert!(r.hit("x", 1, Duration::from_millis(30)).is_ok(), "the window slides");
    }
}
