//! Plugin caching system for VT Code
//!
//! Implements the caching mechanism for plugins to ensure security and verification
//! as described in the VT Code plugin reference.

use hashbrown::HashMap;
use std::path::{Path, PathBuf};

use tokio::fs;
use vtcode_commons::VtCodePaths;
use vtcode_commons::fs::write_private_file_atomic;

use super::{PluginError, PluginResult};

/// Plugin cache manager.
///
/// Two locks with separate jobs, following the rule that a `tokio::sync`
/// mutex held across `.await` is only for intentional single-flight gates,
/// while data locks stay brief and synchronous:
///
/// - `copy_lock` is a `tokio::sync::Mutex<()>` gate held for the whole
///   filesystem copy. Concurrent copies of the same plugin race on
///   `remove_dir_all` plus file writes into its cache subdirectory, so
///   copies serialize (conservatively, across plugins too — the refresh
///   loop is sequential anyway); nothing else waits behind that copy.
/// - `cached_plugins` is a `parking_lot::RwLock` held only briefly: to
///   unrecord before a re-copy destroys the old tree, to insert after a
///   successful copy, and to read from [`Self::get_cached_plugin`]. Lookups
///   therefore never block behind an in-progress copy.
pub struct PluginCache {
    /// Base directory for the plugin cache
    cache_dir: PathBuf,
    /// Mapping of plugin IDs to their cached paths
    cached_plugins: parking_lot::RwLock<HashMap<String, PathBuf>>,
    /// Single-flight gate serializing filesystem copies (see type docs).
    copy_lock: tokio::sync::Mutex<()>,
}

impl PluginCache {
    /// Create a new plugin cache
    pub fn new(cache_dir: PathBuf) -> Self {
        Self {
            cache_dir,
            cached_plugins: parking_lot::RwLock::new(HashMap::new()),
            copy_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// Cache a plugin from its source path.
    ///
    /// The copy runs under `copy_lock` only; the `cached_plugins` map lock
    /// is taken briefly at the end to record the finished copy, so readers
    /// stay responsive for the whole copy.
    pub async fn cache_plugin(&self, plugin_id: &str, source_path: &Path) -> PluginResult<PathBuf> {
        let _copy_guard = self.copy_lock.lock().await;

        super::validate_plugin_component(plugin_id)?;

        // Validate source path exists
        let source_metadata = fs::symlink_metadata(source_path).await.map_err(|error| {
            PluginError::LoadingError(format!("Failed to inspect source path {}: {error}", source_path.display()))
        })?;
        if source_metadata.file_type().is_symlink() || !source_metadata.is_dir() {
            return Err(PluginError::LoadingError(format!(
                "Plugin source is not a directory: {}",
                source_path.display()
            )));
        }

        // Create cache directory if it doesn't exist
        VtCodePaths::ensure_user_dir(&self.cache_dir)
            .map_err(|e| PluginError::LoadingError(format!("Failed to create cache directory: {e}")))?;

        // Create plugin-specific cache directory
        let cache_path = self.cache_dir.join(plugin_id);

        // Unrecord unconditionally before touching the destination:
        // lookups must never return a path whose tree is about to be
        // deleted/recreated or left partial if the copy below fails,
        // even when the old tree is already missing or not a directory.
        // (Validation failures above return before this point, so a good
        // entry survives a bad source that never reaches the destination.)
        self.cached_plugins.write().remove(plugin_id);

        // Remove existing cache if it exists
        if let Ok(metadata) = fs::symlink_metadata(&cache_path).await {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(PluginError::LoadingError(format!(
                    "Refusing to replace non-directory plugin cache path: {}",
                    cache_path.display()
                )));
            }
            fs::remove_dir_all(&cache_path)
                .await
                .map_err(|e| PluginError::LoadingError(format!("Failed to remove existing cache: {e}")))?;
        }

        // Copy plugin to cache directory
        self.copy_plugin_to_cache(source_path, &cache_path).await?;

        // Store in cache mapping. This brief sync lock is the only map
        // access in the copy path; the guard drops (end of statement)
        // before any further await.
        self.cached_plugins.write().insert(plugin_id.to_string(), cache_path.clone());

        Ok(cache_path)
    }

    /// Copy plugin files to cache directory
    async fn copy_plugin_to_cache(&self, source: &Path, destination: &Path) -> PluginResult<()> {
        Box::pin(async {
            VtCodePaths::ensure_user_dir(destination)
                .map_err(|e| PluginError::LoadingError(format!("Failed to create destination directory: {e}")))?;

            let mut entries = fs::read_dir(source)
                .await
                .map_err(|e| PluginError::LoadingError(format!("Failed to read source directory: {e}")))?;

            while let Some(entry) = entries
                .next_entry()
                .await
                .map_err(|e| PluginError::LoadingError(format!("Failed to read directory entry: {e}")))?
            {
                let src_path = entry.path();
                let dst_path = destination.join(entry.file_name());

                let source_metadata = fs::symlink_metadata(&src_path).await.map_err(|error| {
                    PluginError::LoadingError(format!("Failed to inspect plugin source entry: {error}"))
                })?;
                if source_metadata.file_type().is_symlink() {
                    return Err(PluginError::LoadingError(format!(
                        "Refusing to copy symlinked plugin entry: {}",
                        src_path.display()
                    )));
                }
                if source_metadata.is_dir() {
                    self.copy_plugin_to_cache(&src_path, &dst_path).await?;
                } else if source_metadata.is_file() {
                    if let Ok(destination_metadata) = fs::symlink_metadata(&dst_path).await
                        && destination_metadata.file_type().is_symlink()
                    {
                        return Err(PluginError::LoadingError(format!(
                            "Refusing to replace symlinked plugin cache entry: {}",
                            dst_path.display()
                        )));
                    }
                    let source = src_path.clone();
                    let contents = tokio::task::spawn_blocking(move || VtCodePaths::read_file_no_follow(&source))
                        .await
                        .map_err(|error| {
                            PluginError::LoadingError(format!("Plugin source read task panicked: {error}"))
                        })?
                        .map_err(|error| PluginError::LoadingError(format!("Failed to read plugin file: {error}")))?;
                    write_private_file_atomic(&dst_path, contents)
                        .await
                        .map_err(|e| PluginError::LoadingError(format!("Failed to copy file: {e}")))?;
                } else {
                    return Err(PluginError::LoadingError(format!(
                        "Refusing to copy special plugin entry: {}",
                        src_path.display()
                    )));
                }
            }

            Ok(())
        })
        .await
    }

    /// Get cached plugin path.
    ///
    /// Synchronous and brief: takes only the map read lock, never the copy
    /// gate, so it returns promptly even while a copy is in flight (the
    /// in-flight plugin simply is not recorded yet).
    pub fn get_cached_plugin(&self, plugin_id: &str) -> Option<PathBuf> {
        self.cached_plugins.read().get(plugin_id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::PluginCache;
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    fn write_plugin_tree(root: &Path, files: usize) {
        std::fs::create_dir_all(root).expect("create plugin source dir");
        for i in 0..files {
            std::fs::write(root.join(format!("file-{i:03}.txt")), b"x".repeat(4096)).expect("write plugin source file");
        }
    }

    #[tokio::test]
    async fn cache_plugin_copies_tree_and_records_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("source");
        write_plugin_tree(&source, 4);
        let cache = PluginCache::new(dir.path().join("cache"));

        let cached = cache.cache_plugin("demo-plugin", &source).await.expect("cache succeeds");

        assert_eq!(cache.get_cached_plugin("demo-plugin"), Some(cached.clone()));
        assert!(cached.join("file-000.txt").is_file());
        assert!(cached.join("file-003.txt").is_file());
    }

    #[tokio::test]
    async fn get_cached_plugin_stays_responsive_during_copy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("source");
        write_plugin_tree(&source, 4);
        let cache = Arc::new(PluginCache::new(dir.path().join("cache")));
        let existing = cache
            .cache_plugin("existing-plugin", &source)
            .await
            .expect("seed cache succeeds");

        // Deterministic in-flight copy: hold the copy gate in this task, so
        // the spawned cache_plugin cannot progress past the gate. Lookups
        // run on a real thread with a recv timeout — a lookup that (wrongly)
        // needed the gate would block that thread and fail by timeout,
        // rather than hang current-thread timers.
        let _gate = cache.copy_lock.lock().await;
        let copying = {
            let cache = Arc::clone(&cache);
            let source = source.clone();
            tokio::spawn(async move { cache.cache_plugin("demo-plugin", &source).await })
        };
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let cache = Arc::clone(&cache);
            std::thread::spawn(move || {
                let _ = tx.send((cache.get_cached_plugin("demo-plugin"), cache.get_cached_plugin("existing-plugin")));
            });
        }
        let (in_flight, existing_during) = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("lookup must not block behind the copy gate");
        assert_eq!(in_flight, None, "in-flight plugin is not recorded yet");
        assert_eq!(existing_during, Some(existing), "recorded plugins stay readable");

        drop(_gate);
        let cached = copying.await.expect("copy task joins").expect("cache succeeds");
        assert_eq!(cache.get_cached_plugin("demo-plugin"), Some(cached));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cache_plugin_refuses_symlinked_source() {
        let dir = tempfile::tempdir().expect("tempdir");
        let real = dir.path().join("real");
        write_plugin_tree(&real, 1);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("create source symlink");
        let cache = PluginCache::new(dir.path().join("cache"));

        // Seed a good entry first: a source-validation failure must leave
        // it intact (the destination is never touched on this path).
        let seeded = cache.cache_plugin("demo-plugin", &real).await.expect("seed succeeds");
        assert!(cache.cache_plugin("demo-plugin", &link).await.is_err());
        assert_eq!(cache.get_cached_plugin("demo-plugin"), Some(seeded));
    }

    #[tokio::test]
    async fn cache_plugin_refuses_nondirectory_destination_and_unrecords() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("source");
        write_plugin_tree(&source, 1);
        let cache = PluginCache::new(dir.path().join("cache"));
        let cached = cache.cache_plugin("demo-plugin", &source).await.expect("seed succeeds");

        // Replace the cached tree with a regular file: recache refuses,
        // and the now-stale entry must be unrecorded.
        std::fs::remove_dir_all(&cached).expect("remove cached tree");
        std::fs::write(&cached, b"not a directory").expect("write blocking file");
        assert!(cache.cache_plugin("demo-plugin", &source).await.is_err());
        assert_eq!(cache.get_cached_plugin("demo-plugin"), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn failed_recache_unrecords_previous_entry() {
        let dir = tempfile::tempdir().expect("tempdir");
        let good = dir.path().join("good");
        write_plugin_tree(&good, 1);
        let cache = PluginCache::new(dir.path().join("cache"));
        cache.cache_plugin("demo-plugin", &good).await.expect("cache succeeds");
        assert!(cache.get_cached_plugin("demo-plugin").is_some());

        // Inner symlinked entry makes the copy fail after the previous
        // tree is removed; the stale entry must not survive pointing at
        // the partial tree.
        let bad = dir.path().join("bad");
        write_plugin_tree(&bad, 1);
        std::os::unix::fs::symlink("/etc/hostname", bad.join("link.txt")).expect("create inner symlink");
        assert!(cache.cache_plugin("demo-plugin", &bad).await.is_err());
        assert_eq!(cache.get_cached_plugin("demo-plugin"), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn failed_recache_unrecords_entry_when_cache_dir_missing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let good = dir.path().join("good");
        write_plugin_tree(&good, 1);
        let cache = PluginCache::new(dir.path().join("cache"));
        let cached = cache.cache_plugin("demo-plugin", &good).await.expect("cache succeeds");

        // Externally delete the cached tree, then recache from a bad source:
        // the probe finds no directory, but the stale entry must still go.
        std::fs::remove_dir_all(&cached).expect("externally remove cached tree");
        let bad = dir.path().join("bad");
        write_plugin_tree(&bad, 1);
        std::os::unix::fs::symlink("/etc/hostname", bad.join("link.txt")).expect("create inner symlink");
        assert!(cache.cache_plugin("demo-plugin", &bad).await.is_err());
        assert_eq!(cache.get_cached_plugin("demo-plugin"), None);
    }
}
