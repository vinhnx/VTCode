use crate::agent::runloop::unified::shell::{detect_explicit_run_command, strip_run_command_prefixes};
use crate::agent::runloop::unified::tool_summary::render_command_segment;
use anyhow::{Context, Result};
use std::path::Path;
use vtcode_commons::diff_theme::DiffPalette;
use vtcode_core::command_safety::shell_parser::parse_shell_commands_tree_sitter;
use vtcode_core::config::constants::defaults;
use vtcode_core::config::loader::layers::ConfigLayerSource;
use vtcode_core::config::loader::{ConfigManager, VTCodeConfig};
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::config::{ConfigService, ConfigWriteRequest, ConfigWriteStrategy, ConfigWriteTarget};
use vtcode_core::utils::dot_config::update_theme_preference;
use vtcode_core::utils::style_helpers::{ColorPalette, render_styled};
use vtcode_tui_runtime::ui::theme;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineHandle;

pub(crate) async fn persist_theme_preference(
    renderer: &mut AnsiRenderer,
    workspace: &Path,
    theme_id: &str,
) -> Result<()> {
    let saved = save_theme_selection(workspace, theme_id).await;
    if let Err(err) = saved.preference {
        renderer.line(MessageStyle::Error, &format!("Failed to persist theme preference: {err:#}"))?;
    }
    if let Err(err) = saved.config {
        renderer.line(MessageStyle::Error, &format!("Failed to persist theme in vtcode.toml: {err}"))?;
    }
    Ok(())
}

/// Outcome of saving a theme to its two homes. The user preference decides the
/// theme of workspaces that set none, so both shells must write both.
pub(crate) struct SavedTheme {
    pub(crate) preference: Result<()>,
    pub(crate) config: Result<()>,
}

pub(crate) async fn save_theme_selection(workspace: &Path, theme_id: &str) -> SavedTheme {
    SavedTheme {
        preference: update_theme_preference(theme_id).await.map_err(anyhow::Error::from),
        config: persist_theme_config(workspace, theme_id),
    }
}

pub(crate) fn sync_runtime_theme_selection(
    config: &mut CoreAgentConfig,
    vt_cfg: Option<&mut VTCodeConfig>,
    theme_id: &str,
) {
    config.theme = theme_id.to_string();
    if let Some(vt_cfg) = vt_cfg {
        vt_cfg.agent.theme = theme_id.to_string();
    }
}

/// Save the diff palette and keep the running configuration in step.
pub(crate) fn persist_diff_palette(
    renderer: &mut AnsiRenderer,
    workspace: &Path,
    vt_cfg: Option<&mut VTCodeConfig>,
    palette: DiffPalette,
) -> Result<()> {
    if let Some(vt_cfg) = vt_cfg {
        vt_cfg.ui.diff_palette = palette;
    }
    let saved = toml::Value::try_from(palette)
        .context("Failed to serialize the diff palette")
        .and_then(|value| persist_choice(workspace, "ui.diff_palette", value));
    if let Err(err) = saved {
        renderer.line(MessageStyle::Error, &format!("Failed to persist diff palette in vtcode.toml: {err:#}"))?;
    }
    Ok(())
}

/// Save one setting of the workspace, or of the user when only they have a file.
pub(crate) fn persist_choice(workspace: &Path, path: &str, value: toml::Value) -> Result<()> {
    let manager = ConfigManager::load_from_workspace(workspace)
        .with_context(|| format!("Failed to load configuration to update {path}"))?;
    write_explicit_choice(&manager, workspace, path, value)
}

/// Write `value` even when it equals the default, which a sparse save drops.
fn write_explicit_choice(manager: &ConfigManager, workspace: &Path, path: &str, value: toml::Value) -> Result<()> {
    let in_layer = |accept: fn(&ConfigLayerSource) -> bool| {
        manager
            .layer_stack()
            .layers()
            .iter()
            .any(|layer| layer.is_enabled() && accept(&layer.source))
    };
    let only_user_file = in_layer(|source| matches!(source, ConfigLayerSource::User { .. }))
        && !in_layer(|source| matches!(source, ConfigLayerSource::Workspace { .. }));
    ConfigService::write(ConfigWriteRequest {
        workspace: workspace.to_path_buf(),
        target: if only_user_file {
            ConfigWriteTarget::User
        } else {
            ConfigWriteTarget::Workspace
        },
        path: path.to_owned(),
        value,
        strategy: ConfigWriteStrategy::Replace,
        expected_layer_version: None,
    })
    .with_context(|| format!("Failed to save {path} to configuration"))?;
    Ok(())
}

fn persist_theme_config(workspace: &Path, theme_id: &str) -> Result<()> {
    let mut manager =
        ConfigManager::load_from_workspace(workspace).context("Failed to load configuration for theme update")?;
    if theme_id == defaults::DEFAULT_THEME {
        // A sparse save drops default values, and an unset theme follows the
        // terminal, so the default has to be written out to count as a choice.
        return write_explicit_choice(&manager, workspace, "agent.theme", toml::Value::String(theme_id.to_owned()));
    }
    let mut config = manager.config().clone();
    if config.agent.theme != theme_id {
        config.agent.theme = theme_id.to_string();
        manager.save_config(&config).context("Failed to save theme to configuration")?;
    }
    Ok(())
}

/// Display a user message using the active user styling
pub(crate) fn display_user_message(renderer: &mut AnsiRenderer, message: &str) -> Result<()> {
    if super::webmcp::is_turn_handoff(message) {
        return super::webmcp::display_turn_handoff(renderer, message);
    }
    let rendered = highlight_shell_user_input(message).unwrap_or_else(|| message.to_string());
    renderer.line(MessageStyle::User, &rendered)
}

pub(crate) fn reset_inline_input(handle: &InlineHandle, placeholder: Option<String>) {
    handle.clear_input();
    handle.set_placeholder(placeholder);
}

fn strip_matching_backticks(input: &str) -> &str {
    strip_enclosing_backticks(input).map_or(input, |(inner, _, _)| inner)
}

/// Split `` `command` `` into its inner text plus the trimmed byte offsets.
///
/// Returns `None` unless the trimmed input starts and ends with a backtick.
/// The offsets let callers preserve surrounding whitespace when re-rendering.
fn strip_enclosing_backticks(input: &str) -> Option<(&str, usize, usize)> {
    let trimmed = input.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('`') && trimmed.ends_with('`') {
        let leading_len = input.len() - input.trim_start().len();
        let trailing_len = input.len() - input.trim_end().len();
        Some((&trimmed[1..trimmed.len() - 1], leading_len, trailing_len))
    } else {
        None
    }
}

/// `command` in the code theme, like the commands the agent runs.
fn highlight_shell_command(command: &str) -> String {
    let command = strip_matching_backticks(command);
    let palette = ColorPalette::default();
    let command_color = theme::active_styles().primary.get_fg_color().unwrap_or(palette.success);
    render_command_segment(command, command_color, palette.muted, true)
}

fn is_valid_bash_grammar(command: &str) -> bool {
    parse_shell_commands_tree_sitter(command)
        .map(|commands| !commands.is_empty())
        .unwrap_or(false)
}

/// Text around a command that is not part of it.
fn quiet(text: &str) -> String {
    render_styled(text, ColorPalette::default().muted, None)
}

fn highlight_shell_user_input(message: &str) -> Option<String> {
    let leading_ws_len = message.chars().take_while(|ch| ch.is_whitespace()).count();
    let leading_ws_bytes = message
        .char_indices()
        .nth(leading_ws_len)
        .map(|(idx, _)| idx)
        .unwrap_or(message.len());
    let trimmed = &message[leading_ws_bytes..];

    if let Some(rest) = trimmed.strip_prefix('!') {
        let command = rest.trim();
        if command.is_empty() || !is_valid_bash_grammar(strip_matching_backticks(command)) {
            return None;
        }
        let prefix_len = rest.len() - rest.trim_start().len();
        let prefix = quiet(&format!("{}!{}", &message[..leading_ws_bytes], &rest[..prefix_len]));
        return Some(format!("{}{}", prefix, highlight_shell_command(command)));
    }

    if let Some((prefix_end, command)) = extract_run_command_for_highlight(trimmed) {
        detect_explicit_run_command(trimmed)?;
        if !is_valid_bash_grammar(strip_matching_backticks(command)) {
            return None;
        }
        let prefix = &trimmed[..prefix_end];
        let prefix_rendered = quiet(&format!("{}{}", &message[..leading_ws_bytes], prefix));
        return Some(format!("{}{}", prefix_rendered, highlight_shell_command_preserve_text(command)));
    }

    None
}

#[cfg(test)]
mod theme_sync_tests {
    use super::sync_runtime_theme_selection;
    use std::collections::BTreeMap;
    use vtcode_core::config::core::PromptCachingConfig;
    use vtcode_core::config::loader::VTCodeConfig;
    use vtcode_core::config::types::{AgentConfig as CoreAgentConfig, ModelSelectionSource, UiSurfacePreference};
    use vtcode_core::core::agent::snapshots::{
        DEFAULT_CHECKPOINTS_ENABLED, DEFAULT_MAX_AGE_DAYS, DEFAULT_MAX_SNAPSHOTS,
    };

    fn runtime_config(theme: &str) -> CoreAgentConfig {
        CoreAgentConfig {
            model: "gpt-5.6-sol".to_string(),
            api_key: String::new(),
            provider: "openai".to_string(),
            api_key_env: "OPENAI_API_KEY".to_string(),
            workspace: std::env::temp_dir(),
            verbose: false,
            quiet: false,
            theme: theme.to_string(),
            reasoning_effort: Default::default(),
            ui_surface: UiSurfacePreference::default(),
            prompt_cache: PromptCachingConfig::default(),
            model_source: ModelSelectionSource::WorkspaceConfig,
            custom_api_keys: BTreeMap::new(),
            checkpointing_enabled: DEFAULT_CHECKPOINTS_ENABLED,
            checkpointing_storage_dir: None,
            checkpointing_max_snapshots: DEFAULT_MAX_SNAPSHOTS,
            checkpointing_max_age_days: Some(DEFAULT_MAX_AGE_DAYS),
            max_conversation_turns: 1000,
            model_behavior: None,
        }
    }

    #[test]
    fn sync_runtime_theme_selection_updates_runtime_and_loaded_config() {
        let mut runtime = runtime_config("ansi");
        let mut vt_cfg = VTCodeConfig::default();
        vt_cfg.agent.theme = "ansi".to_string();

        sync_runtime_theme_selection(&mut runtime, Some(&mut vt_cfg), "vitesse-light");

        assert_eq!(runtime.theme, "vitesse-light");
        assert_eq!(vt_cfg.agent.theme, "vitesse-light");
    }
}

fn highlight_shell_command_preserve_text(command: &str) -> String {
    if let Some((inner, leading_len, trailing_len)) = strip_enclosing_backticks(command) {
        let leading = &command[..leading_len];
        let trailing = &command[command.len() - trailing_len..];
        return format!("{}`{}`{}", leading, highlight_shell_command(inner), trailing);
    }
    highlight_shell_command(command)
}

fn extract_run_command_for_highlight(input: &str) -> Option<(usize, &str)> {
    if !input.to_ascii_lowercase().starts_with("run ") {
        return None;
    }

    let mut index = 3usize;
    while let Some(ch) = input[index..].chars().next() {
        if !ch.is_whitespace() {
            break;
        }
        index += ch.len_utf8();
    }
    if index >= input.len() {
        return None;
    }

    let command = strip_run_command_prefixes(&input[index..]);
    if command.is_empty() {
        return None;
    }

    let command_start = input.len().saturating_sub(command.len());
    Some((command_start, command))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_core::utils::ansi_parser::strip_ansi;

    #[test]
    fn diff_palette_choice_is_saved_both_ways() {
        let workspace = tempfile::tempdir().expect("workspace");
        // An existing workspace file keeps the write out of the user's config.
        let file = workspace.path().join("vtcode.toml");
        std::fs::write(&file, "[ui]\ndiff_preview_mode = \"side-by-side\"\n").expect("workspace config");
        let (sender, _commands) = tokio::sync::mpsc::unbounded_channel();
        let mut renderer = AnsiRenderer::with_inline_ui(InlineHandle::new_for_tests(sender), Default::default());
        let mut running = VTCodeConfig::default();

        for (palette, name) in [
            (DiffPalette::ColorblindDark, "colorblind-dark"),
            (DiffPalette::Default, "default"),
        ] {
            persist_diff_palette(&mut renderer, workspace.path(), Some(&mut running), palette).expect("save");

            let saved: toml::Value = toml::from_str(&std::fs::read_to_string(&file).expect("read")).expect("toml");
            assert_eq!(saved["ui"]["diff_palette"].as_str(), Some(name));
            assert_eq!(saved["ui"]["diff_preview_mode"].as_str(), Some("side-by-side"));
            assert_eq!(running.ui.diff_palette, palette);
        }
    }

    #[test]
    fn highlights_run_prefix_user_input() {
        let highlighted = highlight_shell_user_input("run cargo fmt").expect("should highlight");
        assert_eq!(strip_ansi(&highlighted), "run cargo fmt");
        assert!(highlighted.contains("cargo"));
        assert!(highlighted.contains("fmt"));
    }

    #[test]
    fn highlights_bang_prefix_user_input() {
        let highlighted = highlight_shell_user_input("!echo $HOME").expect("should highlight");
        assert_eq!(strip_ansi(&highlighted), "!echo $HOME");
    }

    /// A typed command and one the agent runs share the code theme's colors.
    #[test]
    #[serial_test::serial]
    fn typed_commands_take_the_code_theme() {
        use vtcode_commons::color_policy::{ColorOutputPolicy, ColorOutputPolicySource, set_color_output_policy};
        use vtcode_ui::tui::ui::code_theme::{CodeThemeSelection, code_theme_selection, set_code_theme_selection};

        let original_colors = vtcode_commons::color_policy::current_color_output_policy();
        let original_theme = theme::active_theme_id();
        let original_code_theme = code_theme_selection();
        let render = |enabled, code_theme: &str| {
            set_color_output_policy(ColorOutputPolicy {
                enabled,
                source: ColorOutputPolicySource::CliColorAlways,
            });
            let config = vtcode_core::config::SyntaxHighlightingConfig {
                dark_theme: code_theme.to_owned(),
                ..Default::default()
            };
            set_code_theme_selection(CodeThemeSelection::from_config(&config));
            highlight_shell_user_input("!echo \"hi\" | wc -c").expect("should highlight")
        };
        theme::set_active_theme("ciapre-dark").expect("theme");

        let nord = render(true, "nord");
        let dracula = render(true, "dracula");
        let lines = highlight_shell_user_input("!make  -j2\nmake install # done").expect("should highlight");
        let plain = render(false, "nord");

        set_color_output_policy(original_colors);
        theme::set_active_theme(&original_theme).expect("theme");
        set_code_theme_selection(original_code_theme);
        assert!(nord.contains("38;2;163;190;140"), "Nord's string color: {nord:?}");
        assert_ne!(nord, dracula);
        assert_eq!(strip_ansi(&lines), "!make  -j2\nmake install # done", "every line and space stays");
        let second_line = lines.split_once('\n').expect("two lines").1;
        assert!(second_line.contains("38;2;80;250;123mmake"), "Dracula's function color: {lines:?}");
        assert_eq!(strip_ansi(&nord), "!echo \"hi\" | wc -c");
        assert_eq!(plain, "!echo \"hi\" | wc -c", "no color codes when color is off");
    }

    #[test]
    fn skips_natural_language_run_input() {
        assert!(highlight_shell_user_input("run the tests").is_none());
    }

    #[test]
    fn strips_backticks_from_explicit_run_command() {
        let highlighted = highlight_shell_user_input("run `cargo fmt`").expect("should highlight");
        assert_eq!(strip_ansi(&highlighted), "run `cargo fmt`");
        assert!(highlighted.contains("cargo"));
        assert!(highlighted.contains("fmt"));
    }

    #[test]
    fn preserves_text_with_unix_command_wrapper() {
        let highlighted = highlight_shell_user_input("run unix command ls -la").expect("should highlight");
        assert_eq!(strip_ansi(&highlighted), "run unix command ls -la");
    }

    #[test]
    fn preserves_text_with_mixed_wrappers() {
        let highlighted = highlight_shell_user_input("run command please cargo check").expect("should highlight");
        assert_eq!(strip_ansi(&highlighted), "run command please cargo check");
    }

    #[test]
    fn skips_highlighting_for_invalid_bash_grammar() {
        assert!(highlight_shell_user_input("run )(").is_none());
        assert!(highlight_shell_user_input("! )(").is_none());
    }
}
