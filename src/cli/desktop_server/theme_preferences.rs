//! Persist Desktop theme selections through the CLI's layered config writer.
use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::agent::runloop::unified::display::save_theme_selection;

pub(super) async fn persist(workspace: PathBuf, theme: String) -> Result<String> {
    validate_theme(&theme)?;
    let saved = save_theme_selection(&workspace, &theme).await;
    saved.config.context("failed to save CLI theme to configuration")?;
    if let Err(error) = saved.preference {
        // The workspace keeps the theme; only the default for others is lost.
        tracing::warn!(target: "vtcode.desktop", %error, "failed to save the user theme preference");
    }
    Ok(theme)
}

fn validate_theme(theme: &str) -> Result<()> {
    vtcode_ui::theme::ensure_theme(theme).context("unsupported built-in VT Code theme")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_core::config::loader::ConfigManager;

    #[test]
    fn only_registered_cli_themes_can_be_saved() {
        assert!(validate_theme("ciapre-blue").is_ok());
        assert!(validate_theme("system-dark").is_err());
        assert!(validate_theme("../../vtcode.toml").is_err());
    }

    #[tokio::test]
    async fn choosing_the_default_theme_records_it() {
        let _user = super::super::tests::IsolatedUserConfig::new();
        let directory = tempfile::tempdir().expect("temporary directory");
        let default = vtcode_ui::theme::DEFAULT_THEME_ID;
        persist(directory.path().to_path_buf(), default.into())
            .await
            .expect("save the default theme");
        let reloaded = ConfigManager::load_from_workspace(directory.path()).expect("reload workspace config");
        assert!(reloaded.has_explicit_dotted_key("agent.theme"), "an unset theme would follow the terminal");
        assert_eq!(reloaded.config().agent.theme, default);
    }

    #[tokio::test]
    async fn desktop_theme_sync_uses_the_cli_config_writer_without_discarding_comments() {
        let _user = super::super::tests::IsolatedUserConfig::new();
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("vtcode.toml");
        std::fs::write(&path, "# local user note\n[agent]\ntheme = \"ciapre\"\n").expect("initial config");
        let selected = persist(directory.path().to_path_buf(), "ciapre-blue".into())
            .await
            .expect("save theme through CLI workspace writer");
        assert_eq!(selected, "ciapre-blue");

        let saved = std::fs::read_to_string(path).expect("saved config");
        assert!(saved.contains("# local user note"));
        let reloaded = ConfigManager::load_from_workspace(directory.path()).expect("reload workspace config");
        assert_eq!(reloaded.config().agent.theme, "ciapre-blue");
        let preferences = vtcode_core::utils::dot_config::load_user_config()
            .await
            .expect("user preferences");
        assert_eq!(preferences.preferences.theme, "ciapre-blue", "other workspaces inherit the choice, as in the CLI");
    }
}
