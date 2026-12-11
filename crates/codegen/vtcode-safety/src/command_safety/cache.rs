//! Caching layer for command safety decisions.
//!
//! Caches safety decisions to avoid re-evaluating the same commands.
//! Implements LRU eviction when cache exceeds size limit.

use hashbrown::HashMap;
use parking_lot::Mutex;
use std::sync::Arc;

/// Cached safety decision
#[derive(Clone, Debug)]
pub struct CachedDecision {
    /// True if command is safe
    pub(crate) is_safe: bool,
    /// Reason for decision
    pub(crate) reason: String,
    /// Access count (for LRU)
    access_count: u64,
}

/// Thread-safe cache for command safety decisions
pub struct SafetyDecisionCache {
    cache: Arc<Mutex<HashMap<String, CachedDecision>>>,
    max_size: usize,
}

impl SafetyDecisionCache {
    /// Creates a new cache with given max size
    pub(crate) fn new(max_size: usize) -> Self {
        Self {
            cache: Arc::new(Mutex::new(HashMap::new())),
            max_size,
        }
    }

    /// Creates a default cache (1000 entries)
    pub fn default_cache() -> Self {
        Self::new(1000)
    }

    /// Gets a cached decision
    pub(crate) fn get(&self, command: &str) -> Option<CachedDecision> {
        let mut cache = self.cache.lock();
        if let Some(decision) = cache.get_mut(command) {
            decision.access_count += 1;
            // Clone the small decision under the lock; the clone is a
            // single String allocation, not a bulk copy.
            return Some(decision.clone());
        }
        None
    }

    /// Sets a cached decision
    pub(crate) fn put(&self, command: String, is_safe: bool, reason: String) {
        let mut cache = self.cache.lock();

        if cache.len() >= self.max_size
            && !cache.contains_key(&command)
            && let Some(least_used) = cache
                .iter()
                .min_by_key(|(_, decision)| decision.access_count)
                .map(|(k, _)| k.clone())
        {
            let _ = cache.remove(&least_used);
        }

        let _ = cache.insert(command, CachedDecision { is_safe, reason, access_count: 1 });
    }

    /// Clears all cached entries
    #[cfg(test)]
    fn clear(&self) {
        let mut cache = self.cache.lock();
        cache.clear();
    }

    /// Returns current cache size
    #[cfg(test)]
    fn size(&self) -> usize {
        let cache = self.cache.lock();
        cache.len()
    }

    /// Returns cache hit rate statistics
    #[cfg(test)]
    fn stats(&self) -> CacheStats {
        let cache = self.cache.lock();
        let total_accesses: u64 = cache.values().map(|d| d.access_count).sum();
        let entry_count = cache.len();

        CacheStats { entry_count, total_accesses }
    }
}

impl Clone for SafetyDecisionCache {
    fn clone(&self) -> Self {
        Self {
            cache: Arc::clone(&self.cache),
            max_size: self.max_size,
        }
    }
}

/// Cache statistics
#[cfg(test)]
#[derive(Debug, Clone)]
pub struct CacheStats {
    entry_count: usize,
    total_accesses: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_stores_and_retrieves() {
        let cache = SafetyDecisionCache::new(10);
        cache.put("git status".to_string(), true, "git status allowed".to_string());

        let decision = cache.get("git status");
        assert!(decision.is_some());
        assert!(decision.unwrap().is_safe);
    }

    #[test]
    fn cache_returns_none_for_missing_key() {
        let cache = SafetyDecisionCache::new(10);
        let decision = cache.get("missing");
        assert!(decision.is_none());
    }

    #[test]
    fn cache_tracks_access_count() {
        let cache = SafetyDecisionCache::new(10);
        cache.put("cmd".to_string(), true, "allowed".to_string());

        let d1 = cache.get("cmd").unwrap();
        assert_eq!(d1.access_count, 2);

        let d2 = cache.get("cmd").unwrap();
        assert_eq!(d2.access_count, 3);
    }

    #[test]
    fn cache_respects_max_size() {
        let cache = SafetyDecisionCache::new(3);

        cache.put("cmd1".to_string(), true, "allowed".to_string());
        cache.put("cmd2".to_string(), true, "allowed".to_string());
        cache.put("cmd3".to_string(), true, "allowed".to_string());

        assert_eq!(cache.size(), 3);

        // Adding a 4th entry should evict the least-used
        cache.put("cmd4".to_string(), true, "allowed".to_string());
        assert_eq!(cache.size(), 3);
    }

    #[test]
    fn cache_clears() {
        let cache = SafetyDecisionCache::new(10);
        cache.put("cmd".to_string(), true, "allowed".to_string());
        assert_eq!(cache.size(), 1);

        cache.clear();
        assert_eq!(cache.size(), 0);
    }

    #[test]
    fn cache_stats() {
        let cache = SafetyDecisionCache::new(10);
        cache.put("cmd1".to_string(), true, "allowed".to_string());
        cache.put("cmd2".to_string(), true, "allowed".to_string());

        let _d1 = cache.get("cmd1");
        let _d2 = cache.get("cmd2");
        let _d3 = cache.get("cmd2");

        let stats = cache.stats();
        assert_eq!(stats.entry_count, 2);
        assert_eq!(stats.total_accesses, 5); // 1+1 initial puts + 1+2 gets
    }
}
