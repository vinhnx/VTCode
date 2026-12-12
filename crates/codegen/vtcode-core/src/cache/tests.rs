use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TestKey(String);

impl CacheKey for TestKey {
    fn to_cache_key(&self) -> String {
        self.0.clone()
    }
}

#[test]
fn test_cache_basic_operations() {
    let cache = UnifiedCache::new(10, DEFAULT_CACHE_TTL, EvictionPolicy::Lru);
    let key = TestKey("test".into());
    let value: String = "test_value".into();

    // Insert and retrieve
    cache.insert(key.clone(), value.clone(), 100);
    assert_eq!(*cache.get(&key).unwrap(), value);

    // Check stats
    let stats = cache.stats();
    assert_eq!(stats.hits, 1);
    assert_eq!(stats.misses, 0);
    assert_eq!(stats.current_size, 1);
}

#[test]
fn insert_arc_preserves_value_arc_and_statistics() {
    let cache = UnifiedCache::new(10, DEFAULT_CACHE_TTL, EvictionPolicy::Lru);
    let key = TestKey("arc".into());
    let value = Arc::new("shared value".to_string());

    cache.insert_arc(key.clone(), Arc::clone(&value), value.len() as u64);

    let cached = cache.get(&key).expect("inserted value should be cached");
    assert!(Arc::ptr_eq(&cached, &value));
    assert_eq!(cache.stats().total_memory_bytes, value.len() as u64);
}

#[test]
fn replacing_entry_updates_memory_statistics() {
    let cache = UnifiedCache::new(10, DEFAULT_CACHE_TTL, EvictionPolicy::Lru);
    let key = TestKey("replacement".into());

    cache.insert(key.clone(), "small".to_string(), 5);
    cache.insert(key, "larger replacement".to_string(), 18);

    let stats = cache.stats();
    assert_eq!(stats.current_size, 1);
    assert_eq!(stats.total_memory_bytes, 18);
}

#[test]
fn replacing_entry_at_capacity_does_not_evict() {
    let cache = UnifiedCache::new(1, DEFAULT_CACHE_TTL, EvictionPolicy::Lru);
    let key = TestKey("replacement".into());

    cache.insert(key.clone(), "old".to_string(), 3);
    cache.insert(key.clone(), "new value".to_string(), 9);

    assert_eq!(cache.get_owned(&key).as_deref(), Some("new value"));
    let stats = cache.stats();
    assert_eq!(stats.current_size, 1);
    assert_eq!(stats.evictions, 0);
    assert_eq!(stats.total_memory_bytes, 9);
}

#[test]
fn overflow_insert_evicts_exactly_one_entry_at_large_capacity() {
    // Pins the deliberate single-eviction contract (the hand-rolled cache
    // batch-evicted max/10 per overflow insert; at capacity 4 both were 1,
    // so only a large capacity can distinguish them).
    let cache: UnifiedCache<TestKey, i32> = UnifiedCache::new(100, Duration::from_secs(3600), EvictionPolicy::Lru);
    for i in 0..100 {
        cache.insert(TestKey(format!("k{i}")), i, 1);
    }
    assert_eq!(cache.len(), 100);
    cache.insert(TestKey("overflow".into()), -1, 1);
    assert_eq!(cache.len(), 100, "occupancy stays at capacity, not capacity-batch+1");
    assert_eq!(cache.stats().evictions, 1);
    cache.insert(TestKey("overflow2".into()), -2, 1);
    assert_eq!(cache.stats().evictions, 2);
}

#[test]
fn replacement_under_fifo_and_ttlonly_becomes_newest() {
    // A replacement is a fresh write with a fresh TTL: under the
    // non-promoting policies it must move to the newest end, not keep
    // its stale slot as preferred eviction fodder.
    for policy in [EvictionPolicy::Fifo, EvictionPolicy::TtlOnly] {
        let cache: UnifiedCache<TestKey, i32> = UnifiedCache::new(3, Duration::from_secs(3600), policy);
        cache.insert(TestKey("a".into()), 1, 1);
        cache.insert(TestKey("b".into()), 2, 1);
        cache.insert(TestKey("c".into()), 3, 1);
        cache.insert(TestKey("a".into()), 10, 1); // replace a
        cache.insert(TestKey("d".into()), 4, 1); // evicts oldest: b
        assert_eq!(cache.get_owned(&TestKey("a".into())), Some(10), "{policy:?} replacement survives");
        assert_eq!(cache.get_owned(&TestKey("b".into())), None, "{policy:?} oldest evicted");
        assert_eq!(cache.get_owned(&TestKey("c".into())), Some(3));
    }
}

#[test]
fn zero_capacity_cache_rejects_entries() {
    let cache = UnifiedCache::new(0, DEFAULT_CACHE_TTL, EvictionPolicy::Lru);

    cache.insert(TestKey("rejected".into()), "value".to_string(), 5);

    assert_eq!(cache.len(), 0);
    assert_eq!(cache.total_memory_bytes(), 0);
    assert_eq!(cache.stats().evictions, 0);
}

#[test]
fn expiry_against_explicit_instant_is_boundary_safe_and_fails_closed_on_clock_skew() {
    let entry = CacheEntry::new("value".to_string(), 5);
    let ttl = Duration::from_secs(5);
    let created = entry.created_at;

    assert!(!entry.is_expired_at(ttl, created + Duration::from_secs(4)));
    assert!(!entry.is_expired_at(ttl, created + Duration::from_secs(5)));
    assert!(entry.is_expired_at(ttl, created + Duration::from_secs(6)));
    // A now earlier than creation (skew) must not extend the entry's life.
    assert!(entry.is_expired_at(ttl, created - Duration::from_secs(1)));
}

#[test]
fn mark_accessed_at_uses_the_supplied_instant_and_increments_the_count() {
    let mut entry = CacheEntry::new("value".to_string(), 5);
    let observed = entry.created_at + Duration::from_secs(7);
    entry.last_accessed = entry.created_at;

    entry.mark_accessed_at(observed);
    assert_eq!(entry.last_accessed, observed);
    assert_eq!(entry.access_count, 2);

    entry.mark_accessed_at(observed + Duration::from_secs(1));
    assert_eq!(entry.last_accessed, observed + Duration::from_secs(1));
    assert_eq!(entry.access_count, 3);
}

#[test]
fn mark_accessed_at_never_moves_recency_backwards() {
    let mut entry = CacheEntry::new("value".to_string(), 5);
    let newer = entry.created_at + Duration::from_secs(9);
    entry.mark_accessed_at(newer);
    let stale = entry.created_at + Duration::from_secs(3);

    // A hit that observed the clock earlier but reached the write lock
    // later (racing with a newer hit or a replacement) must not demote it.
    entry.mark_accessed_at(stale);

    assert_eq!(entry.last_accessed, newer);
    assert_eq!(entry.access_count, 3);
}

#[test]
fn test_cache_expiration() {
    let cache = UnifiedCache::new(10, Duration::from_millis(100), EvictionPolicy::Lru);
    let key = TestKey("test".into());
    let value: String = "test_value".into();

    cache.insert(key.clone(), value, 100);
    assert!(cache.get(&key).is_some());

    // Wait for expiration
    std::thread::sleep(Duration::from_millis(150));
    assert!(cache.get(&key).is_none());
}

#[test]
fn test_context_limited_cache() {
    let cache = ContextAwareCache::new(100, DEFAULT_CACHE_TTL, EvictionPolicy::Lru);
    let keys: Vec<TestKey> = (0..10).map(|i| TestKey(i.to_string())).collect();

    let results = cache.get_context_limited(&keys, |key| Some(format!("value_{}", key.0)));

    // Should be limited to MAX_CONTEXT_ITEMS (5)
    assert_eq!(results.len(), MAX_CONTEXT_ITEMS);
    assert_eq!(results[0], "value_0");
    assert_eq!(results[4], "value_4");
}

#[test]
fn test_pressure_aware_total_memory() {
    let cache = UnifiedCache::new(10, DEFAULT_CACHE_TTL, EvictionPolicy::Lru);

    // Insert three entries with known sizes
    cache.insert(TestKey("k1".into()), "v1".to_string(), 100);
    cache.insert(TestKey("k2".into()), "v2".to_string(), 200);
    cache.insert(TestKey("k3".into()), "v3".to_string(), 300);

    // Total should be 600 bytes
    assert_eq!(cache.total_memory_bytes(), 600);
}

#[test]
fn pressure_ttl_is_idempotent_and_recoverable() {
    let cache: UnifiedCache<TestKey, String> = UnifiedCache::new(10, Duration::from_secs(300), EvictionPolicy::Lru);

    assert_eq!(cache.base_ttl(), Duration::from_secs(300));
    assert_eq!(cache.reduce_ttl(0.4), Duration::from_secs(120));
    // Sustained pressure at the same level must not compound toward zero.
    assert_eq!(cache.reduce_ttl(0.4), Duration::from_secs(120));
    assert_eq!(cache.reduce_ttl(0.1), Duration::from_secs(30));
    // Recovery when pressure subsides.
    assert_eq!(cache.reduce_ttl(1.0), Duration::from_secs(300));
}

#[test]
fn pressure_ttl_clamps_out_of_range_factors_and_ignores_non_finite() {
    let cache: UnifiedCache<TestKey, String> = UnifiedCache::new(10, Duration::from_secs(300), EvictionPolicy::Lru);
    assert_eq!(cache.reduce_ttl(0.5), Duration::from_secs(150));

    // Non-finite factors leave the current TTL alone (no panic, no reset).
    assert_eq!(cache.reduce_ttl(f64::NAN), Duration::from_secs(150));
    assert_eq!(cache.reduce_ttl(f64::INFINITY), Duration::from_secs(150));
    // Out-of-range factors clamp to the documented [0, 1] interval.
    assert_eq!(cache.reduce_ttl(-1.0), Duration::ZERO);
    assert_eq!(cache.reduce_ttl(2.0), Duration::from_secs(300));
}

#[test]
fn pressure_ttl_restore_never_panics_for_max_duration() {
    let cache: UnifiedCache<TestKey, String> = UnifiedCache::new(1, Duration::MAX, EvictionPolicy::Lru);
    assert_eq!(cache.reduce_ttl(0.5), Duration::from_secs(1 << 63));
    assert_eq!(cache.reduce_ttl(1.0), Duration::MAX);
}

#[test]
fn test_pressure_aware_evict_under_pressure() {
    let cache: UnifiedCache<TestKey, String> = UnifiedCache::new(20, Duration::from_secs(3600), EvictionPolicy::Lru);

    // Insert 10 entries
    for i in 0..10 {
        cache.insert(TestKey(format!("key_{i}")), format!("value_{i}"), 100);
    }

    assert_eq!(cache.len(), 10);

    // Evict to 50% (remove 5 entries)
    let removed = cache.evict_under_pressure(50);
    assert_eq!(removed, 5);
    assert_eq!(cache.len(), 5);
}

#[test]
fn test_pressure_aware_clear_least_used() {
    let cache: UnifiedCache<TestKey, String> = UnifiedCache::new(20, Duration::from_secs(3600), EvictionPolicy::Lru);

    // Insert 10 entries
    for i in 0..10 {
        cache.insert(TestKey(format!("key_{i}")), format!("value_{i}"), 100);
    }

    // Access some entries to mark them as used
    let _ = cache.get(&TestKey("key_0".into()));
    let _ = cache.get(&TestKey("key_1".into()));

    assert_eq!(cache.len(), 10);

    // Clear 30% least used
    let removed = cache.clear_least_used(30);
    assert!(removed <= 4, "Should remove ~3 entries (30% of 10)");
    assert!(cache.len() >= 6, "Should have ~7 entries left");
}

#[test]
fn test_pressure_aware_entries_by_usefulness() {
    let cache: UnifiedCache<TestKey, String> = UnifiedCache::new(20, Duration::from_secs(3600), EvictionPolicy::Lru);

    // Insert and access entries with different patterns
    cache.insert(TestKey("hot".into()), "value".to_string(), 100);
    cache.insert(TestKey("cold".into()), "value".to_string(), 100);
    cache.insert(TestKey("warm".into()), "value".to_string(), 100);

    // Access "hot" multiple times
    for _ in 0..5 {
        let _ = cache.get(&TestKey("hot".into()));
    }

    // Access "warm" once
    let _ = cache.get(&TestKey("warm".into()));

    // "cold" is never accessed after insert

    let usefulness = cache.entries_by_usefulness();
    assert_eq!(usefulness.len(), 3);

    // "hot" should be first (most useful)
    assert_eq!(usefulness[0].0.0, "hot");
}

#[test]
fn test_pressure_aware_estimate_entry_cost() {
    let entry = CacheEntry::new("test_value".to_string(), 1000);
    let cost = UnifiedCache::<TestKey, String>::estimate_entry_cost(&entry);

    // Cost should be at least the value size + overhead
    assert!(cost >= 1000);
    assert!(cost <= 1200); // Should be close to 1100 (1000 + 100 overhead)
}

/// A panic inside a caller-supplied predicate unwinds while the write lock is
/// held. The cache must keep serving every operation afterwards: a poisoned
/// lock used to turn all writes into silent no-ops while reads still hit, so
/// the cache looked alive but never stored anything again and reported an
/// empty size.
#[test]
fn a_panicking_predicate_does_not_disable_later_writes_or_stats() {
    let cache = UnifiedCache::new(10, DEFAULT_CACHE_TTL, EvictionPolicy::Lru);
    cache.insert(TestKey("before".into()), "kept".to_string(), 10);

    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cache.remove_where(|_| panic!("predicate failure"));
    }));
    assert!(outcome.is_err(), "the predicate panic must propagate to the caller");

    assert_eq!(cache.len(), 1, "size must stay observable after the panic");
    assert_eq!(cache.stats().current_size, 1);
    assert_eq!(*cache.get(&TestKey("before".into())).expect("existing entry survives"), "kept");

    cache.insert(TestKey("after".into()), "stored".to_string(), 20);
    assert_eq!(*cache.get(&TestKey("after".into())).expect("writes still work"), "stored");
    assert_eq!(cache.len(), 2);

    cache.remove(&TestKey("before".into()));
    assert_eq!(cache.len(), 1, "removal still works");
    cache.clear();
    assert!(cache.is_empty(), "clear still works");
}
