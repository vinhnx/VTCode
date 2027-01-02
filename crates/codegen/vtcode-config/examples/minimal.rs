#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use assert_fs::TempDir;
use std::path::PathBuf;
use std::sync::Arc;
use vtcode_commons::reference::StaticWorkspacePaths;
use vtcode_config::ConfigManager;
use vtcode_config::defaults::{ConfigDefaultsProvider, WorkspacePathsDefaults, install_config_defaults_provider};

fn main() -> anyhow::Result<()> {
    // Create a disposable workspace that mimics a downstream project layout.
    let workspace = TempDir::new()?;
    let workspace_root = workspace.path().to_path_buf();
    let config_dir = workspace_root.join("config");

    std::fs::create_dir_all(&config_dir)?;
    std::fs::write(
        config_dir.join("vtcode.toml"),
        r#"
            [agent]
            provider = "anthropic"
            default_model = "claude-sonnet-5"
        "#
        .trim(),
    )?;

    // Wrap the custom workspace paths with a defaults provider so the loader
    // searches the new directories.
    let static_paths = StaticWorkspacePaths::new(&workspace_root, &config_dir);

    let defaults = WorkspacePathsDefaults::new(Arc::new(static_paths)).with_home_paths(Vec::<PathBuf>::new());
    let defaults: Arc<dyn ConfigDefaultsProvider> = Arc::new(defaults);

    // Swap the provider during the configuration load so downstream adopters
    // can bootstrap without touching global `.vtcode` directories.
    let previous = install_config_defaults_provider(Arc::clone(&defaults));
    let manager = ConfigManager::load_from_workspace(&workspace_root)?;

    println!(
        "Agent provider: {}\nSyntax theme: {}\nLanguages: {}",
        manager.config().agent.provider,
        defaults.syntax_theme(),
        defaults.syntax_languages().join(", "),
    );

    // Restore the original provider before exiting.
    let _restored = install_config_defaults_provider(previous);
    Ok(())
}
