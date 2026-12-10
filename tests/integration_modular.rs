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
    code::code_completion::{CompletionContext, CompletionEngine},
    code::code_quality::{FormattingOrchestrator, LintingOrchestrator, QualityMetrics},
    config::{
        ConfigManager, ToolPolicy, VTCodeConfig,
        defaults::{self, ConfigDefaultsProvider},
    },
    gemini::{Client, ClientConfig},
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
fn test_gemini_module_integration() {
    // Test that we can create a Gemini client with different configurations
    let client = Client::new("test_key".to_string(), "gemini-3-flash-preview".to_string());
    assert_eq!(client.config().user_agent, "vtcode/1.0.0");

    // Test different client configurations
    let high_throughput_config = ClientConfig::high_throughput();
    assert_eq!(high_throughput_config.pool_max_idle_per_host, 20);

    let low_memory_config = ClientConfig::low_memory();
    assert_eq!(low_memory_config.pool_max_idle_per_host, 3);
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

#[test]
fn test_code_completion_integration() {
    // Test that we can create completion engine and context
    let _engine = CompletionEngine::new();

    let context = CompletionContext::new(10, 5, "fn test".to_string(), "rust".to_string());

    assert!(context.is_completion_suitable());
    assert_eq!(context.language, "rust");
}

#[test]
fn test_code_quality_integration() {
    // Test that we can create orchestrators
    let _formatting = FormattingOrchestrator::new();
    let _linting = LintingOrchestrator::new();

    // Test quality metrics
    let metrics = QualityMetrics {
        total_files: 10,
        formatted_files: 8,
        lint_errors: 2,
        ..Default::default()
    };

    let score = metrics.quality_score();
    assert!(score > 0.0 && score <= 100.0);
}

#[test]
fn test_backward_compatibility() {
    // Test that all the old import patterns still work
    use vtcode_core::code::code_completion::CompletionEngine;
    use vtcode_core::code::code_quality::FormattingOrchestrator;
    use vtcode_core::config::VTCodeConfig;
    use vtcode_core::gemini::Client;

    // These should all compile and work as before
    let _client = Client::new("key".to_string(), "model".to_string());
    let _config = VTCodeConfig::default();
    let _engine = CompletionEngine::new();
    let _formatter = FormattingOrchestrator::new();
}
