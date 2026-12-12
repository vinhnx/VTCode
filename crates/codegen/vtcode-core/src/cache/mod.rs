//! Unified caching system for VT Code
//!
//! This module provides a consolidated caching framework that replaces
//! the multiple duplicate cache implementations throughout the codebase.
//!
//! Storage and recency order come from the `lru` crate (as in the
//! shell-tree, hot-tool, and system-prompt caches); this module adds TTL
//! (including pressure-tuned `reduce_ttl`), per-entry byte accounting,
//! and the `EvictionPolicy` surface on top. Policy mapping: `Lru`
//! promotes on get, `Fifo`/`TtlOnly` never promote (insertion order is
//! the eviction order), `Lfu` scans for the minimum access count on
//! eviction (the `lru` crate has no LFU mode and no production caller
//! uses it today).
//!
//! Uses interior mutability with a `parking_lot::RwLock` (no poisoning: a panic
//! inside a caller predicate must not disable the cache) to allow `&self` methods,
//! following the pattern from matklad's "Caches in Rust" article.

use anyhow::Result;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Default TTL for cache entries (2 minutes for memory-constrained environments)
pub const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(120);

/// Default maximum cache capacity (reduced from 10,000 to 1,000 for memory efficiency)
pub const DEFAULT_MAX_CACHE_CAPACITY: usize = 1_000;

/// Maximum number of items to return in context-limited operations
pub const MAX_CONTEXT_ITEMS: usize = 5;

/// Unified cache key trait for all cache types
pub trait CacheKey: Send + Sync + std::hash::Hash + Eq + Clone + 'static {
    fn to_cache_key(&self) -> String;
}

/// Unified cache value trait
pub trait CacheValue: Send + Sync + Clone + 'static {}

impl<T> CacheValue for T where T: Send + Sync + Clone + 'static {}

/// Cache statistics with consistent structure across all cache types
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub current_size: usize,
    pub max_size: usize,
    pub total_memory_bytes: u64,
}

/// Cache entry with metadata
#[derive(Debug, Clone)]
pub struct CacheEntry<V> {
    pub value: Arc<V>,
    pub created_at: SystemTime,
    pub last_accessed: SystemTime,
    pub access_count: u64,
    pub size_bytes: u64,
}

impl<V> CacheEntry<V> {
    pub fn new(value: V, size_bytes: u64) -> Self {
        Self::from_arc(Arc::new(value), size_bytes)
    }

    pub fn from_arc(value: Arc<V>, size_bytes: u64) -> Self {
        let now = SystemTime::now();
        Self {
            value,
            created_at: now,
            last_accessed: now,
            access_count: 1,
            size_bytes,
        }
    }

    pub fn mark_accessed(&mut self) {
        self.mark_accessed_at(SystemTime::now());
    }

    /// Record an access using an instant the caller already observed.
    ///
    /// A lookup needs the time both to check expiry and to stamp LRU metadata;
    /// taking it once avoids a second clock read on every cache hit.
    ///
    /// Recency is monotonic: a timestamp observed earlier in a concurrent lookup
    /// must not move an entry backwards in the LRU order when that lookup finally
    /// acquires the write lock (possibly after a newer access or a replacement).
    pub fn mark_accessed_at(&mut self, now: SystemTime) {
        self.last_accessed = self.last_accessed.max(now);
        self.access_count += 1;
    }

    pub fn is_expired(&self, ttl: Duration) -> bool {
        self.is_expired_at(ttl, SystemTime::now())
    }

    /// Expiry check against an already-observed instant.
    ///
    /// Bulk operations (eviction, pressure cleanup) evaluate many entries in
    /// one pass; reading the clock per entry would turn one O(n) walk into n
    /// clock reads. Callers take a single `SystemTime::now()` and thread it
    /// through instead.
    pub fn is_expired_at(&self, ttl: Duration, now: SystemTime) -> bool {
        now.duration_since(self.created_at).map(|age| age > ttl).unwrap_or(true)
    }
}

/// Unified cache backend with configurable eviction policies
///
/// Uses interior mutability via `RwLock` to allow `&self` methods,
/// enabling easier use in concurrent contexts without borrow checker conflicts.
pub struct UnifiedCache<K, V> {
    inner: RwLock<UnifiedCacheInner<K, V>>,
}

/// Internal state for `UnifiedCache`, protected by `RwLock`
struct UnifiedCacheInner<K, V> {
    entries: lru::LruCache<K, CacheEntry<V>, rustc_hash::FxBuildHasher>,
    max_size: usize,
    /// Configured TTL, kept so pressure tuning can set an absolute factor instead
    /// of compounding reductions on every observation.
    base_ttl: Duration,
    ttl: Duration,
    stats: CacheStats,
    eviction_policy: EvictionPolicy,
}

#[derive(Debug, Clone, Copy)]
pub enum EvictionPolicy {
    /// Least Recently Used
    Lru,
    /// Least Frequently Used
    Lfu,
    /// First In, First Out
    Fifo,
    /// Time-based expiration only
    TtlOnly,
}

impl<K, V> UnifiedCache<K, V>
where
    K: CacheKey,
    V: CacheValue,
{
    pub fn new(max_size: usize, ttl: Duration, eviction_policy: EvictionPolicy) -> Self {
        Self {
            inner: RwLock::new(UnifiedCacheInner {
                // Clamped to 1 so the crate's nonzero bound holds; a
                // max_size of 0 still rejects every insert in insert_entry.
                entries: lru::LruCache::with_hasher(
                    NonZeroUsize::new(max_size).unwrap_or(NonZeroUsize::MIN),
                    rustc_hash::FxBuildHasher,
                ),
                max_size,
                base_ttl: ttl,
                ttl,
                stats: CacheStats { max_size, ..Default::default() },
                eviction_policy,
            }),
        }
    }

    /// Get value from cache with zero-copy access by default.
    ///
    /// One brief write lock per lookup: `Lru` promotes via `get_mut`, the
    /// other policies use `peek_mut` so insertion order is preserved.
    /// Stats always count (the old read-first path skipped the increment
    /// whenever its best-effort `try_write` lost a race).
    pub fn get(&self, key: &K) -> Option<Arc<V>> {
        let mut inner = self.inner.write();
        let ttl = inner.ttl;
        let found = match inner.eviction_policy {
            EvictionPolicy::Lru => inner.entries.get_mut(key),
            _ => inner.entries.peek_mut(key),
        };
        match found {
            Some(entry) => {
                let now = SystemTime::now();
                if entry.is_expired_at(ttl, now) {
                    Self::remove_inner(&mut inner, key);
                    inner.stats.misses += 1;
                    None
                } else {
                    let value = Arc::clone(&entry.value);
                    entry.mark_accessed_at(now);
                    inner.stats.hits += 1;
                    Some(value)
                }
            }
            None => {
                inner.stats.misses += 1;
                None
            }
        }
    }

    /// Get owned value (explicitly clones when needed)
    pub fn get_owned(&self, key: &K) -> Option<V> {
        self.get(key).map(|arc| (*arc).clone())
    }

    /// Insert value into cache with automatic eviction
    pub fn insert(&self, key: K, value: V, size_bytes: u64) {
        self.insert_entry(key, CacheEntry::new(value, size_bytes));
    }

    /// Insert an already shared value without cloning its payload.
    pub fn insert_arc(&self, key: K, value: Arc<V>, size_bytes: u64) {
        self.insert_entry(key, CacheEntry::from_arc(value, size_bytes));
    }

    fn insert_entry(&self, key: K, entry: CacheEntry<V>) {
        let mut inner = self.inner.write();

        // A zero-capacity cache must remain bounded and reject all inserts.
        if inner.max_size == 0 {
            return;
        }

        let size_bytes = entry.size_bytes;

        // Replacements do not consume another capacity slot, so they must not
        // evict an unrelated entry when the cache is full. Resolve this before
        // the expired-entry sweep below: a replacement cannot create capacity
        // pressure, so scanning and pruning the whole table here would be a
        // full O(n) pass for no benefit. A replacement is a fresh write, so
        // it becomes newest under every policy: `Lru` promotes in place via
        // `get_mut`; the non-promoting policies pop and re-push (O(1)) so
        // the slot moves to the newest end instead of staying preferred
        // eviction fodder with a fresh TTL.
        if matches!(inner.eviction_policy, EvictionPolicy::Lru) {
            if let Some(current) = inner.entries.get_mut(&key) {
                let previous = std::mem::replace(current, entry);
                inner.stats.total_memory_bytes = inner.stats.total_memory_bytes.saturating_sub(previous.size_bytes);
                inner.stats.current_size = inner.entries.len();
                inner.stats.total_memory_bytes = inner.stats.total_memory_bytes.saturating_add(size_bytes);
                return;
            }
        } else if let Some((stored_key, previous)) = inner.entries.pop_entry(&key) {
            let _fitted = inner.entries.push(stored_key, entry);
            debug_assert!(_fitted.is_none(), "re-push into the freed slot cannot evict");
            inner.stats.total_memory_bytes = inner.stats.total_memory_bytes.saturating_sub(previous.size_bytes);
            inner.stats.current_size = inner.entries.len();
            inner.stats.total_memory_bytes = inner.stats.total_memory_bytes.saturating_add(size_bytes);
            return;
        }

        // New entries need room, so prune expired ones before checking
        // capacity. One clock read is shared by the whole pass instead of one
        // per entry — repeated inserts would otherwise pay an n × n syscall
        // factor as the cache fills.
        Self::remove_expired_entries_inner(&mut inner);

        // Evict exactly one entry if at capacity. For `Lru`/`Fifo`/`TtlOnly`
        // the crate's `push` eviction is the policy (recency order for Lru,
        // insertion order for the non-promoting policies); `Lfu` pre-evicts
        // the minimum-access-count entry by scan, since the crate has no
        // LFU mode. (The old batch-10% sort existed to amortize O(n log n)
        // scans; O(1) push eviction makes batching pointless.)
        if inner.entries.len() >= inner.max_size && matches!(inner.eviction_policy, EvictionPolicy::Lfu) {
            Self::evict_batch_inner(&mut inner, 1);
        }
        let evicted = inner.entries.push(key, entry);
        if let Some((_, evicted_entry)) = evicted {
            inner.stats.evictions += 1;
            inner.stats.total_memory_bytes = inner.stats.total_memory_bytes.saturating_sub(evicted_entry.size_bytes);
        }
        inner.stats.current_size = inner.entries.len();
        inner.stats.total_memory_bytes = inner.stats.total_memory_bytes.saturating_add(size_bytes);
    }

    /// Remove expired entries based on TTL, taking the clock once for the pass.
    fn remove_expired_entries_inner(inner: &mut UnifiedCacheInner<K, V>) {
        let ttl = inner.ttl;
        let now = SystemTime::now();
        Self::remove_entries_where_inner(inner, |_, entry| entry.is_expired_at(ttl, now));
    }

    /// Remove matching entries, returning the number removed. Matching keys
    /// are cloned once each so they can be popped after iteration ends.
    fn remove_entries_where_inner<F>(inner: &mut UnifiedCacheInner<K, V>, mut predicate: F) -> usize
    where
        F: FnMut(&K, &CacheEntry<V>) -> bool,
    {
        let keys_to_remove: Vec<K> = inner
            .entries
            .iter()
            .filter(|(key, entry)| predicate(key, entry))
            .map(|(key, _)| key.clone())
            .collect();
        let removed = keys_to_remove.len();
        for key in &keys_to_remove {
            Self::remove_inner(inner, key);
        }
        removed
    }

    /// Evict `count` entries based on the eviction policy.
    ///
    /// `Lru`/`Fifo`/`TtlOnly` pop from the crate's LRU end (recency order
    /// for Lru, insertion order for the non-promoting policies). `Lfu`
    /// scans for the minimum access count per eviction — pressure-path
    /// only, and no production caller uses the policy today.
    fn evict_batch_inner(inner: &mut UnifiedCacheInner<K, V>, count: usize) -> usize {
        let mut removed = 0usize;
        while removed < count {
            let victim = match inner.eviction_policy {
                EvictionPolicy::Lfu => inner
                    .entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.access_count)
                    .map(|(key, _)| key.clone())
                    .and_then(|key| inner.entries.pop(&key).map(|entry| (key, entry))),
                _ => inner.entries.pop_lru(),
            };
            match victim {
                Some((_, evicted_entry)) => {
                    inner.stats.total_memory_bytes =
                        inner.stats.total_memory_bytes.saturating_sub(evicted_entry.size_bytes);
                    removed += 1;
                }
                None => break,
            }
        }
        inner.stats.evictions += removed as u64;
        inner.stats.current_size = inner.entries.len();
        removed
    }

    fn remove_inner(inner: &mut UnifiedCacheInner<K, V>, key: &K) {
        if let Some(entry) = inner.entries.pop(key) {
            inner.stats.total_memory_bytes = inner.stats.total_memory_bytes.saturating_sub(entry.size_bytes);
            inner.stats.current_size = inner.entries.len();
        }
    }

    /// Get cache statistics (returns owned clone)
    pub fn stats(&self) -> CacheStats {
        self.inner.read().stats.clone()
    }

    /// Clear all entries
    pub fn clear(&self) {
        let mut inner = self.inner.write();
        inner.entries.clear();
        inner.stats.current_size = 0;
        inner.stats.total_memory_bytes = 0;
    }

    /// Remove a single cache entry by exact key.
    pub fn remove(&self, key: &K) {
        let mut inner = self.inner.write();
        Self::remove_inner(&mut inner, key);
    }

    /// Get current size
    pub fn len(&self) -> usize {
        self.inner.read().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Invalidate cache entries matching a key prefix (selective eviction)
    /// This replaces the old "clear entire cache" behavior with granular eviction
    ///
    /// # Example
    /// ```ignore
    /// cache.invalidate_prefix("grep_file:/workspace/src/");
    /// // Only removes entries for that specific file, not entire cache
    /// ```
    pub fn invalidate_prefix(&self, prefix: &str) {
        self.remove_where(|key| key.to_cache_key().starts_with(prefix));
    }

    /// Invalidate entries for a specific target path (e.g., file path)
    /// This is a convenience wrapper for file-based invalidation
    ///
    /// # Example
    /// ```ignore
    /// cache.invalidate_path("/workspace/src/main.rs");
    /// // Removes all cache entries related to this file
    /// ```
    pub fn invalidate_path(&self, path: &str) {
        self.invalidate_prefix(&format!("{path}:"));
    }

    /// Invalidate cache entries matching a key suffix (selective eviction)
    ///
    /// # Example
    /// ```ignore
    /// cache.invalidate_suffix(":/workspace/src/main.rs");
    /// // Only removes entries for that specific file
    /// ```
    pub fn invalidate_suffix(&self, suffix: &str) {
        self.remove_where(|key| key.to_cache_key().ends_with(suffix));
    }

    /// Invalidate cache entries containing a substring (selective eviction)
    ///
    /// # Example
    /// ```ignore
    /// cache.invalidate_containing("/workspace/src/main.rs");
    /// // Removes entries where the cache key contains this path
    /// ```
    pub fn invalidate_containing(&self, substring: &str) {
        self.remove_where(|key| key.to_cache_key().contains(substring));
    }

    /// Remove all entries that satisfy a predicate.
    ///
    /// Returns the number of removed entries. Matches are collected first
    /// (one key clone per removed entry) so predicates never run while the
    /// map is being mutated.
    pub fn remove_where<F>(&self, mut predicate: F) -> usize
    where
        F: FnMut(&K) -> bool,
    {
        let mut inner = self.inner.write();

        Self::remove_entries_where_inner(&mut inner, |key, _| predicate(key))
    }

    /// Get total memory used by cache in bytes
    pub fn total_memory_bytes(&self) -> u64 {
        self.inner.read().stats.total_memory_bytes
    }

    /// Estimate entry cost in bytes (for memory-aware decisions)
    /// This is a heuristic based on entry metadata
    pub fn estimate_entry_cost(entry: &CacheEntry<V>) -> u64 {
        // Base: entry metadata + overhead
        let base_overhead: u64 = 100; // Approximate Arc, SystemTime, etc.
        let value_size = entry.size_bytes;
        base_overhead + value_size
    }

    /// Set the effective TTL to `factor` times the *configured* TTL.
    ///
    /// Idempotent by design: pressure is observed repeatedly (e.g. once per turn),
    /// so multiplying the current TTL on every call would shrink it geometrically
    /// toward zero and leave no way to recover when pressure subsides. A factor of
    /// `1.0` restores the original TTL. Factors are clamped to `[0, 1]`; a
    /// non-finite factor leaves the current TTL unchanged.
    pub fn reduce_ttl(&self, factor: f64) -> Duration {
        let mut inner = self.inner.write();
        if !factor.is_finite() {
            return inner.ttl;
        }
        let factor = factor.clamp(0.0, 1.0);
        // `Duration::mul_f64(1.0)` can panic for a near-`Duration::MAX` base
        // because `u64::MAX as f64` rounds past the representable limit. Return
        // the configured value directly so the restore contract is exact.
        inner.ttl = if factor >= 1.0 {
            inner.base_ttl
        } else {
            inner.base_ttl.mul_f64(factor)
        };
        inner.ttl
    }

    /// TTL this cache was configured with, before any pressure tuning.
    pub fn base_ttl(&self) -> Duration {
        self.inner.read().base_ttl
    }

    /// Evict entries under memory pressure (aggressive cleanup)
    ///
    /// When memory pressure increases:
    /// 1. Remove all expired entries first
    /// 2. Evict according to the configured policy until the live entry count
    ///    reaches `floor(live_count * (100 - percent) / 100)`.
    ///
    /// Percentages are clamped to 100. The return count includes expired entries;
    /// expiration does not increment the eviction statistic.
    pub fn evict_under_pressure(&self, target_reduction_percent: u32) -> usize {
        let mut inner = self.inner.write();

        // Clamp percentage to 0-100
        let target_percent = std::cmp::min(100, target_reduction_percent);

        // Remove expired entries first (most efficient cleanup)
        let expired_before = inner.entries.len();
        Self::remove_expired_entries_inner(&mut inner);
        let expired_removed = expired_before - inner.entries.len();

        // Calculate target size
        let current_size = inner.entries.len();
        let target_size = (current_size * (100 - target_percent) as usize) / 100;

        expired_removed + Self::evict_batch_inner(&mut inner, current_size - target_size)
    }

    /// Evict `floor(entry_count * percent / 100)` entries using the configured policy.
    /// Percentages are clamped to 100. Returns the number of entries removed.
    pub fn clear_least_used(&self, percent_to_clear: u32) -> usize {
        let mut inner = self.inner.write();

        let percent = std::cmp::min(100, percent_to_clear);
        let entries_to_remove = (inner.entries.len() * percent as usize) / 100;

        Self::evict_batch_inner(&mut inner, entries_to_remove)
    }

    /// Get entries sorted by "usefulness" (access count and recency)
    /// Higher score = more useful (keep these)
    pub fn entries_by_usefulness(&self) -> Vec<(K, CacheEntry<V>)> {
        let inner = self.inner.read();

        let now = SystemTime::now();
        let mut entries: Vec<(K, CacheEntry<V>, u64)> = inner
            .entries
            .iter()
            .map(|(k, entry)| {
                // Score = access_count * recency_factor
                let age_secs = now.duration_since(entry.last_accessed).unwrap_or_default().as_secs();

                // Recency factor: recent entries get higher score
                let recency_factor = std::cmp::max(1_u64, 3600 / (age_secs + 1));
                let usefulness_score = entry.access_count * recency_factor;

                (k.clone(), entry.clone(), usefulness_score)
            })
            .collect();

        // Sort by usefulness descending (highest first)
        entries.sort_by_key(|(_, _, score)| std::cmp::Reverse(*score));
        entries.into_iter().map(|(k, e, _)| (k, e)).collect()
    }
}

/// Helper function to estimate JSON value size without allocation
pub fn estimate_json_size(value: &serde_json::Value) -> u64 {
    match value {
        serde_json::Value::Null => 4,
        serde_json::Value::Bool(_) => 5,
        serde_json::Value::Number(n) => n.to_string().len() as u64,
        serde_json::Value::String(s) => s.len() as u64,
        serde_json::Value::Array(arr) => arr
            .iter()
            .map(estimate_json_size)
            .fold(0u64, |acc, size| acc.saturating_add(size)),
        serde_json::Value::Object(obj) => obj
            .iter()
            .map(|(k, v)| (k.len() as u64).saturating_add(estimate_json_size(v)).saturating_add(3)) // +3 for quotes and colon
            .fold(0u64, |acc, size| acc.saturating_add(size)),
    }
}

/// Helper function to create cache key from serializable data
pub fn create_cache_key<T: Serialize>(data: &T) -> Result<String> {
    let json_bytes = serde_json::to_vec(data)?;

    // Use a simple hash function instead of blake3 to avoid dependency
    let mut hash = 0u64;
    for (i, byte) in json_bytes.iter().enumerate() {
        hash = hash.wrapping_mul(31).wrapping_add(*byte as u64);
        hash = hash.rotate_left((i % 64) as u32);
    }

    Ok(format!("{hash:016x}"))
}

/// Context-aware cache that limits results to MAX_CONTEXT_ITEMS
pub struct ContextAwareCache<K, V> {
    inner: UnifiedCache<K, V>,
}

impl<K, V> ContextAwareCache<K, V>
where
    K: CacheKey,
    V: CacheValue,
{
    pub fn new(max_size: usize, ttl: Duration, eviction_policy: EvictionPolicy) -> Self {
        Self {
            inner: UnifiedCache::new(max_size, ttl, eviction_policy),
        }
    }

    /// Get results with automatic context limitation
    pub fn get_context_limited<F>(&self, keys: &[K], mut process_fn: F) -> Vec<V>
    where
        F: FnMut(&K) -> Option<V>,
    {
        let mut results = Vec::with_capacity(MAX_CONTEXT_ITEMS.min(keys.len()));
        let mut overflow_count = 0;

        for key in keys {
            if results.len() >= MAX_CONTEXT_ITEMS {
                overflow_count += 1;
                continue;
            }

            if let Some(value) = self.inner.get(key) {
                results.push((*value).clone());
            } else if let Some(value) = process_fn(key) {
                // Cache the result for future use
                let size = size_of_val(&value) as u64;
                self.inner.insert(key.clone(), value.clone(), size);
                results.push(value);
            }
        }

        // Add overflow indication if needed
        if overflow_count > 0 {
            // This would need to be handled by the caller to add overflow indication
            // For now, we just limit the results
        }

        results
    }

    pub fn stats(&self) -> CacheStats {
        self.inner.stats()
    }
}

#[cfg(test)]
mod eviction_tests;

#[cfg(test)]
mod tests;
