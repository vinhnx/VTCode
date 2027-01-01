//! A bounded LRU cache whose entries also expire by age.
//!
//! Storage and recency order come from the `lru` crate; this module adds the
//! expiry time, per-entry byte accounting, and eviction under memory pressure.
//! The lock is a `parking_lot::RwLock`, which does not poison: a panic inside a
//! caller's predicate must not disable the cache.

use parking_lot::RwLock;
use std::hash::Hash;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// How long an entry stays valid.
pub(crate) const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(120);

/// Counters of one cache.
#[derive(Debug, Clone, Default)]
pub struct CacheStats {
    pub hits: u64,
    pub(crate) misses: u64,
    pub(crate) evictions: u64,
    pub current_size: usize,
    pub(crate) total_memory_bytes: u64,
}

struct CacheEntry<V> {
    value: Arc<V>,
    created_at: SystemTime,
    size_bytes: u64,
}

impl<V> CacheEntry<V> {
    /// A clock that moved backwards counts as expired.
    fn is_expired_at(&self, ttl: Duration, now: SystemTime) -> bool {
        now.duration_since(self.created_at).map_or(true, |age| age > ttl)
    }
}

/// Least-recently-used cache with an expiry time.
pub struct UnifiedCache<K, V> {
    inner: RwLock<Inner<K, V>>,
}

struct Inner<K, V> {
    entries: lru::LruCache<K, CacheEntry<V>, rustc_hash::FxBuildHasher>,
    ttl: Duration,
    stats: CacheStats,
}

impl<K: Hash + Eq + Clone, V> Inner<K, V> {
    fn remove(&mut self, key: &K) {
        if let Some(entry) = self.entries.pop(key) {
            self.stats.total_memory_bytes = self.stats.total_memory_bytes.saturating_sub(entry.size_bytes);
        }
    }

    /// Remove matching entries and return how many there were.
    fn remove_where(&mut self, mut matches: impl FnMut(&K, &CacheEntry<V>) -> bool) -> usize {
        let keys: Vec<K> = self
            .entries
            .iter()
            .filter(|(key, entry)| matches(key, entry))
            .map(|(key, _)| key.clone())
            .collect();
        for key in &keys {
            self.remove(key);
        }
        keys.len()
    }

    fn remove_expired(&mut self) -> usize {
        let (ttl, now) = (self.ttl, SystemTime::now());
        self.remove_where(|_, entry| entry.is_expired_at(ttl, now))
    }
}

impl<K: Hash + Eq + Clone, V> UnifiedCache<K, V> {
    /// Create a cache that holds at least one entry and at most `max_size`.
    pub(crate) fn new(max_size: usize, ttl: Duration) -> Self {
        Self {
            inner: RwLock::new(Inner {
                entries: lru::LruCache::with_hasher(
                    NonZeroUsize::new(max_size).unwrap_or(NonZeroUsize::MIN),
                    rustc_hash::FxBuildHasher,
                ),
                ttl,
                stats: CacheStats::default(),
            }),
        }
    }

    pub(crate) fn get(&self, key: &K) -> Option<Arc<V>> {
        let mut inner = self.inner.write();
        let ttl = inner.ttl;
        match inner.entries.get(key) {
            Some(entry) if !entry.is_expired_at(ttl, SystemTime::now()) => {
                let value = Arc::clone(&entry.value);
                inner.stats.hits += 1;
                Some(value)
            }
            _ => {
                inner.remove(key);
                inner.stats.misses += 1;
                None
            }
        }
    }

    /// Insert a value, evicting the least recently used entry when full.
    pub(crate) fn insert(&self, key: K, value: Arc<V>, size_bytes: u64) {
        let mut inner = self.inner.write();
        // A replacement needs no extra room, so it neither sweeps nor evicts.
        let replaces = inner.entries.contains(&key);
        if !replaces {
            inner.remove_expired();
        }
        let entry = CacheEntry { value, created_at: SystemTime::now(), size_bytes };
        if let Some((_, displaced)) = inner.entries.push(key, entry) {
            inner.stats.total_memory_bytes = inner.stats.total_memory_bytes.saturating_sub(displaced.size_bytes);
            inner.stats.evictions += u64::from(!replaces);
        }
        inner.stats.total_memory_bytes = inner.stats.total_memory_bytes.saturating_add(size_bytes);
    }

    pub(crate) fn stats(&self) -> CacheStats {
        let inner = self.inner.read();
        CacheStats {
            current_size: inner.entries.len(),
            ..inner.stats.clone()
        }
    }

    pub(crate) fn remove(&self, key: &K) {
        self.inner.write().remove(key);
    }

    /// Remove every entry whose key matches and return how many there were.
    pub(crate) fn remove_where(&self, mut matches: impl FnMut(&K) -> bool) -> usize {
        self.inner.write().remove_where(|key, _| matches(key))
    }

    pub(crate) fn total_memory_bytes(&self) -> u64 {
        self.inner.read().stats.total_memory_bytes
    }

    /// Remove expired entries, then the least recently used `percent` of the
    /// rest. Returns how many entries were removed in total.
    pub(crate) fn evict_under_pressure(&self, percent: usize) -> usize {
        let mut inner = self.inner.write();
        let expired = inner.remove_expired();
        let live = inner.entries.len();
        let evicted = live - live * 100usize.saturating_sub(percent) / 100;
        for _ in 0..evicted {
            if let Some((_, entry)) = inner.entries.pop_lru() {
                inner.stats.total_memory_bytes = inner.stats.total_memory_bytes.saturating_sub(entry.size_bytes);
            }
        }
        inner.stats.evictions += evicted as u64;
        expired + evicted
    }
}

/// Helper function to estimate JSON value size without allocation
pub(crate) fn estimate_json_size(value: &serde_json::Value) -> u64 {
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

#[cfg(test)]
mod tests;
