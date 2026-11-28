//! Legacy model-cache path discovery for pre-split layouts.

use super::*;

impl ModelsManager {
    pub(super) fn legacy_cache_paths(&self, provider: Provider) -> Vec<PathBuf> {
        let provider_cache_file = format!("models_cache_{provider}.json");
        let mut candidates = if let Ok(paths) = VtCodePaths::resolve()
            && self.vtcode_home == paths.cache_dir()
        {
            vec![
                paths.legacy_dir().join(&provider_cache_file),
                paths.legacy_dir().join(LEGACY_MODEL_CACHE_FILE),
            ]
        } else {
            vec![
                self.vtcode_home.join(&provider_cache_file),
                self.vtcode_home.join(LEGACY_MODEL_CACHE_FILE),
            ]
        };
        candidates.dedup();
        candidates
    }
}
