use std::path::Path;

use anyhow::Result;

use crate::config::VTCodeConfig;
use crate::config::loader::ConfigManager;
use crate::core::agent::features::FeatureSet;

/// Immutable session-scoped configuration snapshot.
///
/// Captured at session start so downstream runtime code can treat configuration
/// as frozen for the life of the session.
#[derive(Debug, Clone)]
pub struct ResolvedSessionConfig {
    effective: VTCodeConfig,
    features: FeatureSet,
}

impl ResolvedSessionConfig {
    /// Build a session snapshot from an already-loaded configuration manager.
    pub(crate) fn from_manager(manager: &ConfigManager) -> Self {
        Self::from_config(manager.config().clone())
    }

    /// Build a session snapshot from a raw config.
    pub(crate) fn from_config(config: VTCodeConfig) -> Self {
        let features = FeatureSet::from_config(Some(&config));
        Self { effective: config, features }
    }

    /// Load and resolve a session snapshot for the provided workspace.
    pub(crate) fn load_from_workspace(workspace: impl AsRef<Path>) -> Result<Self> {
        let manager = ConfigManager::load_from_workspace(workspace)?;
        Ok(Self::from_manager(&manager))
    }

    /// Return the effective frozen configuration.
    pub(crate) fn effective(&self) -> &VTCodeConfig {
        &self.effective
    }

    /// Return the immutable session-scoped feature flags.
    pub(crate) fn features(&self) -> &FeatureSet {
        &self.features
    }
}

#[cfg(test)]
mod tests {
    use super::ResolvedSessionConfig;
    use crate::config::loader::ConfigManager;
    use anyhow::Result;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn snapshot_is_immutable_after_disk_changes() -> Result<()> {
        let temp = TempDir::new()?;
        let config_path = temp.path().join("vtcode.toml");
        fs::write(&config_path, "[agent]\nprovider = \"openai\"\n\n[workspace]\nuse_root_config = true\n")?;

        let snapshot = ResolvedSessionConfig::load_from_workspace(temp.path())?;
        fs::write(&config_path, "[agent]\nprovider = \"anthropic\"\n\n[workspace]\nuse_root_config = true\n")?;

        assert_eq!(snapshot.effective().agent.provider, "openai");

        ConfigManager::invalidate_workspace_cache(temp.path());
        let refreshed = ResolvedSessionConfig::load_from_workspace(temp.path())?;
        assert_eq!(refreshed.effective().agent.provider, "anthropic");

        Ok(())
    }
}
