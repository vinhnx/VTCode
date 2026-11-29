//! Tests for the file cache's byte-accounting ledger.

use super::*;
use serde_json::json;

#[tokio::test]
async fn replacing_a_key_subtracts_the_old_entry_exactly_once() {
    let cache = FileCache::new(8);
    // A second resident keeps the ledger above the replaced size so
    // saturating subtraction cannot hide a duplicate subtraction.
    let keeper = Arc::new(json!({ "keeper": "kkkkkkkkkkkkkkkkkkkk" }));
    let small = Arc::new(json!({ "data": "x" }));
    let large = Arc::new(json!({ "data": "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" }));
    let keeper_size = FileCache::estimate_value_size(&keeper);
    let small_size = FileCache::estimate_value_size(&small);
    let large_size = FileCache::estimate_value_size(&large);
    assert!(large_size > small_size && keeper_size > small_size, "asymmetric fixture sizes");

    cache.put_file_arc("keeper".to_owned(), keeper).await;
    cache.put_file_arc("key".to_owned(), small).await;
    cache.put_file_arc("key".to_owned(), large).await;

    let expected = keeper_size + large_size;
    let stats = cache.stats().await;
    assert_eq!(stats.file_entries, 2);
    assert_eq!(stats.file_size_bytes, expected);
    assert_eq!(stats.total_size_bytes, expected);
}

#[tokio::test]
async fn capacity_evictions_keep_the_ledger_in_sync() {
    // Capacity 2 (directory: 1) forces quick-cache to evict repeatedly.
    let cache = FileCache::new(2);
    for i in 0..6 {
        let value = Arc::new(json!({ "i": i, "pad": "padpadpadpadpadpadpadpad" }));
        cache.put_file_arc(format!("file-{i}"), value).await;
    }

    // Independently derive the expected total from what the cache actually holds.
    let actual: usize = cache.file_cache.iter().map(|(_, entry)| entry.size_bytes).sum();
    let stats = cache.stats().await;
    assert_eq!(stats.file_entries, cache.file_cache.len());
    assert_eq!(stats.file_size_bytes, actual);
    assert_eq!(stats.total_size_bytes, actual);
}

#[tokio::test]
async fn expired_entry_removes_its_bytes_from_the_ledger() {
    let cache = FileCache::new(4);
    let value = Arc::new(json!({ "data": "yyyyyyyyyyyyyyyyyyyyyyyyyyyy" }));
    cache.put_file_arc("key".to_owned(), value).await;
    cache.ttl_millis.store(0, Ordering::Relaxed);

    assert!(cache.get_file_arc("key").await.is_none());

    let stats = cache.stats().await;
    assert_eq!(stats.file_entries, 0);
    assert_eq!(stats.file_size_bytes, 0);
    assert_eq!(stats.total_size_bytes, 0);
    assert_eq!(stats.expired_evictions, 1);
}

#[tokio::test]
async fn accurate_ledger_drives_tiered_eviction() {
    let cache = FileCache::new(8);
    cache.set_capacity_limit(100);
    let file_value = Arc::new(json!({ "file": "ffffffff" }));
    let dir_value = Arc::new(json!({
        "dir": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
    }));
    cache.put_file_arc("f".to_owned(), file_value).await;
    cache.put_directory_arc("d".to_owned(), dir_value).await;

    let before = cache.stats().await;
    assert!(before.total_size_bytes > 100, "fixture must exceed the byte limit");
    assert!(before.file_size_bytes < 100, "file entries must fit under the limit");

    cache.check_pressure_and_evict().await;

    let after = cache.stats().await;
    assert_eq!(after.directory_entries, 0);
    assert_eq!(after.directory_size_bytes, 0);
    assert_eq!(after.file_entries, 1);
    assert_eq!(after.total_size_bytes, before.file_size_bytes);
}

#[tokio::test]
async fn file_and_directory_buckets_are_accounted_independently() {
    let cache = FileCache::new(4);
    let file_value = Arc::new(json!({ "f": "ffffffffffffffffffffffff" }));
    let dir_value = Arc::new(json!({ "d": "dddddddddddddddddddddddddddddddddddddddd" }));
    let file_size = FileCache::estimate_value_size(&file_value);
    let dir_size = FileCache::estimate_value_size(&dir_value);
    assert_ne!(file_size, dir_size, "asymmetric bucket fixtures");

    cache.put_file_arc("f".to_owned(), file_value).await;
    cache.put_directory_arc("d".to_owned(), dir_value).await;

    let stats = cache.stats().await;
    assert_eq!(stats.file_size_bytes, file_size);
    assert_eq!(stats.directory_size_bytes, dir_size);
    assert_eq!(stats.total_size_bytes, file_size + dir_size);
    assert_eq!(stats.entries, 2);
}
