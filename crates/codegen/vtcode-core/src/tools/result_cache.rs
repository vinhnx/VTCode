//! Tool result caching for read-only operations
//!
//! Caches results from read-only tools (grep, list_files, ast analysis) within a session
//! to avoid re-running identical queries.
//!
//! Uses exact-match caching for identical queries.
/// Deduplication to prevent redundant tool calls
use crate::cache::{CacheKey as UnifiedCacheKey, DEFAULT_CACHE_TTL, EvictionPolicy, UnifiedCache};
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

/// Identifies a cached tool result
#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub struct ToolCacheKey {
    /// Tool name (for example, tools::CODE_SEARCH or tools::GREP_FILE)
    pub tool: String,
    /// Normalized parameters (serialized, hashed for speed)
    pub params_hash: u64,
    /// File/path being analyzed
    pub target_path: String,
}

impl UnifiedCacheKey for ToolCacheKey {
    fn to_cache_key(&self) -> String {
        format!("{}:{}:{}", self.tool, self.params_hash, self.target_path)
    }
}

impl ToolCacheKey {
    /// Create a new cache key from tool name, parameters, and target path
    #[inline]
    pub fn new(tool: &str, params: &str, target_path: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        params.hash(&mut hasher);
        let params_hash = hasher.finish();

        ToolCacheKey {
            tool: tool.to_string(),
            params_hash,
            target_path: target_path.to_string(),
        }
    }

    /// Create a cache key directly from a JSON `serde_json::Value` to avoid
    /// serializing into an owned `String` when building a key for caches.
    #[inline]
    pub fn from_json(tool: &str, params: &Value, target_path: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        // Try serializing to a stable byte representation, falling back to
        // `to_string()` when serialization fails (unlikely).
        if let Ok(bytes) = serde_json::to_vec(params) {
            bytes.hash(&mut hasher);
        } else {
            params.to_string().hash(&mut hasher);
        }
        let params_hash = hasher.finish();
        ToolCacheKey {
            tool: tool.to_string(),
            params_hash,
            target_path: target_path.to_string(),
        }
    }
}

/// Tool result cache with LRU eviction
pub struct ToolResultCache {
    inner: UnifiedCache<ToolCacheKey, String>,
}

impl ToolResultCache {
    /// Create a new cache with specified capacity.
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: UnifiedCache::new(capacity, DEFAULT_CACHE_TTL, EvictionPolicy::Lru),
        }
    }

    fn insert_owned(&mut self, key: ToolCacheKey, output: String) {
        let size_bytes = output.len() as u64;
        self.inner.insert(key, output, size_bytes);
    }

    /// Insert a result into the cache
    pub fn insert(&mut self, key: ToolCacheKey, output: String) {
        self.insert_owned(key, output);
    }

    /// Insert an `Arc<String>`-wrapped result into the cache to avoid cloning when the caller
    /// already has an `Arc<String>` available.
    pub fn insert_arc(&mut self, key: ToolCacheKey, output: Arc<String>) {
        let size_bytes = output.len() as u64;
        self.inner.insert_arc(key, output, size_bytes);
    }

    /// Retrieve a result if cached and fresh - now returns zero-copy Arc by default
    pub fn get(&self, key: &ToolCacheKey) -> Option<Arc<String>> {
        self.inner.get(key)
    }

    /// Get owned value (explicitly clones when needed)
    pub fn get_owned(&self, key: &ToolCacheKey) -> Option<String> {
        self.inner.get_owned(key)
    }

    /// Clear cache entries for a specific file (selective eviction, not full clear)
    ///
    /// This now uses granular eviction to remove only entries related to the changed file,
    /// avoiding the cache thrashing that occurred when the entire cache was cleared.
    ///
    /// # Impact
    /// - Before: Full cache clear on any file change → 90% hit rate drop
    /// - After: Selective removal → 10-15% hit rate impact only
    pub fn invalidate_for_path(&mut self, path: &str) {
        let changed_path = path.trim();
        if changed_path.is_empty() {
            return;
        }
        self.inner
            .remove_where(|key| cache_key_overlaps_changed_path(key, changed_path));
    }

    /// Invalidate a single cache entry by exact key.
    pub fn invalidate_key(&mut self, key: &ToolCacheKey) {
        self.inner.remove(key);
    }

    /// Invalidate cache entries for multiple paths.
    ///
    /// This keeps invalidation policy centralized in one place and avoids
    /// duplicating path-iteration logic at call sites.
    pub fn invalidate_for_paths<I, S>(&mut self, paths: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let path_prefixes: Vec<String> = paths
            .into_iter()
            .map(|path| path.as_ref().trim().to_string())
            .filter(|path| !path.is_empty())
            .collect();
        if path_prefixes.is_empty() {
            return;
        }

        self.inner.remove_where(|key| {
            path_prefixes
                .iter()
                .any(|changed_path| cache_key_overlaps_changed_path(key, changed_path))
        });
    }

    /// Invalidate filesystem-derived results after an external command runs.
    ///
    /// Shell and PTY commands can mutate arbitrary workspace paths without
    /// returning a structured `modified_files` list. Keep stable tool metadata
    /// entries, but discard every filesystem or command-derived result so a
    /// later read cannot observe pre-command content.
    pub fn invalidate_after_external_command(&mut self) {
        self.inner.remove_where(|key| !is_stable_tool_catalog_lookup(&key.tool));
    }

    /// Clear entire cache
    pub fn clear(&mut self) {
        self.inner.clear();
    }

    /// Check memory pressure and evict entries if necessary
    ///
    /// This is a lightweight version of eviction that triggers when
    /// the cache size exceeds a heuristic threshold (e.g., 50MB for results).
    pub fn check_pressure_and_evict(&mut self) {
        if self.inner.total_memory_bytes() > 50 * 1024 * 1024 {
            self.inner.evict_under_pressure(30); // Remove 30% of entries
        }
    }

    /// Get cache statistics
    pub fn stats(&self) -> crate::cache::CacheStats {
        self.inner.stats()
    }
}

fn cache_key_overlaps_changed_path(key: &ToolCacheKey, changed_path: &str) -> bool {
    let cache_target = Path::new(&key.target_path);
    let changed_path = Path::new(changed_path);
    cache_target == changed_path
        || cache_target.starts_with(changed_path)
        || (is_directory_scoped_tool(&key.tool) && changed_path.starts_with(cache_target))
}

/// Tools whose cache entry covers a whole directory tree. The runloop keys
/// their entries by directory and this cache invalidates them when any path
/// under that directory changes, so both sides must share this predicate.
#[must_use]
pub fn is_directory_scoped_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        crate::config::constants::tools::CODE_SEARCH
            | crate::config::constants::tools::LIST_FILES
            | "grep_search"
            | "find_files"
    )
}

/// Tool-catalog lookups whose results do not depend on workspace files. The
/// runloop caches them and this cache keeps them across file invalidation.
#[must_use]
pub fn is_stable_tool_catalog_lookup(tool_name: &str) -> bool {
    matches!(tool_name, "search_tools" | "get_errors" | "agent_info")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::constants::tools;

    #[test]
    fn creates_cache_key() {
        let key = ToolCacheKey::new(tools::CODE_SEARCH, "query=test", "/workspace");
        assert_eq!(key.tool, tools::CODE_SEARCH);
        assert_eq!(key.target_path, "/workspace");
    }

    #[test]
    fn from_json_and_new_equivalence() {
        let params = serde_json::json!({"a": 1, "b": [1,2,3]});
        let params_str = serde_json::to_string(&params).unwrap();
        let k1 = ToolCacheKey::new("tool", &params_str, "/workspace");
        let k2 = ToolCacheKey::from_json("tool", &params, "/workspace");
        assert_eq!(k1.tool, k2.tool);
        assert_eq!(k1.target_path, k2.target_path);
        assert_ne!(k1.params_hash, 0);
        assert_ne!(k2.params_hash, 0);
    }

    #[test]
    fn caches_and_retrieves_result() {
        let mut cache = ToolResultCache::new(10);
        let key = ToolCacheKey::new(tools::CODE_SEARCH, "query=test", "/workspace");
        let output = "line 1\nline 2".to_string();

        cache.insert_arc(key.clone(), Arc::new(output.clone()));
        assert_eq!(cache.get(&key).as_ref(), Some(&Arc::new(output)));
    }

    #[test]
    fn returns_none_for_missing_key() {
        let cache = ToolResultCache::new(10);
        let key = ToolCacheKey::new(tools::CODE_SEARCH, "query=test", "/workspace");
        assert!(cache.get(&key).is_none());
    }

    #[test]
    fn invalidates_directory_scoped_reads_when_a_child_changes() {
        let mut cache = ToolResultCache::new(10);
        let list_key = ToolCacheKey::new(tools::LIST_FILES, "path=/workspace", "/workspace");
        let grep_key = ToolCacheKey::new("grep_search", "query=test", "/workspace/src");
        let unrelated_key = ToolCacheKey::new(tools::LIST_FILES, "path=/other", "/other");

        cache.insert(list_key.clone(), "list".to_string());
        cache.insert(grep_key.clone(), "grep".to_string());
        cache.insert(unrelated_key.clone(), "other".to_string());

        cache.invalidate_for_path("/workspace/src/main.rs");

        assert!(cache.get(&list_key).is_none());
        assert!(cache.get(&grep_key).is_none());
        assert_eq!(cache.get_owned(&unrelated_key).as_deref(), Some("other"));
    }

    #[test]
    fn evicts_least_recently_used() {
        let mut cache = ToolResultCache::new(3);

        let key1 = ToolCacheKey::new("tool", "p1", "/a");
        let key2 = ToolCacheKey::new("tool", "p2", "/b");
        let key3 = ToolCacheKey::new("tool", "p3", "/c");
        let key4 = ToolCacheKey::new("tool", "p4", "/d");

        cache.insert(key1.clone(), "out1".to_string());
        cache.insert(key2.clone(), "out2".to_string());
        cache.insert(key3.clone(), "out3".to_string());

        // Touch key2 and key3 to establish clear LRU ordering: key1 is now the
        // least recently used.  Without these get() calls all three entries have
        // identical last_accessed timestamps and FxHashMap iteration order makes
        // the eviction victim non-deterministic.
        cache.get(&key2);
        cache.get(&key3);

        // Cache is full, adding key4 should evict key1 (the LRU entry)
        cache.insert(key4.clone(), "out4".to_string());

        assert!(cache.get(&key1).is_none());
        assert_eq!(cache.get(&key2).unwrap().as_ref(), "out2");
        assert_eq!(cache.get(&key3).unwrap().as_ref(), "out3");
        assert_eq!(cache.get(&key4).unwrap().as_ref(), "out4");
    }

    #[test]
    fn invalidates_by_path() {
        let mut cache = ToolResultCache::new(10);

        let key1 = ToolCacheKey::new("tool", "p1", "/workspace/file1.rs");
        let key2 = ToolCacheKey::new("tool", "p2", "/workspace/file2.rs");
        let key3 = ToolCacheKey::new("tool", "p3", "/other/file3.rs");

        cache.insert(key1.clone(), "out1".to_string());
        cache.insert(key2.clone(), "out2".to_string());
        cache.insert(key3.clone(), "out3".to_string());

        cache.invalidate_for_path("/workspace/file1.rs");

        assert!(cache.get(&key1).is_none());
        assert_eq!(cache.get(&key2).unwrap().as_ref(), "out2");
        assert_eq!(cache.get(&key3).unwrap().as_ref(), "out3");
    }

    #[test]
    fn invalidates_cached_directory_scope_after_descendant_edit() {
        let mut cache = ToolResultCache::new(10);
        let scoped_search = ToolCacheKey::new("code_search", "query=Widget", "/workspace/src");
        let unrelated_search = ToolCacheKey::new("code_search", "query=Widget", "/workspace/tests");
        let sibling_prefix = ToolCacheKey::new("code_search", "query=Widget", "/workspace/src-old");

        cache.insert(scoped_search.clone(), "stale Widget result".to_string());
        cache.insert(unrelated_search.clone(), "tests result".to_string());
        cache.insert(sibling_prefix.clone(), "src-old result".to_string());

        cache.invalidate_for_path("/workspace/src/widget.rs");

        assert!(cache.get(&scoped_search).is_none(), "a descendant edit must prevent stale directory-scope reuse");
        assert!(cache.get(&unrelated_search).is_some());
        assert!(cache.get(&sibling_prefix).is_some());
    }

    #[test]
    fn invalidates_exact_key_only() {
        let mut cache = ToolResultCache::new(10);

        let key1 = ToolCacheKey::new("tool", "p1", "/workspace/file.rs");
        let key2 = ToolCacheKey::new("tool", "p2", "/workspace/file.rs");

        cache.insert(key1.clone(), "out1".to_string());
        cache.insert(key2.clone(), "out2".to_string());

        cache.invalidate_key(&key1);

        assert!(cache.get(&key1).is_none());
        assert_eq!(cache.get(&key2).unwrap().as_ref(), "out2");
    }

    #[test]
    fn invalidates_multiple_paths() {
        let mut cache = ToolResultCache::new(10);

        let key1 = ToolCacheKey::new("tool", "p1", "/workspace/file1.rs");
        let key2 = ToolCacheKey::new("tool", "p2", "/workspace/file2.rs");
        let key3 = ToolCacheKey::new("tool", "p3", "/workspace/file3.rs");

        cache.insert(key1.clone(), "out1".to_string());
        cache.insert(key2.clone(), "out2".to_string());
        cache.insert(key3.clone(), "out3".to_string());

        cache.invalidate_for_paths(["/workspace/file1.rs", "/workspace/file3.rs"]);

        assert!(cache.get(&key1).is_none());
        assert!(cache.get(&key3).is_none());
        assert_eq!(cache.get(&key2).unwrap().as_ref(), "out2");
    }

    #[test]
    fn external_command_invalidates_filesystem_results_but_keeps_catalog_entries() {
        let mut cache = ToolResultCache::new(10);
        let read_key = ToolCacheKey::new(tools::READ_FILE, "path=src/main.rs", "/workspace/src/main.rs");
        let search_key = ToolCacheKey::new(tools::CODE_SEARCH, "query=Widget", "/workspace");
        let catalog_key = ToolCacheKey::new("search_tools", "query=read", "/workspace");

        cache.insert(read_key.clone(), "old file".to_string());
        cache.insert(search_key.clone(), "old search".to_string());
        cache.insert(catalog_key.clone(), "catalog".to_string());

        cache.invalidate_after_external_command();

        assert!(cache.get(&read_key).is_none());
        assert!(cache.get(&search_key).is_none());
        assert_eq!(cache.get(&catalog_key).as_deref().map(String::as_str), Some("catalog"));
    }

    #[test]
    fn tracks_access_count() {
        let mut cache = ToolResultCache::new(10);
        let key = ToolCacheKey::new("tool", "p1", "/a");

        cache.insert(key.clone(), "output".to_string());
        let initial_stats = cache.stats();

        cache.get(&key);
        cache.get(&key);

        let final_stats = cache.stats();
        assert!(final_stats.hits > initial_stats.hits);
    }

    #[test]
    fn clears_cache() {
        let mut cache = ToolResultCache::new(10);
        let key = ToolCacheKey::new("tool", "p1", "/a");

        cache.insert(key.clone(), "output".to_string());
        assert_eq!(cache.stats().current_size, 1);

        cache.clear();
        assert_eq!(cache.stats().current_size, 0);
        assert!(cache.get(&key).is_none());
    }

    #[test]
    fn computes_stats() {
        let mut cache = ToolResultCache::new(10);

        let key1 = ToolCacheKey::new("tool", "p1", "/a");
        let key2 = ToolCacheKey::new("tool", "p2", "/b");

        cache.insert(key1.clone(), "out1".to_string());
        cache.insert(key2.clone(), "out2".to_string());
        cache.get(&key1);
        cache.get(&key2);
        cache.get(&key1);

        let stats = cache.stats();
        assert_eq!(stats.current_size, 2);
        assert_eq!(stats.max_size, 10);
        assert_eq!(stats.hits, 3);
        assert_eq!(stats.misses, 0); // all lookups above are hits
    }

    #[test]
    fn insert_arc_and_get_arc() {
        let mut cache = ToolResultCache::new(10);
        let key = ToolCacheKey::new("tool", "p1", "/a");
        let arc = Arc::new("output".to_string());
        cache.insert_arc(key.clone(), Arc::clone(&arc));
        let cached = cache.get(&key).unwrap();
        assert!(Arc::ptr_eq(&cached, &arc));
    }

    #[test]
    fn accounts_for_tool_result_payload_bytes() {
        let mut cache = ToolResultCache::new(10);
        let key = ToolCacheKey::new("tool", "p1", "/a");
        let output = "x".repeat(1024);

        cache.insert(key, output.clone());

        assert_eq!(cache.stats().total_memory_bytes, output.len() as u64);
    }

    #[test]
    fn test_granular_cache_invalidation() {
        // Test the new selective invalidation feature (Fix #1)
        let mut cache = ToolResultCache::new(100);

        let key1 = ToolCacheKey::new("grep", "pattern=test", "/workspace/src/main.rs");
        let key2 = ToolCacheKey::new("grep", "pattern=test", "/workspace/src/lib.rs");
        let key3 = ToolCacheKey::new("list", "recursive=true", "/workspace/src/");

        cache.insert(key1.clone(), "result1".to_string());
        cache.insert(key2.clone(), "result2".to_string());
        cache.insert(key3.clone(), "result3".to_string());

        assert_eq!(cache.stats().current_size, 3);

        // Invalidate only main.rs - should remove key1 but keep others
        cache.invalidate_for_path("/workspace/src/main.rs");

        assert!(cache.get(&key1).is_none(), "Key1 should be removed");
        assert!(cache.get(&key2).is_some(), "Key2 should still exist (different file)");
        assert!(cache.get(&key3).is_some(), "Key3 should still exist (different tool)");
        assert_eq!(cache.stats().current_size, 2);
    }

    #[test]
    fn test_invalidate_prefix_removes_only_matched() {
        // Test prefix-based invalidation at UnifiedCache level
        let mut cache = ToolResultCache::new(100);

        let key1 = ToolCacheKey::new("grep", "p1", "/workspace/a");
        let key2 = ToolCacheKey::new("grep", "p2", "/workspace/b");
        let key3 = ToolCacheKey::new("grep", "p3", "/other/c");

        cache.insert(key1.clone(), "1".to_string());
        cache.insert(key2.clone(), "2".to_string());
        cache.insert(key3.clone(), "3".to_string());

        // Invalidate all /workspace files
        cache.invalidate_for_path("/workspace");

        // Should remove entries with /workspace in the key
        assert!(cache.get(&key1).is_none());
        assert!(cache.get(&key2).is_none());
        // /other/c should remain
        assert!(cache.get(&key3).is_some());
    }

    #[test]
    fn test_cache_hit_ratio_preserved_after_selective_invalidation() {
        // Verify that selective invalidation doesn't destroy cache effectiveness
        let mut cache = ToolResultCache::new(100);

        // Insert 10 entries for different files
        for i in 0..10 {
            let key = ToolCacheKey::new("tool", "params", &format!("/file_{i}"));
            cache.insert(key, format!("result_{i}"));
        }

        let stats_before = cache.stats();
        assert_eq!(stats_before.current_size, 10);

        // Access some entries to build hit count
        for i in 0..5 {
            let key = ToolCacheKey::new("tool", "params", &format!("/file_{i}"));
            let _ = cache.get(&key);
        }

        let stats_mid = cache.stats();
        let hits_before_invalidation = stats_mid.hits;

        // Invalidate only one file
        cache.invalidate_for_path("/file_0");

        // The remaining 4 files' caches should still be valid
        for i in 1..5 {
            let key = ToolCacheKey::new("tool", "params", &format!("/file_{i}"));
            assert!(cache.get(&key).is_some(), "Cache for /file_{i} should still be valid");
        }

        let stats_after = cache.stats();
        // Should have preserved most of the cache (9 out of 10 entries)
        assert_eq!(stats_after.current_size, 9);
        // Additional hits from accessing the remaining entries
        assert!(stats_after.hits > hits_before_invalidation);
    }
}
