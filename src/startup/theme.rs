use std::path::Path;

use anyhow::{Context, Result};
use vtcode_config::root::ColorSchemeMode;
use vtcode_core::cli::args::Cli;
use vtcode_core::config::loader::{ConfigManager, VTCodeConfig};
use vtcode_core::load_user_config;
use vtcode_core::utils::dot_config::DotConfig;
use vtcode_tui_runtime::ui::theme::{self as ui_theme, DEFAULT_THEME_ID};
use vtcode_ui::tui::ui::code_theme::{CodeThemeSelection, set_code_theme_selection};

/// Resolved theme selection together with the user dot-config that was loaded
/// during resolution (if available). Returning the loaded config avoids a
/// redundant `load_user_config()` call in the interactive caller when it needs
/// to check whether the theme preference actually changed.
pub(super) struct ThemeResolution {
    pub theme: String,
    pub loaded_dot_config: Option<DotConfig>,
}

/// Whether any enabled layer explicitly records `key`. The effective value
/// always carries a struct default, so only the explicit key distinguishes a
/// recorded choice from the compiled default.
pub(crate) fn explicitly_recorded(workspace: &Path, key: &str) -> bool {
    ConfigManager::load_from_workspace(workspace)
        .map(|manager| manager.has_explicit_dotted_key(key))
        .unwrap_or(false)
}

/// The built-in theme for a user who has not chosen one.
pub(super) fn theme_for_scheme_mode(mode: ColorSchemeMode) -> &'static str {
    match mode {
        ColorSchemeMode::Auto | ColorSchemeMode::Unknown => ui_theme::suggest_theme_for_terminal(),
        ColorSchemeMode::Light => "vitesse-light",
        ColorSchemeMode::Dark => DEFAULT_THEME_ID,
    }
}

/// Resolve and activate the theme. `fit_terminal` says that nobody chose one,
/// so the configured value is only the compiled default and the theme follows
/// the terminal background instead.
pub(super) async fn determine_theme(
    args: &Cli,
    config: &VTCodeConfig,
    fit_terminal: bool,
    read_user_preference: bool,
) -> Result<ThemeResolution> {
    let color_config = ui_theme::ColorAccessibilityConfig {
        minimum_contrast: config.ui.effective_minimum_contrast(),
        bold_is_bright: config.ui.bold_is_bright,
        safe_colors_only: config.ui.safe_colors_only,
    };
    ui_theme::set_color_accessibility_config(color_config);
    vtcode_commons::diff_theme::set_diff_palette(config.ui.diff_palette);
    set_code_theme_selection(CodeThemeSelection::from_config(&config.syntax_highlighting));

    let loaded_dot = read_user_preference.then(load_user_config);
    let loaded_dot = match loaded_dot {
        Some(load) => load.await.ok(),
        None => None,
    };
    let user_theme_pref = loaded_dot.as_ref().and_then(|dot| {
        let trimmed = dot.preferences.theme.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    });

    let config_theme = if fit_terminal && args.theme.is_none() {
        // The terminal's background is known only once the probe is done.
        crate::agent::probe::finish_terminal_palette_probe().await;
        theme_for_scheme_mode(config.ui.color_scheme_mode)
    } else {
        config.agent.theme.trim()
    };
    let mut theme_selection = args
        .theme
        .clone()
        .or_else(|| (!config_theme.is_empty()).then(|| config_theme.to_string()))
        .or(user_theme_pref)
        .unwrap_or_else(|| theme_for_scheme_mode(config.ui.color_scheme_mode).to_owned());

    if let Err(err) = ui_theme::set_active_theme(&theme_selection) {
        if args.theme.is_some() {
            return Err(err.context(format!("Failed to activate theme '{theme_selection}'")));
        }

        theme_selection = DEFAULT_THEME_ID.to_owned();
        ui_theme::set_active_theme(&theme_selection)
            .with_context(|| format!("Failed to activate theme '{theme_selection}'"))?;
    }

    let validation = ui_theme::validate_theme_contrast(&theme_selection);
    for warning in &validation.warnings {
        tracing::debug!(theme = %theme_selection, warning = %warning, "Theme contrast warning");
    }

    if !ui_theme::theme_matches_terminal_scheme(&theme_selection) {
        let scheme_kind = if ui_theme::is_light_theme(&theme_selection) {
            "light"
        } else {
            "dark"
        };
        tracing::warn!(
            theme = %theme_selection,
            "Theme '{}' is {} but your terminal appears {}. \
             The theme background is painted automatically for readability. \
             Set ui.color_scheme_mode = \"auto\" in vtcode.toml or pick a matching theme.",
            theme_selection,
            scheme_kind,
            if scheme_kind == "light" { "dark" } else { "light" },
        );
    }

    Ok(ThemeResolution {
        theme: theme_selection,
        loaded_dot_config: loaded_dot,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use vtcode_commons::ansi_capabilities::{ColorScheme, set_color_scheme_override};

    #[tokio::test]
    #[serial_test::serial]
    async fn an_unchosen_theme_follows_the_terminal_background() {
        let previous = ui_theme::active_theme_id();
        let resolve = async |flags: &[&str], scheme, configured: &str, fit_terminal| {
            let args = Cli::parse_from(["vtcode"].iter().chain(flags));
            let mut config = VTCodeConfig::default();
            config.agent.theme = configured.to_owned();
            set_color_scheme_override(Some(scheme));
            let resolved = determine_theme(&args, &config, fit_terminal, false).await;
            set_color_scheme_override(None);
            resolved.expect("a built-in theme").theme
        };

        let light = resolve(&[], ColorScheme::Light, DEFAULT_THEME_ID, true).await;
        let dark = resolve(&[], ColorScheme::Dark, DEFAULT_THEME_ID, true).await;
        let chosen = resolve(&[], ColorScheme::Light, DEFAULT_THEME_ID, false).await;
        let flag = resolve(&["--theme", "mono"], ColorScheme::Light, DEFAULT_THEME_ID, true).await;
        ui_theme::set_active_theme(&previous).expect("restore the active theme");

        assert_eq!(light, "vitesse-light");
        assert_eq!(dark, DEFAULT_THEME_ID);
        assert_eq!(chosen, DEFAULT_THEME_ID, "a recorded theme wins over the terminal");
        assert_eq!(flag, "mono");
    }
}
