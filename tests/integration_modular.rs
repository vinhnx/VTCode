#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, test, or API-shape suppression."
)]
//! Integration tests for modular architecture
//!
//! These tests validate that all refactored modules work together correctly
//! and maintain backward compatibility.

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use vtcode_commons::paths::WorkspacePaths;
use vtcode_core::{
    config::{
        ConfigManager, ToolPolicy, VTCodeConfig,
        defaults::{self, ConfigDefaultsProvider},
    },
    models::Provider,
};

/// Hermetic defaults provider with no home/system config layers, so a
/// developer's global config (e.g. `default_provider` in
/// `~/Library/Application Support/com.vinhnx.vtcode/config.toml`) cannot
/// leak into tests that assert on loaded defaults.
struct NoHomeDefaults {
    inner: Arc<dyn ConfigDefaultsProvider>,
}

impl std::fmt::Debug for NoHomeDefaults {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoHomeDefaults").finish_non_exhaustive()
    }
}

impl ConfigDefaultsProvider for NoHomeDefaults {
    fn config_file_name(&self) -> &str {
        self.inner.config_file_name()
    }

    fn workspace_paths_for(&self, workspace_root: &Path) -> Box<dyn WorkspacePaths> {
        self.inner.workspace_paths_for(workspace_root)
    }

    fn home_config_paths(&self, _config_file_name: &str) -> Vec<PathBuf> {
        Vec::new()
    }

    fn syntax_theme(&self) -> String {
        self.inner.syntax_theme()
    }

    fn syntax_languages(&self) -> Vec<String> {
        self.inner.syntax_languages()
    }
}

#[test]
fn test_config_module_integration() {
    // Test that we can create and use configurations
    let config = VTCodeConfig::default();
    assert_eq!(config.agent.provider, vtcode_core::config::constants::defaults::DEFAULT_PROVIDER);
    assert_eq!(config.tools.default_policy, ToolPolicy::Prompt);

    // Test that we can load configuration from an isolated workspace with no
    // config file (defaults apply). Loading from "." would pick up any local
    // vtcode.toml (e.g. a custom provider), making this test non-deterministic.
    let temp_workspace = tempfile::tempdir().expect("Failed to create temp workspace");
    let provider_name = defaults::provider::with_config_defaults_provider_for_test(
        Arc::new(NoHomeDefaults { inner: defaults::current_config_defaults() }),
        || {
            let manager = ConfigManager::load_from_workspace(temp_workspace.path())
                .expect("Failed to load config from temp workspace");
            manager.config().agent.provider.clone()
        },
    );
    assert!(
        Provider::from_str(provider_name.as_str()).is_ok(),
        "unexpected provider '{}' in loaded config",
        provider_name
    );
}
