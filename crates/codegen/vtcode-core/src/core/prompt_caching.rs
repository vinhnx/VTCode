use crate::config::constants::prompt_cache;
use crate::config::core::PromptCachingConfig;
use hashbrown::HashMap;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::fs;
use vtcode_commons::VtCodePaths;
use vtcode_commons::utils::current_timestamp;

/// Cached prompt entry
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedPrompt {
    /// SHA-256 hash of the original prompt.
    pub prompt_hash: String,
    /// The original prompt text.
    pub original_prompt: String,
    /// The optimized prompt text produced by the LLM.
    pub optimized_prompt: String,
    /// Model identifier used for optimization.
    pub model_used: String,
    /// Estimated number of tokens saved by the optimization.
    pub tokens_saved: Option<u32>,
    /// Quality score assigned during optimization (0.0 to 1.0).
    pub quality_score: Option<f64>,
    /// Unix timestamp when the entry was created.
    pub created_at: u64,
    /// Unix timestamp of the most recent access.
    pub last_used: u64,
    /// Number of times this cached entry has been retrieved.
    pub usage_count: u32,
}

/// Prompt caching configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptCacheConfig {
    /// Whether prompt caching is enabled.
    pub enabled: bool,
    /// Directory where cache files are stored.
    pub cache_dir: PathBuf,
    /// Maximum number of entries the cache will hold.
    pub max_cache_size: usize,
    /// Maximum age of cache entries in days before expiration.
    pub max_age_days: u64,
    /// Whether expired entries are cleaned up automatically on startup.
    pub enable_auto_cleanup: bool,
    /// Minimum quality score required to store a cached entry.
    pub min_quality_threshold: f64,
}

impl Default for PromptCacheConfig {
    fn default() -> Self {
        let cache_dir = default_cache_dir();
        Self {
            enabled: prompt_cache::DEFAULT_ENABLED && !cache_dir.as_os_str().is_empty(),
            cache_dir,
            max_cache_size: prompt_cache::DEFAULT_MAX_ENTRIES,
            max_age_days: prompt_cache::DEFAULT_MAX_AGE_DAYS,
            enable_auto_cleanup: prompt_cache::DEFAULT_AUTO_CLEANUP,
            min_quality_threshold: prompt_cache::DEFAULT_MIN_QUALITY_THRESHOLD,
        }
    }
}

impl PromptCacheConfig {
    /// Build runtime configuration from high-level TOML settings
    pub fn from_settings(settings: &PromptCachingConfig, workspace_root: Option<&Path>) -> Self {
        let cache_dir = settings.resolve_cache_dir(workspace_root);
        Self {
            enabled: settings.enabled && !cache_dir.as_os_str().is_empty(),
            cache_dir,
            max_cache_size: settings.max_entries,
            max_age_days: settings.max_age_days,
            enable_auto_cleanup: settings.enable_auto_cleanup,
            min_quality_threshold: settings.min_quality_threshold,
        }
    }

    /// Returns `true` if prompt caching is enabled.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }
}

fn default_cache_dir() -> PathBuf {
    VtCodePaths::resolve()
        .map(|paths| paths.cache_dir().join("prompts"))
        .unwrap_or_default()
}

/// Prompt caching system
pub struct PromptCache {
    config: PromptCacheConfig,
    cache: HashMap<String, CachedPrompt>,
}

impl PromptCache {
    /// Create a new prompt cache with default configuration.
    pub async fn new() -> Self {
        Self::with_config(PromptCacheConfig::default()).await
    }

    /// Create a new prompt cache with the given configuration.
    pub async fn with_config(config: PromptCacheConfig) -> Self {
        let mut config = config;
        if config.cache_dir.as_os_str().is_empty() {
            config.enabled = false;
        }
        let mut cache = Self { config, cache: HashMap::new() };

        // Load existing cache
        if cache.config.enabled {
            let _ = cache.load_cache().await;

            // Auto cleanup if enabled
            if cache.config.enable_auto_cleanup {
                let _ = cache.cleanup_expired();
            }
        }

        cache
    }

    /// Get cached optimized prompt
    pub fn get(&mut self, prompt_hash: &str) -> Option<CachedPrompt> {
        if !self.config.enabled {
            return None;
        }
        self.cache.get_mut(prompt_hash).map(|entry| {
            entry.last_used = current_timestamp();
            entry.usage_count += 1;
            entry.clone()
        })
    }

    /// Store optimized prompt in cache
    pub fn put(&mut self, entry: CachedPrompt) -> Result<(), PromptCacheError> {
        if !self.config.enabled {
            return Ok(());
        }
        // Check quality threshold
        if entry
            .quality_score
            .is_some_and(|quality| quality < self.config.min_quality_threshold)
        {
            return Ok(()); // Don't cache low-quality entries
        }

        // Check cache size limit
        if self.cache.len() >= self.config.max_cache_size {
            self.evict_oldest()?;
        }

        self.cache.insert(entry.prompt_hash.clone(), entry);

        Ok(())
    }

    /// Check if prompt is cached
    pub fn contains(&self, prompt_hash: &str) -> bool {
        self.config.enabled && self.cache.contains_key(prompt_hash)
    }

    /// Get cache statistics
    pub fn stats(&self) -> CacheStats {
        if !self.config.enabled {
            return CacheStats::default();
        }
        let total_entries = self.cache.len();
        let total_usage = self.cache.values().map(|e| e.usage_count).sum::<u32>();
        let total_tokens_saved = self.cache.values().filter_map(|e| e.tokens_saved).sum::<u32>();
        let avg_quality = if !self.cache.is_empty() {
            self.cache.values().filter_map(|e| e.quality_score).sum::<f64>() / self.cache.len() as f64
        } else {
            0.0
        };

        CacheStats {
            total_entries,
            total_usage,
            total_tokens_saved,
            avg_quality,
        }
    }

    /// Generate hash for prompt
    pub fn hash_prompt(prompt: &str) -> String {
        vtcode_commons::utils::calculate_sha256(prompt.as_bytes())
    }

    /// Load cache from disk
    async fn load_cache(&mut self) -> Result<(), PromptCacheError> {
        if !self.config.enabled || self.config.cache_dir.as_os_str().is_empty() {
            return Ok(());
        }
        let cache_path = self.config.cache_dir.join("prompt_cache.json");

        if !fs::try_exists(&cache_path).await.unwrap_or(false) {
            return Ok(());
        }

        let data = if VtCodePaths::resolve()
            .ok()
            .is_some_and(|paths| self.config.cache_dir.starts_with(paths.cache_dir()))
        {
            String::from_utf8(
                vtcode_commons::fs::read_private_file_no_follow(&cache_path)
                    .await
                    .map_err(|error| PromptCacheError::Io(std::io::Error::other(error.to_string())))?,
            )
            .map_err(|error| PromptCacheError::Io(std::io::Error::other(error)))?
        } else {
            fs::read_to_string(cache_path).await.map_err(PromptCacheError::Io)?
        };

        self.cache = serde_json::from_str(&data).map_err(PromptCacheError::Serialization)?;

        Ok(())
    }

    /// Clean up expired cache entries
    fn cleanup_expired(&mut self) -> Result<(), PromptCacheError> {
        if !self.config.enabled {
            return Ok(());
        }
        let now = current_timestamp();
        let max_age_seconds = self.config.max_age_days * 24 * 60 * 60;

        self.cache.retain(|_, entry| now - entry.created_at < max_age_seconds);

        Ok(())
    }

    /// Evict oldest cache entries when cache is full
    fn evict_oldest(&mut self) -> Result<(), PromptCacheError> {
        if !self.config.enabled {
            return Ok(());
        }
        if self.cache.is_empty() {
            return Ok(());
        }

        // Find the oldest entry
        let Some(oldest_key) = self
            .cache
            .iter()
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| key.clone())
        else {
            return Ok(());
        };

        self.cache.remove(&oldest_key);

        Ok(())
    }
}

/// Cache statistics
///
/// `Default` is derived: every field's own default is the semantic zero, so a
/// hand-written impl would only restate `usize::default()`, `f64::default()`,
/// and friends.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CacheStats {
    /// Total number of entries currently in the cache.
    pub total_entries: usize,
    /// Sum of all entries' usage counts.
    pub total_usage: u32,
    /// Total tokens saved across all cached prompts.
    pub total_tokens_saved: u32,
    /// Average quality score across all cached entries.
    pub avg_quality: f64,
}

/// Prompt cache errors
#[derive(Debug, thiserror::Error)]
pub enum PromptCacheError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("Cache full")]
    CacheFull,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_prompt_hash() {
        let prompt = "Test prompt";
        let hash1 = PromptCache::hash_prompt(prompt);
        let hash2 = PromptCache::hash_prompt(prompt);
        assert_eq!(hash1, hash2);
        assert!(!hash1.is_empty());
    }

    #[tokio::test]
    async fn test_cache_operations() {
        let mut cache = PromptCache::new().await;

        let entry = CachedPrompt {
            prompt_hash: "test_hash".to_owned(),
            original_prompt: "original".to_owned(),
            optimized_prompt: "optimized".to_owned(),
            model_used: crate::config::constants::models::google::GEMINI_3_FLASH_PREVIEW.to_owned(),
            tokens_saved: Some(100),
            quality_score: Some(0.9),
            created_at: 1000,
            last_used: 1000,
            usage_count: 0,
        };

        cache.put(entry).unwrap();
        assert!(cache.contains("test_hash"));

        let retrieved = cache.get("test_hash");
        assert!(retrieved.is_some());
        assert_eq!(retrieved.unwrap().usage_count, 1);
    }

    #[tokio::test]
    async fn disabled_cache_config_is_no_op() {
        let settings = PromptCachingConfig {
            enabled: false,
            cache_dir: "relative/cache".to_owned(),
            ..PromptCachingConfig::default()
        };
        let cfg = PromptCacheConfig::from_settings(&settings, None);
        assert!(!cfg.is_enabled());

        let mut cache = PromptCache::with_config(cfg).await;
        assert!(!cache.contains("missing"));
        assert_eq!(cache.stats().total_entries, 0);

        let entry = CachedPrompt {
            prompt_hash: "noop".to_owned(),
            original_prompt: "original".to_owned(),
            optimized_prompt: "optimized".to_owned(),
            model_used: crate::config::constants::models::google::GEMINI_3_FLASH_PREVIEW.to_owned(),
            tokens_saved: Some(10),
            quality_score: Some(0.9),
            created_at: 1,
            last_used: 1,
            usage_count: 0,
        };

        cache.put(entry).unwrap();
        assert!(!cache.contains("noop"));
        assert_eq!(cache.stats().total_entries, 0);
    }
}
