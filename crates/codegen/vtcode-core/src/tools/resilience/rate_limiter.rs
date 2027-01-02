//! Token-bucket rate limiter keyed by tool name.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use hashbrown::HashMap;
use parking_lot::Mutex;

use crate::types::CompactStr;

struct TokenBucket {
    tokens: f64,
    last_refill: Instant,
}

/// Each key gets its own bucket of `burst` tokens, refilled at `per_second`.
pub struct RateLimiter {
    buckets: Mutex<HashMap<CompactStr, TokenBucket>>,
    per_second: f64,
    burst: f64,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new(2.0, 10.0)
    }
}

impl RateLimiter {
    pub fn new(per_second: f64, burst: f64) -> Self {
        Self { buckets: Mutex::default(), per_second, burst }
    }

    /// Take a token, or return how long to wait for the next one.
    pub fn try_acquire(&self, key: &str) -> Result<(), Duration> {
        self.try_acquire_scaled(key, 1.0)
    }

    /// Like [`Self::try_acquire`], with the rate and burst multiplied by `scale`.
    pub(crate) fn try_acquire_scaled(&self, key: &str, scale: f64) -> Result<(), Duration> {
        let per_second = self.per_second * scale;
        let burst = self.burst * scale;
        let now = Instant::now();
        let mut buckets = self.buckets.lock();
        let bucket = buckets
            .entry(CompactStr::from(key))
            .or_insert(TokenBucket { tokens: burst, last_refill: now });
        let refill = now.duration_since(bucket.last_refill).as_secs_f64() * per_second;
        bucket.tokens = (bucket.tokens + refill).min(burst);
        bucket.last_refill = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            return Ok(());
        }
        // Wait slightly longer than needed so the retry finds a whole token.
        let wait = (1.0 - bucket.tokens) / per_second * 1.1;
        Err(Duration::try_from_secs_f64(wait).unwrap_or(Duration::from_secs(60)))
    }
}

/// Process-wide limit on command-session calls, set by `VTTOOL_RATE_LIMIT`
/// (calls per second) and `VTTOOL_BURST`.
pub(crate) static EXECUTOR_RATE_LIMITER: LazyLock<RateLimiter> = LazyLock::new(|| {
    let read = |name| std::env::var(name).ok().and_then(|value| value.parse::<u32>().ok());
    let per_second = read("VTTOOL_RATE_LIMIT").unwrap_or(20);
    let burst = read("VTTOOL_BURST").unwrap_or(per_second.max(5));
    RateLimiter::new(f64::from(per_second), f64::from(burst))
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhausting_one_key_leaves_others_and_hints_the_wait() {
        let limiter = RateLimiter::new(1.0, 2.0);
        assert_eq!(limiter.try_acquire("a"), Ok(()));
        assert_eq!(limiter.try_acquire("a"), Ok(()));
        let wait = limiter.try_acquire("a").unwrap_err();
        assert!(wait > Duration::from_millis(900) && wait <= Duration::from_millis(1_100), "{wait:?}");
        assert_eq!(limiter.try_acquire("b"), Ok(()));
    }

    #[test]
    fn scale_raises_burst_and_refill() {
        let limiter = RateLimiter::new(100.0, 1.0);
        for _ in 0..3 {
            assert_eq!(limiter.try_acquire_scaled("poll", 3.0), Ok(()));
        }
        let wait = limiter.try_acquire_scaled("poll", 3.0).unwrap_err();
        assert!(wait <= Duration::from_micros(3_700), "{wait:?}");
        std::thread::sleep(wait);
        assert_eq!(limiter.try_acquire_scaled("poll", 3.0), Ok(()));
    }

    #[test]
    fn zero_rate_reports_a_bounded_wait() {
        let limiter = RateLimiter::new(0.0, 0.0);
        assert_eq!(limiter.try_acquire("a"), Err(Duration::from_secs(60)));
    }
}
