//! Caching system for tool results

use super::types::{EnhancedCacheEntry, EnhancedCacheStats};
use quick_cache::sync::Cache;
use quick_cache::{DefaultHashBuilder, Lifecycle, UnitWeighter};
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::RwLock;

use crate::cache::estimate_json_size;
use vtcode_config::FileReadCacheConfig;

/// Value held by both the file and directory caches.
type CacheEntry = EnhancedCacheEntry<Arc<Value>>;

/// Reports the byte size of entries that `quick_cache` evicts, so the size
/// ledger can be kept in sync with what the cache actually holds.
#[derive(Clone, Copy)]
struct SizeAccountingLifecycle;

impl Lifecycle<String, CacheEntry> for SizeAccountingLifecycle {
    /// Accumulates evicted bytes for one insert; `usize::default()` is zero.
    type RequestState = usize;

    fn on_evict(&self, evicted_bytes: &mut Self::RequestState, _key: String, entry: CacheEntry) {
        *evicted_bytes = evicted_bytes.saturating_add(entry.size_bytes);
    }
}

/// Cache type shared by file and directory entries.
type AccountedCache = Cache<String, CacheEntry, UnitWeighter, DefaultHashBuilder, SizeAccountingLifecycle>;

/// Global file cache instance
pub static FILE_CACHE: LazyLock<FileCache> = LazyLock::new(|| FileCache::new(1000));

static FILE_READ_CACHE_CONFIG: LazyLock<RwLock<FileReadCacheConfig>> =
    LazyLock::new(|| RwLock::new(FileReadCacheConfig::default()));

/// Enhanced file cache with quick-cache for high-performance caching
///
/// Uses a `parking_lot::Mutex` for stats access — the critical sections contain
/// no `.await`, so the cheaper sync mutex avoids async-mutex overhead on the
/// hot get/put path.
/// Stores `Arc<Value>` internally for zero-copy cache hits.
/// See: <https://ratatui.rs/faq/>
pub struct FileCache {
    file_cache: Arc<AccountedCache>,
    directory_cache: Arc<AccountedCache>,
    stats: Arc<parking_lot::Mutex<EnhancedCacheStats>>,
    max_size_bytes: AtomicUsize,
    ttl_millis: AtomicU64,
}

impl FileCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            file_cache: Arc::new(Self::new_cache(capacity)),
            directory_cache: Arc::new(Self::new_cache(capacity / 2)),
            stats: Arc::new(parking_lot::Mutex::new(EnhancedCacheStats::default())),
            max_size_bytes: AtomicUsize::new(50 * 1024 * 1024), // 50MB default
            ttl_millis: AtomicU64::new(300_000),                // 5 minutes default
        }
    }

    fn new_cache(capacity: usize) -> AccountedCache {
        Cache::with(capacity, capacity as u64, UnitWeighter, DefaultHashBuilder::default(), SizeAccountingLifecycle)
    }

    #[inline]
    fn ttl(&self) -> Duration {
        Duration::from_millis(self.ttl_millis.load(Ordering::Relaxed))
    }

    #[inline]
    fn max_size_bytes(&self) -> usize {
        self.max_size_bytes.load(Ordering::Relaxed)
    }

    /// Get cached file content (clones the value for backwards compatibility)
    pub async fn get_file(&self, key: &str) -> Option<Value> {
        self.get_file_arc(key).await.map(|arc| (*arc).clone())
    }

    /// Get cached file content as Arc for zero-copy access
    pub(crate) async fn get_file_arc(&self, key: &str) -> Option<Arc<Value>> {
        let mut stats = self.stats.lock();

        if let Some(entry) = self.file_cache.get(key) {
            // Check if entry is still valid
            if entry.timestamp.elapsed() < self.ttl() {
                // Note: quick-cache handles access tracking automatically
                stats.hits += 1;
                return Some(Arc::clone(&entry.data));
            } else {
                // Entry expired, remove it
                let size = entry.size_bytes;
                self.file_cache.remove(key);
                stats.expired_evictions += 1;
                stats.file_entries = stats.file_entries.saturating_sub(1);
                stats.entries = stats.file_entries + stats.directory_entries;
                stats.total_size_bytes = stats.total_size_bytes.saturating_sub(size);
                stats.file_size_bytes = stats.file_size_bytes.saturating_sub(size);
            }
        }

        stats.misses += 1;
        None
    }

    /// Calculate byte size of a JSON value for cache tracking.
    /// Walks the Value tree without allocating, unlike the previous
    /// implementation that serialized to a temporary String.
    #[inline]
    fn estimate_value_size(value: &Value) -> usize {
        estimate_json_size(value) as usize
    }

    /// Reconcile the byte ledger after an insert under the stats lock.
    ///
    /// `quick_cache` 0.7.0 reports capacity evictions *and* same-key
    /// replacements through `on_evict` (`shard.rs::insert_existing`), so
    /// `evicted_bytes` is the only subtraction needed here.
    #[inline]
    fn apply_insert(
        stats: &mut EnhancedCacheStats,
        is_directory: bool,
        file_entries: usize,
        directory_entries: usize,
        inserted_bytes: usize,
        evicted_bytes: usize,
    ) {
        let size = if is_directory {
            &mut stats.directory_size_bytes
        } else {
            &mut stats.file_size_bytes
        };
        *size = size.saturating_sub(evicted_bytes);
        *size = size.saturating_add(inserted_bytes);

        stats.file_entries = file_entries;
        stats.directory_entries = directory_entries;
        stats.entries = file_entries + directory_entries;
        stats.total_size_bytes = stats.file_size_bytes.saturating_add(stats.directory_size_bytes);
    }

    /// Cache file content
    pub fn put_file(&self, key: String, value: Value) -> impl Future<Output = ()> + '_ {
        self.put_file_arc(key, Arc::new(value))
    }

    /// Cache file content with pre-wrapped Arc for zero-copy insertion
    pub(crate) async fn put_file_arc(&self, key: String, value: Arc<Value>) {
        let size_bytes = Self::estimate_value_size(&value);
        let entry = EnhancedCacheEntry::new(value, size_bytes);

        let mut stats = self.stats.lock();
        let directory_entries = stats.directory_entries;
        let mut evicted_bytes = 0;
        self.file_cache.insert_with_lifecycle(key, entry, &mut evicted_bytes);
        Self::apply_insert(&mut stats, false, self.file_cache.len(), directory_entries, size_bytes, evicted_bytes);
    }

    /// Get cached directory listing (clones for backwards compatibility)
    pub async fn get_directory(&self, key: &str) -> Option<Value> {
        self.get_directory_arc(key).await.map(|arc| (*arc).clone())
    }

    /// Get cached directory listing as Arc for zero-copy access
    pub(crate) async fn get_directory_arc(&self, key: &str) -> Option<Arc<Value>> {
        let mut stats = self.stats.lock();

        if let Some(entry) = self.directory_cache.get(key) {
            if entry.timestamp.elapsed() < self.ttl() {
                stats.hits += 1;
                return Some(Arc::clone(&entry.data));
            } else {
                let size = entry.size_bytes;
                self.directory_cache.remove(key);
                stats.expired_evictions += 1;
                stats.directory_entries = stats.directory_entries.saturating_sub(1);
                stats.entries = stats.file_entries + stats.directory_entries;
                stats.total_size_bytes = stats.total_size_bytes.saturating_sub(size);
                stats.directory_size_bytes = stats.directory_size_bytes.saturating_sub(size);
            }
        }

        stats.misses += 1;
        None
    }

    /// Cache directory listing
    pub fn put_directory(&self, key: String, value: Value) -> impl Future<Output = ()> + '_ {
        self.put_directory_arc(key, Arc::new(value))
    }

    /// Cache directory listing with pre-wrapped Arc
    pub(crate) async fn put_directory_arc(&self, key: String, value: Arc<Value>) {
        let size_bytes = Self::estimate_value_size(&value);
        let entry = EnhancedCacheEntry::new(value, size_bytes);

        let mut stats = self.stats.lock();
        let file_entries = stats.file_entries;
        let mut evicted_bytes = 0;
        self.directory_cache.insert_with_lifecycle(key, entry, &mut evicted_bytes);
        Self::apply_insert(&mut stats, true, file_entries, self.directory_cache.len(), size_bytes, evicted_bytes);
    }

    /// Get cache statistics
    pub async fn stats(&self) -> EnhancedCacheStats {
        self.stats.lock().clone()
    }

    /// Clear all caches
    pub async fn clear(&self) {
        self.file_cache.clear();
        self.directory_cache.clear();
        *self.stats.lock() = EnhancedCacheStats::default();
    }

    /// Get cache capacity information
    pub fn capacity(&self) -> (usize, usize) {
        (
            self.file_cache.capacity().try_into().unwrap_or(0),
            self.directory_cache.capacity().try_into().unwrap_or(0),
        )
    }

    /// Get current cache size
    pub fn len(&self) -> (usize, usize) {
        (self.file_cache.len(), self.directory_cache.len())
    }

    /// Check memory pressure and enforce limits with tiered eviction
    pub async fn check_pressure_and_evict(&self) {
        let mut stats = self.stats.lock();

        let current_size = stats.total_size_bytes;
        let max_size = self.max_size_bytes();

        if current_size > max_size {
            // Tier 1: Clear directory cache first (cheaper to rebuild)
            self.directory_cache.clear();
            stats.directory_entries = 0;
            stats.directory_size_bytes = 0;

            // Recalculate total
            stats.total_size_bytes = stats.file_size_bytes;
            stats.entries = stats.file_entries;

            // If still very over limit (e.g. 150%), clear everything
            if stats.total_size_bytes as f64 > max_size as f64 * 1.5 {
                self.file_cache.clear();
                stats.file_entries = 0;
                stats.file_size_bytes = 0;
                stats.total_size_bytes = 0;
                stats.entries = 0;
                stats.memory_evictions += 1;
            } else if stats.total_size_bytes > max_size {
                // Moderately over: clear file cache as safety measure
                self.file_cache.clear();
                stats.file_entries = 0;
                stats.file_size_bytes = 0;
                stats.total_size_bytes = 0;
                stats.entries = 0;
                stats.memory_evictions += 1;
            }
        } else if current_size as f64 > max_size as f64 * 0.9 {
            // Tier 3: Soft limit - proactive directory pruning
            self.directory_cache.clear();
            stats.directory_entries = 0;
            stats.directory_size_bytes = 0;
            stats.total_size_bytes = stats.file_size_bytes;
            stats.entries = stats.file_entries;
        }
    }

    /// Update cache policy from configuration
    pub(crate) fn apply_read_cache_config(&self, config: &FileReadCacheConfig) {
        self.max_size_bytes.store(config.max_size_bytes, Ordering::Relaxed);
        self.ttl_millis.store(config.ttl_secs.saturating_mul(1000), Ordering::Relaxed);
    }

    #[cfg(test)]
    /// Set explicit memory limit in bytes
    pub(crate) fn set_capacity_limit(&self, max_bytes: usize) {
        self.max_size_bytes.store(max_bytes, Ordering::Relaxed);
    }
}

/// Configure global file cache from optimization settings.
pub fn configure_file_cache(config: &FileReadCacheConfig) {
    *FILE_READ_CACHE_CONFIG.write() = config.clone();
    FILE_CACHE.apply_read_cache_config(config);
}

/// Get a clone of the current file read cache config
pub(crate) fn file_read_cache_config() -> FileReadCacheConfig {
    FILE_READ_CACHE_CONFIG.read().clone()
}

#[cfg(test)]
mod tests;
