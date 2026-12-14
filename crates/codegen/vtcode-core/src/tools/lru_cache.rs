//! LRU cache with TTL enforcement and observability hooks.
//!
//! Provides a production-ready cache for tool results, pattern data, and LLM responses.
//! Includes metrics collection and optional logging.
//!
//! The LRU bookkeeping itself is the `lru` crate (already a workspace
//! dependency, used by the shell-tree, hot-tool, search-runtime, gatekeeper,
//! and system-prompt caches); this module is the async facade over it that
//! adds TTL, stats, and observer callbacks. That keeps the public API —
//! `LruCache`, `CacheStats`, `CacheObserver` — stable for consumers while
//! promotion/eviction stays O(1) inside the crate.

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

// Arc brings shared ownership of cached values
/// Cache entry with TTL tracking.
#[derive(Debug)]
struct CacheEntry<V> {
    value: Arc<V>,
    inserted_at: Instant,
    accessed_at: Instant,
    access_count: u64,
}

impl<V> CacheEntry<V> {
    #[inline]
    fn is_expired(&self, ttl: Duration) -> bool {
        self.inserted_at.elapsed() > ttl
    }

    #[inline]
    fn update_access(&mut self) {
        self.accessed_at = Instant::now();
        self.access_count += 1;
    }
}

/// Statistics about cache performance.
#[derive(Clone, Copy, Debug, Default)]
pub struct CacheStats {
    /// Total hit count across all entries.
    pub hits: u64,
    /// Total miss count.
    pub misses: u64,
    /// Total evictions due to capacity.
    pub evictions: u64,
    /// Total expirations.
    pub expirations: u64,
}

impl CacheStats {
    /// Hit rate as percentage (0.0 to 100.0).
    #[inline]
    pub fn hit_rate(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            (self.hits as f64 / total as f64) * 100.0
        }
    }
}

/// Observability hook for cache events.
#[async_trait::async_trait]
pub trait CacheObserver: Send + Sync {
    async fn on_hit(&self, key: &str, access_count: u64);
    async fn on_miss(&self, key: &str);
    async fn on_evict(&self, key: &str, reason: EvictionReason);
}

/// Why an entry was evicted.
#[derive(Clone, Debug, Copy, PartialEq, Eq)]
pub enum EvictionReason {
    Capacity,
    Expired,
    Manual,
}

/// Noop observer (default).
pub struct NoopObserver;

#[async_trait::async_trait]
impl CacheObserver for NoopObserver {
    async fn on_hit(&self, _: &str, _: u64) {}
    async fn on_miss(&self, _: &str) {}
    async fn on_evict(&self, _: &str, _: EvictionReason) {}
}

/// LRU cache with TTL, capacity limits, and observability.
///
/// Backed by `lru::LruCache` behind a brief `parking_lot` lock. The sync
/// lock follows the vtcode rule for short critical sections: sections here
/// are single map operations with no awaits (observer callbacks and stats
/// updates run after the guard drops), so a sync lock guard never crosses
/// an `.await`. Stats are atomics, so no second lock exists at all.
pub struct LruCache<V> {
    /// TTL for all entries (from insertion, as before).
    ttl: Duration,
    /// Entries + recency order, one brief sync lock.
    state: parking_lot::RwLock<lru::LruCache<String, CacheEntry<V>, rustc_hash::FxBuildHasher>>,
    hits: AtomicU64,
    misses: AtomicU64,
    evictions: AtomicU64,
    expirations: AtomicU64,
    /// Observability hook.
    observer: Arc<dyn CacheObserver>,
}

impl<V: Send + Sync> LruCache<V> {
    /// Create a new cache with capacity and TTL.
    ///
    /// `capacity` is clamped to at least 1: the `lru` crate requires a
    /// nonzero capacity, and a zero-capacity cache could only ever hold
    /// the single most-recent entry under the old hand-rolled logic too.
    pub fn new(capacity: usize, ttl: Duration) -> Self {
        Self::with_observer(capacity, ttl, Arc::new(NoopObserver))
    }

    /// Create a cache with a custom observer.
    pub fn with_observer(capacity: usize, ttl: Duration, observer: Arc<dyn CacheObserver>) -> Self {
        Self {
            ttl,
            state: parking_lot::RwLock::new(lru::LruCache::with_hasher(
                NonZeroUsize::new(capacity).unwrap_or(NonZeroUsize::MIN),
                rustc_hash::FxBuildHasher,
            )),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            evictions: AtomicU64::new(0),
            expirations: AtomicU64::new(0),
            observer,
        }
    }

    /// Get a value from the cache.
    pub async fn get(&self, key: &str) -> Option<Arc<V>> {
        // Perform all state mutations under a single lock acquisition.
        enum GetOutcome<V> {
            Hit { value: Arc<V>, access_count: u64 },
            Miss,
            Expired,
        }

        let outcome = {
            let mut state = self.state.write();

            // `get_mut` promotes to most-recently-used inside the crate.
            match state.get_mut(key) {
                Some(entry) if entry.is_expired(self.ttl) => {
                    state.pop(key);
                    GetOutcome::Expired
                }
                Some(entry) => {
                    let value = Arc::clone(&entry.value);
                    let access_count = entry.access_count;
                    entry.update_access();
                    GetOutcome::Hit { value, access_count }
                }
                None => GetOutcome::Miss,
            }
        };

        // Handle observer callbacks outside the state lock: an observer that
        // reads stats (or any callback that awaits slow work) must not stall
        // behind the guard held for its own call. Stats are atomics and are
        // incremented before the callback so observers see current counts.
        match outcome {
            GetOutcome::Hit { value, access_count } => {
                self.hits.fetch_add(1, Ordering::Relaxed);
                self.observer.on_hit(key, access_count).await;
                Some(value)
            }
            GetOutcome::Expired => {
                self.expirations.fetch_add(1, Ordering::Relaxed);
                self.misses.fetch_add(1, Ordering::Relaxed);
                self.observer.on_evict(key, EvictionReason::Expired).await;
                None
            }
            GetOutcome::Miss => {
                self.misses.fetch_add(1, Ordering::Relaxed);
                self.observer.on_miss(key).await;
                None
            }
        }
    }

    /// Get a value as an owned clone from the cache (compatibility helper).
    pub async fn get_owned(&self, key: &str) -> Option<V>
    where
        V: Clone,
    {
        self.get(key).await.map(|arc| V::clone(&arc))
    }

    /// Alias to return `Arc<V>` explicitly (clarifies intent).
    pub async fn get_arc(&self, key: &str) -> Option<Arc<V>> {
        self.get(key).await
    }

    /// Insert a value into the cache.
    pub async fn insert(&self, key: String, value: V) {
        self.insert_arc(key, Arc::new(value)).await;
    }

    /// Insert an Arc-wrapped value into the cache to avoid extra cloning.
    pub async fn insert_arc(&self, key: String, value: Arc<V>) {
        let capacity_evicted = {
            let mut state = self.state.write();
            let entry = CacheEntry {
                value: Arc::clone(&value),
                inserted_at: Instant::now(),
                accessed_at: Instant::now(),
                access_count: 0,
            };

            // `push` returns the replaced entry for an existing key, or the
            // capacity-evicted LRU entry for a new key at capacity.
            match state.push(key.clone(), entry) {
                Some((old_key, _)) if old_key != key => Some(old_key),
                _ => None,
            }
        };

        // Avoid awaiting external observer hooks while cache lock is held.
        // Increment first so observers see current stats, matching `get`.
        if let Some(evicted_key) = capacity_evicted {
            self.evictions.fetch_add(1, Ordering::Relaxed);
            self.observer.on_evict(&evicted_key, EvictionReason::Capacity).await;
        }
    }

    /// Remove a specific key.
    pub async fn remove(&self, key: &str) -> Option<Arc<V>> {
        let removed = { self.state.write().pop(key).map(|e| e.value) };

        if removed.is_some() {
            self.observer.on_evict(key, EvictionReason::Manual).await;
        }
        removed
    }

    /// Clear all entries and reset statistics.
    pub async fn clear(&self) {
        self.state.write().clear();
        for counter in [&self.hits, &self.misses, &self.evictions, &self.expirations] {
            counter.store(0, Ordering::Relaxed);
        }
    }

    /// Get current cache statistics.
    pub async fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            evictions: self.evictions.load(Ordering::Relaxed),
            expirations: self.expirations.load(Ordering::Relaxed),
        }
    }

    /// Get number of entries in cache (including expired-not-yet-pruned).
    pub async fn len(&self) -> usize {
        self.state.read().len()
    }

    /// Check if cache is empty.
    pub async fn is_empty(&self) -> bool {
        self.state.read().is_empty()
    }

    /// Get all keys in cache (excluding expired).
    pub async fn keys(&self) -> Vec<String> {
        self.state
            .read()
            .iter()
            .filter(|(_, entry)| !entry.is_expired(self.ttl))
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// Remove expired entries.
    pub async fn prune_expired(&self) {
        let expired = {
            let mut state = self.state.write();
            let expired: Vec<String> = state
                .iter()
                .filter(|(_, entry)| entry.is_expired(self.ttl))
                .map(|(key, _)| key.clone())
                .collect();
            for key in &expired {
                state.pop(key);
            }
            expired
        };

        if expired.is_empty() {
            return;
        }

        self.expirations.fetch_add(expired.len() as u64, Ordering::Relaxed);
        for key in &expired {
            self.observer.on_evict(key, EvictionReason::Expired).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[tokio::test]
    async fn test_basic_operations() {
        let cache: LruCache<String> = LruCache::new(3, Duration::from_secs(60));

        cache.insert_arc("a".into(), Arc::new("value_a".into())).await;
        cache.insert_arc("b".into(), Arc::new("value_b".into())).await;

        assert_eq!(cache.get("a").await.map(|v| (*v).clone()), Some("value_a".into()));
        assert_eq!(cache.get("b").await.map(|v| (*v).clone()), Some("value_b".into()));
        assert_eq!(cache.get("c").await, None);
    }

    #[tokio::test]
    async fn test_capacity_eviction() {
        let cache: LruCache<i32> = LruCache::new(2, Duration::from_secs(60));

        cache.insert("a".into(), 1).await;
        cache.insert("b".into(), 2).await;
        cache.insert("c".into(), 3).await; // Should evict "a"

        assert_eq!(cache.get("a").await, None);
        assert_eq!(cache.get("b").await.map(|v| *v), Some(2));
        assert_eq!(cache.get("c").await.map(|v| *v), Some(3));
    }

    #[tokio::test]
    async fn test_get_promotes_and_zero_capacity_clamps_to_one() {
        let cache: LruCache<String> = LruCache::new(2, Duration::from_secs(60));
        cache.insert_arc("a".into(), Arc::new("va".into())).await;
        cache.insert_arc("b".into(), Arc::new("vb".into())).await;
        assert!(cache.get("a").await.is_some(), "access promotes a to most-recently-used");
        cache.insert_arc("c".into(), Arc::new("vc".into())).await;
        assert_eq!(cache.get("b").await, None, "b was least-recently-used and is evicted");
        assert!(cache.get("a").await.is_some());

        let clamped: LruCache<String> = LruCache::new(0, Duration::from_secs(60));
        clamped.insert_arc("only".into(), Arc::new("v".into())).await;
        assert_eq!(clamped.len().await, 1);
        clamped.insert_arc("second".into(), Arc::new("w".into())).await;
        assert_eq!(clamped.len().await, 1, "clamped capacity still bounds to one entry");
        assert_eq!(clamped.get("only").await, None, "first entry evicted by the swap");
        assert!(clamped.get("second").await.is_some());
    }

    #[tokio::test]
    async fn test_ttl_expiration() {
        let cache: LruCache<String> = LruCache::new(10, Duration::from_millis(50));

        cache.insert_arc("a".into(), Arc::new("value".into())).await;
        assert_eq!(cache.get("a").await.map(|v| (*v).clone()), Some("value".into()));

        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(cache.get("a").await, None);
    }

    #[tokio::test]
    async fn test_stats() {
        let cache: LruCache<String> = LruCache::new(10, Duration::from_secs(60));

        cache.insert_arc("a".into(), Arc::new("value".into())).await;
        cache.get("a").await; // hit
        cache.get("b").await; // miss

        let stats = cache.stats().await;
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.misses, 1);
    }

    #[tokio::test]
    async fn test_prune_expired() {
        let cache: LruCache<i32> = LruCache::new(10, Duration::from_millis(50));

        cache.insert("a".into(), 1).await;
        cache.insert("b".into(), 2).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        cache.prune_expired().await;

        assert_eq!(cache.len().await, 0);
    }

    #[tokio::test]
    async fn insert_arc_avoids_clone() {
        let cache = LruCache::new(2, Duration::from_secs(60));
        let v = Arc::new(42);
        cache.insert_arc("k1".to_string(), Arc::clone(&v)).await;
        let got = cache.get("k1").await;
        assert_eq!(got.unwrap().as_ref(), &42);
    }

    /// Observer that reads the cache stats from inside its own callback.
    /// Under the old shape (`stats` write guard held across the observer
    /// await) the read inside `on_hit`/`on_miss` deadlocks; the timeout in
    /// the test turns that hang into a failure instead of a stuck suite.
    struct StatsReadingObserver {
        cache: std::sync::OnceLock<Arc<LruCache<String>>>,
        hits_seen: AtomicU64,
        misses_seen: AtomicU64,
        expirations_seen: AtomicU64,
        evictions_seen: AtomicU64,
    }

    impl StatsReadingObserver {
        fn new() -> Self {
            Self {
                cache: std::sync::OnceLock::new(),
                hits_seen: AtomicU64::new(0),
                misses_seen: AtomicU64::new(0),
                expirations_seen: AtomicU64::new(0),
                evictions_seen: AtomicU64::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl CacheObserver for StatsReadingObserver {
        async fn on_hit(&self, _: &str, _: u64) {
            if let Some(cache) = self.cache.get() {
                let seen = cache.stats().await.hits;
                self.hits_seen.store(seen, Ordering::SeqCst);
            }
        }

        async fn on_miss(&self, _: &str) {
            if let Some(cache) = self.cache.get() {
                let seen = cache.stats().await.misses;
                self.misses_seen.store(seen, Ordering::SeqCst);
            }
        }

        async fn on_evict(&self, _: &str, reason: EvictionReason) {
            if let Some(cache) = self.cache.get() {
                let stats = cache.stats().await;
                let seen = match reason {
                    EvictionReason::Expired => stats.expirations,
                    EvictionReason::Capacity => stats.evictions,
                    EvictionReason::Manual => 0,
                };
                if reason == EvictionReason::Expired {
                    self.expirations_seen.store(seen, Ordering::SeqCst);
                } else if reason == EvictionReason::Capacity {
                    self.evictions_seen.store(seen, Ordering::SeqCst);
                }
            }
        }
    }

    #[tokio::test]
    async fn observer_callbacks_run_outside_stats_lock() {
        let observer = Arc::new(StatsReadingObserver::new());
        let cache = Arc::new(LruCache::with_observer(10, Duration::from_secs(60), observer.clone()));
        let _ = observer.cache.set(Arc::clone(&cache));

        cache.insert_arc("a".into(), Arc::new("value".into())).await;

        let hit = tokio::time::timeout(Duration::from_secs(5), cache.get("a"))
            .await
            .expect("on_hit must not deadlock on the stats lock");
        assert_eq!(hit.map(|v| (*v).clone()), Some("value".into()));
        assert_eq!(observer.hits_seen.load(Ordering::SeqCst), 1, "on_hit sees the increment");

        let miss = tokio::time::timeout(Duration::from_secs(5), cache.get("missing"))
            .await
            .expect("on_miss must not deadlock on the stats lock");
        assert_eq!(miss, None);
        assert_eq!(observer.misses_seen.load(Ordering::SeqCst), 1, "on_miss sees the increment");

        // Expired path: on_evict(Expired) must also run outside the stats
        // lock and observe the expirations increment.
        let exp_observer = Arc::new(StatsReadingObserver::new());
        let exp_cache = Arc::new(LruCache::with_observer(10, Duration::from_millis(50), exp_observer.clone()));
        let _ = exp_observer.cache.set(Arc::clone(&exp_cache));
        exp_cache.insert_arc("stale".into(), Arc::new("value".into())).await;
        tokio::time::sleep(Duration::from_millis(80)).await;
        let expired = tokio::time::timeout(Duration::from_secs(5), exp_cache.get("stale"))
            .await
            .expect("on_evict must not deadlock on the stats lock");
        assert_eq!(expired, None);
        assert_eq!(exp_observer.expirations_seen.load(Ordering::SeqCst), 1, "on_evict(Expired) sees the increment");

        // Capacity eviction: on_evict(Capacity) sees the evictions increment.
        let cap_observer = Arc::new(StatsReadingObserver::new());
        let cap_cache = Arc::new(LruCache::with_observer(1, Duration::from_secs(60), cap_observer.clone()));
        let _ = cap_observer.cache.set(Arc::clone(&cap_cache));
        tokio::time::timeout(Duration::from_secs(5), cap_cache.insert("a".into(), "1".to_string()))
            .await
            .expect("capacity insert must not deadlock");
        tokio::time::timeout(Duration::from_secs(5), cap_cache.insert("b".into(), "2".to_string()))
            .await
            .expect("capacity eviction callback must not deadlock"); // evicts "a"
        assert_eq!(cap_observer.evictions_seen.load(Ordering::SeqCst), 1, "on_evict(Capacity) sees the increment");

        // Bulk prune: expirations increment lands before the callbacks.
        let prune_observer = Arc::new(StatsReadingObserver::new());
        let prune_cache = Arc::new(LruCache::with_observer(10, Duration::from_millis(50), prune_observer.clone()));
        let _ = prune_observer.cache.set(Arc::clone(&prune_cache));
        prune_cache.insert("x".into(), "1".to_string()).await;
        prune_cache.insert("y".into(), "2".to_string()).await;
        tokio::time::sleep(Duration::from_millis(80)).await;
        tokio::time::timeout(Duration::from_secs(5), prune_cache.prune_expired())
            .await
            .expect("prune callbacks must not deadlock");
        assert_eq!(prune_observer.expirations_seen.load(Ordering::SeqCst), 2, "prune on_evict sees the increment");
    }

    #[derive(Debug, Clone)]
    enum CacheOp {
        Insert(u8, u32),
        Get(u8),
        Remove(u8),
    }

    fn cache_op_strategy() -> impl Strategy<Value = CacheOp> {
        prop_oneof![
            (0u8..6, any::<u32>()).prop_map(|(key, value)| CacheOp::Insert(key, value)),
            (0u8..6).prop_map(CacheOp::Get),
            (0u8..6).prop_map(CacheOp::Remove),
        ]
    }

    fn cache_key(index: u8) -> String {
        format!("k{index}")
    }

    /// Per-operation observable trace: (op result, len, hits, misses, evictions).
    type CacheTrace = Vec<(Option<u32>, usize, u64, u64, u64)>;

    fn oracle_trace(capacity: usize, ops: &[CacheOp]) -> (CacheTrace, Vec<String>) {
        let mut entries: Vec<(String, u32)> = Vec::new();
        let (mut hits, mut misses, mut evictions) = (0u64, 0u64, 0u64);
        let mut trace = Vec::new();
        for op in ops {
            let result = match *op {
                CacheOp::Insert(index, value) => {
                    let key = cache_key(index);
                    if let Some(pos) = entries.iter().position(|(k, _)| *k == key) {
                        entries.remove(pos);
                    }
                    entries.push((key, value));
                    if entries.len() > capacity {
                        entries.remove(0);
                        evictions += 1;
                    }
                    None
                }
                CacheOp::Get(index) => {
                    let key = cache_key(index);
                    match entries.iter().position(|(k, _)| *k == key) {
                        Some(pos) => {
                            let (k, v) = entries.remove(pos);
                            entries.push((k, v));
                            hits += 1;
                            Some(v)
                        }
                        None => {
                            misses += 1;
                            None
                        }
                    }
                }
                CacheOp::Remove(index) => {
                    let key = cache_key(index);
                    entries.iter().position(|(k, _)| *k == key).map(|pos| entries.remove(pos).1)
                }
            };
            trace.push((result, entries.len(), hits, misses, evictions));
        }
        let mut keys: Vec<String> = entries.into_iter().map(|(k, _)| k).collect();
        keys.sort();
        (trace, keys)
    }

    proptest! {
        /// Model-based invariant: the async LRU facade must match a plain
        /// recency-ordered oracle on results, length, and stats after every
        /// operation (the long TTL keeps expiry out of the model).
        #[test]
        fn prop_lru_cache_matches_oracle(
            capacity in 1usize..=4,
            ops in proptest::collection::vec(cache_op_strategy(), 0..48),
        ) {
            let (expected_trace, expected_keys) = oracle_trace(capacity, &ops);
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("current-thread runtime");
            let (actual_trace, actual_keys) = runtime.block_on(async {
                let cache: LruCache<u32> = LruCache::new(capacity, Duration::from_secs(3600));
                let mut trace = Vec::new();
                for op in &ops {
                    let result = match *op {
                        CacheOp::Insert(index, value) => {
                            cache.insert(cache_key(index), value).await;
                            None
                        }
                        CacheOp::Get(index) => cache.get(&cache_key(index)).await.map(|v| *v),
                        CacheOp::Remove(index) => cache.remove(&cache_key(index)).await.map(|v| *v),
                    };
                    let stats = cache.stats().await;
                    trace.push((result, cache.len().await, stats.hits, stats.misses, stats.evictions));
                }
                let mut keys = cache.keys().await;
                keys.sort();
                (trace, keys)
            });
            prop_assert_eq!(actual_trace, expected_trace);
            prop_assert_eq!(actual_keys, expected_keys);
        }
    }
}
