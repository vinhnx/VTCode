use super::*;

const HOUR: Duration = Duration::from_secs(3600);

fn insert(cache: &UnifiedCache<&'static str, &'static str>, key: &'static str, size_bytes: u64) {
    cache.insert(key, Arc::new(key), size_bytes);
}

/// Inserted in the order b, d, a, c and then read in the order a, c, d, b, so
/// eviction by insertion order would pick a different victim.
fn read_cache() -> UnifiedCache<&'static str, &'static str> {
    let cache = UnifiedCache::new(4, HOUR);
    for (key, size_bytes) in [("b", 23), ("d", 41), ("a", 11), ("c", 37)] {
        insert(&cache, key, size_bytes);
    }
    for key in ["a", "c", "d", "b"] {
        assert!(cache.get(&key).is_some());
    }
    cache
}

fn expire(cache: &UnifiedCache<&'static str, &'static str>, keys: &[&'static str]) {
    let mut inner = cache.inner.write();
    for key in keys {
        inner.entries.peek_mut(key).expect("entry to expire").created_at = SystemTime::UNIX_EPOCH;
    }
}

fn assert_remaining(cache: &UnifiedCache<&'static str, &'static str>, keys: &[&str], bytes: u64, evictions: u64) {
    let mut remaining: Vec<_> = cache.inner.read().entries.iter().map(|(key, _)| *key).collect();
    remaining.sort_unstable();
    assert_eq!(remaining, keys);
    let stats = cache.stats();
    assert_eq!((stats.current_size, stats.total_memory_bytes, stats.evictions), (keys.len(), bytes, evictions));
}

#[test]
fn lookups_share_the_value_and_count_hits_and_misses() {
    let cache = UnifiedCache::new(10, HOUR);
    let value = Arc::new("shared".to_string());
    cache.insert("key", Arc::clone(&value), 6);

    assert!(Arc::ptr_eq(&cache.get(&"key").expect("hit"), &value));
    assert!(cache.get(&"key").is_some());
    assert!(cache.get(&"absent").is_none());

    let stats = cache.stats();
    assert_eq!((stats.hits, stats.misses), (2, 1));
}

#[test]
fn a_full_cache_evicts_only_the_least_recently_used_entry() {
    let cache = read_cache();
    insert(&cache, "new", 53);
    assert_remaining(&cache, &["b", "c", "d", "new"], 154, 1);
}

#[test]
fn a_replacement_neither_evicts_nor_sweeps_expired_entries() {
    let cache = read_cache();
    expire(&cache, &["a"]);
    insert(&cache, "b", 30);
    assert_remaining(&cache, &["a", "b", "c", "d"], 119, 0);
    assert!(cache.get(&"a").is_none(), "an expired entry is never returned");
    assert_remaining(&cache, &["b", "c", "d"], 108, 0);
}

#[test]
fn inserting_removes_expired_entries_before_evicting() {
    let cache = read_cache();
    expire(&cache, &["a", "c"]);
    insert(&cache, "new", 53);
    assert_remaining(&cache, &["b", "d", "new"], 117, 0);
}

#[test]
fn expiry_is_exclusive_at_the_limit_and_fails_closed_on_clock_skew() {
    let created_at = SystemTime::now();
    let entry = CacheEntry { value: Arc::new(()), created_at, size_bytes: 0 };
    let ttl = Duration::from_secs(5);
    assert!(!entry.is_expired_at(ttl, created_at + ttl));
    assert!(entry.is_expired_at(ttl, created_at + Duration::from_secs(6)));
    assert!(entry.is_expired_at(ttl, created_at - Duration::from_secs(1)));
}

#[test]
fn removal_by_key_releases_only_matching_values() {
    let cache = read_cache();
    assert_eq!(cache.remove_where(|key| matches!(*key, "a" | "c")), 2);
    assert_remaining(&cache, &["b", "d"], 64, 0);
    cache.remove(&"b");
    assert_remaining(&cache, &["d"], 41, 0);
    assert_eq!(cache.remove_where(|key| *key == "absent"), 0);
}

#[test]
fn pressure_removes_expired_entries_then_rounds_the_live_target_down() {
    let cache = read_cache();
    expire(&cache, &["a"]);
    // Expired a, then two of the three live entries: c and d.
    assert_eq!(cache.evict_under_pressure(50), 3);
    assert_remaining(&cache, &["b"], 23, 2);

    let cache = read_cache();
    expire(&cache, &["a"]);
    assert_eq!(cache.evict_under_pressure(0), 1);
    assert_remaining(&cache, &["b", "c", "d"], 101, 0);
    assert_eq!(cache.evict_under_pressure(150), 3, "more than 100 percent empties the cache");
    assert_remaining(&cache, &[], 0, 3);
}

/// A poisoned lock used to turn later writes into silent no-ops.
#[test]
fn a_panicking_predicate_does_not_disable_the_cache() {
    let cache = UnifiedCache::new(10, HOUR);
    insert(&cache, "before", 10);

    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cache.remove_where(|_| panic!("predicate failure"));
    }));
    assert!(outcome.is_err(), "the panic must reach the caller");

    insert(&cache, "after", 20);
    assert_remaining(&cache, &["after", "before"], 30, 0);
}
