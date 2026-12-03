use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use arc_swap::ArcSwapOption;
use parking_lot::Mutex;
use tokio::sync::RwLock;

use super::{FileIndex, intern_path};

/// A cached file index that can be shared across searches.
pub struct FileIndexCache {
    pub(super) cache: Arc<RwLock<Option<Arc<FileIndex>>>>,
    /// Lock-free copy of the latest published index for synchronous callers.
    /// This keeps `refresh_background` from blocking or panicking when called
    /// on a Tokio worker that is concurrently publishing a replacement.
    pub(super) snapshot: Arc<ArcSwapOption<FileIndex>>,
    /// Serializes full index builds so concurrent cache misses do not launch
    /// duplicate workspace traversals and Rayon jobs.
    pub(super) build_gate: Arc<tokio::sync::Semaphore>,
    /// Serializes builds and incremental updates, including publication.
    pub(super) mutation_gate: Arc<Mutex<()>>,
    search_directory: std::path::PathBuf,
    exclude: Vec<String>,
    respect_gitignore: bool,
    threads: usize,
}

impl FileIndexCache {
    pub fn new(
        search_directory: std::path::PathBuf,
        exclude: impl IntoIterator<Item = String>,
        respect_gitignore: bool,
        threads: usize,
    ) -> Self {
        Self {
            cache: Arc::new(RwLock::new(None)),
            snapshot: Arc::new(ArcSwapOption::empty()),
            build_gate: Arc::new(tokio::sync::Semaphore::new(1)),
            mutation_gate: Arc::new(Mutex::new(())),
            search_directory,
            exclude: exclude.into_iter().collect(),
            respect_gitignore,
            threads,
        }
    }

    /// Get or build the file index.
    pub async fn get_or_build(&self) -> anyhow::Result<Arc<FileIndex>> {
        // Check if we have a cached index
        {
            let guard = self.cache.read().await;
            if let Some(index) = guard.as_ref() {
                // Check if index is stale (older than 5 minutes)
                if index.last_built.elapsed() < std::time::Duration::from_secs(300) {
                    return Ok(Arc::clone(index));
                }
            }
        }

        // Re-check after waiting for another caller's build. This avoids a
        // cache-stampede when several searches arrive on an empty/stale cache.
        let build_permit = Arc::clone(&self.build_gate).acquire_owned().await?;
        {
            let guard = self.cache.read().await;
            if let Some(index) = guard.as_ref()
                && index.last_built.elapsed() < std::time::Duration::from_secs(300)
            {
                return Ok(Arc::clone(index));
            }
        }

        // Directory traversal and index construction are synchronous and can
        // touch a large workspace. Keep that work off the Tokio worker so a
        // cache miss cannot delay unrelated async tasks.
        let search_directory = self.search_directory.clone();
        let exclude = self.exclude.clone();
        let respect_gitignore = self.respect_gitignore;
        let threads = self.threads;
        let cache = Arc::clone(&self.cache);
        let snapshot = Arc::clone(&self.snapshot);
        let mutation_gate = Arc::clone(&self.mutation_gate);
        let index = tokio::task::spawn_blocking(move || -> anyhow::Result<Arc<FileIndex>> {
            let _build_permit = build_permit;
            let _mutation_guard = mutation_gate.lock();
            let index =
                Arc::new(FileIndex::build_from_directory(&search_directory, &exclude, respect_gitignore, threads)?);
            let mut guard = cache.blocking_write();
            *guard = Some(Arc::clone(&index));
            snapshot.store(Some(Arc::clone(&index)));
            Ok(index)
        })
        .await??;
        Ok(index)
    }

    /// Force refresh the index in the background.
    ///
    /// Returns the latest published index immediately while rebuilding happens
    /// asynchronously. If no Tokio runtime is available, no refresh is
    /// scheduled and the latest published index is returned unchanged.
    pub fn refresh_background(&self) -> Option<Arc<FileIndex>> {
        let runtime = match tokio::runtime::Handle::try_current() {
            Ok(runtime) => runtime,
            Err(error) => {
                tracing::debug!(%error, "cannot refresh file index without a Tokio runtime");
                return self.snapshot.load_full();
            }
        };

        // Build new index asynchronously
        let search_directory = self.search_directory.clone();
        let exclude = self.exclude.clone();
        let respect_gitignore = self.respect_gitignore;
        let threads = self.threads;
        let cache = self.cache.clone();
        let snapshot = Arc::clone(&self.snapshot);
        let build_gate = Arc::clone(&self.build_gate);
        let mutation_gate = Arc::clone(&self.mutation_gate);

        runtime.spawn(async move {
            let build_permit = match build_gate.acquire_owned().await {
                Ok(permit) => permit,
                Err(error) => {
                    tracing::error!(%error, "file index build gate closed");
                    return;
                }
            };

            match tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                let _build_permit = build_permit;
                let _mutation_guard = mutation_gate.lock();
                let new_index =
                    Arc::new(FileIndex::build_from_directory(&search_directory, &exclude, respect_gitignore, threads)?);
                let mut guard = cache.blocking_write();
                *guard = Some(Arc::clone(&new_index));
                snapshot.store(Some(new_index));
                Ok(())
            })
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::error!(%error, "failed to rebuild file index");
                }
                Err(error) => {
                    tracing::error!(%error, "file index rebuild task failed");
                }
            }
        });

        self.snapshot.load_full()
    }

    /// Incrementally update the index when a file change is detected.
    /// This is faster than a full rebuild for single file changes.
    ///
    /// # Panics
    ///
    /// Panics if called from a Tokio async context. Use [`Self::update_file_async`]
    /// there instead.
    pub fn update_file(&self, path: &str, is_added: bool) {
        Self::update_file_inner(
            &self.cache,
            &self.snapshot,
            &self.mutation_gate,
            &self.search_directory,
            path,
            is_added,
        );
    }

    /// Incrementally update the index without blocking an async runtime worker.
    ///
    /// # Errors
    ///
    /// Returns an error if the blocking update task fails.
    pub async fn update_file_async(&self, path: &str, is_added: bool) -> anyhow::Result<()> {
        let cache = Arc::clone(&self.cache);
        let snapshot = Arc::clone(&self.snapshot);
        let mutation_gate = Arc::clone(&self.mutation_gate);
        let search_directory = self.search_directory.clone();
        let path = path.to_owned();
        tokio::task::spawn_blocking(move || {
            Self::update_file_inner(&cache, &snapshot, &mutation_gate, &search_directory, &path, is_added);
        })
        .await
        .context("file index update task failed")
    }

    fn update_file_inner(
        cache: &RwLock<Option<Arc<FileIndex>>>,
        snapshot: &ArcSwapOption<FileIndex>,
        mutation_gate: &Mutex<()>,
        search_directory: &Path,
        path: &str,
        is_added: bool,
    ) {
        let _mutation_guard = mutation_gate.lock();
        let mut guard = cache.blocking_write();
        let Some(existing) = guard.take() else { return };

        let mut index = Arc::try_unwrap(existing).unwrap_or_else(|arc| (*arc).clone());
        if is_added {
            let path_id = intern_path(path, &mut index.interner, Arc::make_mut(&mut index.path_texts_by_id));
            let is_directory = search_directory.join(path).is_dir();
            if is_directory {
                index.files.retain(|&existing| existing != path_id);
                if !index.directories.contains(&path_id) {
                    index.directories.push(path_id);
                }
            } else {
                index.directories.retain(|&existing| existing != path_id);
                if !index.files.contains(&path_id) {
                    index.files.push(path_id);
                }
            }
        } else {
            let Some(path_id) = index.files.iter().chain(index.directories.iter()).copied().find(|&path_id| {
                index
                    .path_texts_by_id
                    .get(path_id.as_u32() as usize)
                    .is_some_and(|value| value.as_ref() == path)
            }) else {
                let index = Arc::new(index);
                *guard = Some(Arc::clone(&index));
                snapshot.store(Some(index));
                return;
            };
            index.files.retain(|&existing| existing != path_id);
            index.directories.retain(|&existing| existing != path_id);
        }
        index.last_built = std::time::Instant::now();
        let index = Arc::new(index);
        *guard = Some(Arc::clone(&index));
        snapshot.store(Some(index));
    }

    /// Get the age of the current index.
    pub async fn index_age(&self) -> Option<std::time::Duration> {
        let guard = self.cache.read().await;
        guard.as_ref().map(|idx| idx.last_built.elapsed())
    }
}
