//! The code theme picker (`/theme code`) and its saved choice.
//!
//! The picker offers the themes that suit the current UI theme's lightness, so
//! it always changes the colors on screen. `/theme code <id>` can also set the
//! theme for the other lightness.

use anyhow::{Context, Result};
use std::path::Path;

use vtcode_core::config::SyntaxHighlightingConfig;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_tui_runtime::ui::theme;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::theme::{AUTO_CODE_THEME, code_theme, code_themes};
use vtcode_ui::tui::app::{InlineHandle, InlineListItem, InlineListSearchConfig, InlineListSelection};
use vtcode_ui::tui::ui::code_theme::{
    CodeThemeSelection, code_theme_selection, retire_older_theme, set_code_theme_selection,
};

use super::{ActivePalette, THEME_ACTIVE_BADGE, repaint_theme};
use crate::agent::runloop::ui_list;
use crate::agent::runloop::unified::display::persist_choice;

const OPEN_ACTION: &str = "code_theme:open";
const CHOICE_PREFIX: &str = "code_theme:set:";
/// Shown in the picker, where it is recolored as the selection moves.
const PREVIEW_LINE: &str = r#"`for file in *.rs; do echo "$file" | wc -c; done # preview`"#;

/// One of the two code themes, and what to set it to. `None` is Auto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CodeThemeChoice {
    light: bool,
    theme: Option<&'static str>,
}

impl CodeThemeChoice {
    /// Auto applies to the current UI theme's lightness, a theme to its own.
    pub(crate) fn parse(id: &str) -> Option<Self> {
        if id.eq_ignore_ascii_case(AUTO_CODE_THEME) {
            return Some(Self { light: theme::active_theme_is_light(), theme: None });
        }
        code_theme(id).map(|theme| Self { light: theme.light, theme: Some(theme.id) })
    }

    fn from_selection(selection: &InlineListSelection) -> Option<Self> {
        match selection {
            InlineListSelection::ConfigAction(action) => Self::parse(action.strip_prefix(CHOICE_PREFIX)?),
            _ => None,
        }
    }
}

fn choice_selection(id: &str) -> InlineListSelection {
    InlineListSelection::ConfigAction(format!("{CHOICE_PREFIX}{id}"))
}

pub(super) fn open_selection() -> InlineListSelection {
    InlineListSelection::ConfigAction(OPEN_ACTION.to_string())
}

const CODE_THEME_SEARCH_PLACEHOLDER: &str = "code theme name or id";

/// The row of the theme picker that leads to the code themes.
pub(super) fn open_row() -> InlineListItem {
    let current = code_theme_selection()
        .theme(theme::active_theme_is_light())
        .map_or("Auto", |id| code_theme(id).map_or(id, |theme| theme.label));
    let mut row = ui_list::choice(
        "Code theme".to_string(),
        Some(format!("Syntax colors: {current}. Press Enter to choose")),
        Some(open_selection()),
    );
    row.search_value = Some("code theme syntax highlighting colors".to_string());
    row
}

/// Show the picker for the current UI theme's lightness. `original` is the
/// saved selection, which a preview may have replaced on screen.
pub(crate) fn open(renderer: &mut AnsiRenderer, original: CodeThemeSelection) -> ActivePalette {
    let light = theme::active_theme_is_light();
    let current = original.theme(light).unwrap_or(AUTO_CODE_THEME);
    let scheme = scheme_name(light);

    let auto = (AUTO_CODE_THEME, "Auto", "Follows the UI theme".to_string());
    let themes = code_themes()
        .iter()
        .filter(|theme| theme.light == light)
        .map(|theme| (theme.id, theme.label, format!("id: {}", theme.id)));
    let items = std::iter::once(auto)
        .chain(themes)
        .map(|(id, label, subtitle)| {
            let mut row = ui_list::choice(label.to_string(), Some(subtitle), Some(choice_selection(id)));
            row.badge = (id == current).then(|| THEME_ACTIVE_BADGE.to_string());
            row.search_value = Some(format!("{label} {id}"));
            row
        })
        .collect();

    renderer.show_list_modal(
        "Code theme",
        vec![
            format!("Syntax colors used with {scheme} UI themes."),
            PREVIEW_LINE.to_string(),
        ],
        items,
        Some(choice_selection(current)),
        Some(InlineListSearchConfig {
            label: String::new(),
            placeholder: Some(CODE_THEME_SEARCH_PLACEHOLDER.to_string()),
            fuzzy: false,
        }),
    );
    ActivePalette::CodeTheme { original }
}

/// The text form of the picker, for sessions without inline UI.
pub(crate) fn render_list(renderer: &mut AnsiRenderer) -> Result<()> {
    renderer.line(MessageStyle::Info, "Available code themes:")?;
    renderer.line(MessageStyle::Info, &format!("  /theme code {AUTO_CODE_THEME} – Auto (follows the UI theme)"))?;
    for theme in code_themes() {
        let scheme = scheme_name(theme.light);
        renderer.line(MessageStyle::Info, &format!("  /theme code {} – {} ({scheme})", theme.id, theme.label))?;
    }
    Ok(())
}

pub(super) fn preview(original: CodeThemeSelection, selection: &InlineListSelection, handle: &InlineHandle) {
    if let Some(choice) = CodeThemeChoice::from_selection(selection) {
        apply(original.with_theme(choice.light, choice.theme), handle);
    }
}

pub(super) fn restore(original: CodeThemeSelection, handle: &InlineHandle) {
    if code_theme_selection() != original {
        apply(original, handle);
    }
}

/// Save the picked row. Returns false for a selection that is not a code theme.
pub(super) fn select(
    selection: &InlineListSelection,
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    workspace: &Path,
    vt_cfg: Option<&mut VTCodeConfig>,
) -> Result<bool> {
    let Some(choice) = CodeThemeChoice::from_selection(selection) else {
        return Ok(false);
    };
    choose(choice, renderer, handle, workspace, vt_cfg)?;
    Ok(true)
}

/// Use `choice` from now on, and save it.
pub(crate) fn choose(
    choice: CodeThemeChoice,
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    workspace: &Path,
    vt_cfg: Option<&mut VTCodeConfig>,
) -> Result<()> {
    apply(code_theme_selection().with_theme(choice.light, choice.theme), handle);
    let label = choice.theme.and_then(code_theme).map_or("Auto", |theme| theme.label);
    let scheme = scheme_name(choice.light);
    renderer.line(MessageStyle::Info, &format!("Code theme for {scheme} UI themes set to {label}"))?;

    let mut unsaved = SyntaxHighlightingConfig::default();
    let running = vt_cfg.map_or(&mut unsaved, |cfg| &mut cfg.syntax_highlighting);
    if let Err(err) = save(choice, running, workspace) {
        renderer.line(MessageStyle::Error, &format!("Failed to save the code theme in vtcode.toml: {err:#}"))?;
    }
    Ok(())
}

fn save(choice: CodeThemeChoice, running: &mut SyntaxHighlightingConfig, workspace: &Path) -> Result<()> {
    let value = choice.theme.unwrap_or(AUTO_CODE_THEME);
    let (slot, path) = if choice.light {
        (&mut running.light_theme, "syntax_highlighting.light_theme")
    } else {
        (&mut running.dark_theme, "syntax_highlighting.dark_theme")
    };
    value.clone_into(slot);
    persist_choice(workspace, path, value.into()).context("code theme")?;

    if retire_older_theme(running, choice.light) {
        persist_choice(workspace, "syntax_highlighting.theme", AUTO_CODE_THEME.into())
            .context("older theme setting")?;
    }
    Ok(())
}

fn apply(selection: CodeThemeSelection, handle: &InlineHandle) {
    set_code_theme_selection(selection);
    repaint_theme(handle);
}

fn scheme_name(light: bool) -> &'static str {
    if light { "light" } else { "dark" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_ui::tui::app::InlineCommand;
    use vtcode_ui::tui::ui::syntax_highlight::get_active_syntax_theme;

    /// Runs `test` under the dark Dracula UI theme with nothing chosen.
    fn with_dark_ui(test: impl FnOnce(&mut AnsiRenderer, &InlineHandle, &mut dyn FnMut() -> Vec<InlineCommand>)) {
        let previous = theme::active_theme_id();
        theme::set_active_theme("dracula").expect("built-in theme");
        set_code_theme_selection(CodeThemeSelection::default());
        let (sender, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(sender);
        let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
        test(&mut renderer, &handle, &mut || std::iter::from_fn(|| commands.try_recv().ok()).collect());
        set_code_theme_selection(CodeThemeSelection::default());
        theme::set_active_theme(&previous).expect("restore");
    }

    #[test]
    #[serial_test::serial]
    fn moving_through_the_picker_recolors_code_and_esc_restores_it() {
        with_dark_ui(|renderer, handle, commands| {
            let ActivePalette::CodeTheme { original } = open(renderer, code_theme_selection()) else {
                panic!("the code theme picker");
            };
            commands();

            preview(original, &choice_selection("nord"), handle);
            assert_eq!(get_active_syntax_theme(), "nord");
            assert!(
                commands()
                    .iter()
                    .any(|command| matches!(command, InlineCommand::SetTheme { .. }))
            );

            preview(original, &choice_selection(AUTO_CODE_THEME), handle);
            assert_eq!(get_active_syntax_theme(), "dracula", "Auto follows the UI theme");

            preview(original, &choice_selection("monokai"), handle);
            restore(original, handle);
            assert_eq!(get_active_syntax_theme(), "dracula");
        });
    }

    #[test]
    #[serial_test::serial]
    fn a_choice_survives_a_reload_and_beats_the_older_setting() {
        with_dark_ui(|renderer, handle, _| {
            let workspace = tempfile::tempdir().expect("workspace");
            // An existing workspace file keeps the write out of the user's config.
            let file = workspace.path().join("vtcode.toml");
            std::fs::write(&file, "[syntax_highlighting]\ntheme = \"monokai\"\n").expect("workspace config");
            let mut running = VTCodeConfig::default();
            running.syntax_highlighting.theme = "monokai".to_owned();
            set_code_theme_selection(CodeThemeSelection::from_config(&running.syntax_highlighting));
            let mut pick = |id: &str| {
                let selection = choice_selection(id);
                let saved = select(&selection, renderer, handle, workspace.path(), Some(&mut running));
                assert!(saved.expect("select"), "{id}");
                let text = std::fs::read_to_string(&file).expect("read");
                let reloaded: VTCodeConfig = toml::from_str(&text).expect("saved config");
                let reloaded = CodeThemeSelection::from_config(&reloaded.syntax_highlighting);
                assert_eq!(reloaded, CodeThemeSelection::from_config(&running.syntax_highlighting), "{id}");
                assert_eq!(reloaded, code_theme_selection(), "{id}");
                (reloaded.theme(true), reloaded.theme(false))
            };

            let light = Some("vitesse-light");
            assert_eq!(pick("nord"), (light, Some("nord")));
            assert_eq!(pick(AUTO_CODE_THEME), (light, None), "Auto is a choice too");
            assert_eq!(pick("ciapre-dark"), (light, Some("ciapre-dark")), "not the older Monokai");
            assert_eq!(pick("one-light"), (Some("one-light"), Some("ciapre-dark")), "one lightness at a time");
        });
    }

    #[test]
    #[serial_test::serial]
    fn only_catalog_themes_and_auto_are_choices() {
        with_dark_ui(|_, _, _| {
            assert_eq!(CodeThemeChoice::parse("AUTO"), Some(CodeThemeChoice { light: false, theme: None }));
            let light = CodeThemeChoice { light: true, theme: Some("github-light") };
            assert_eq!(CodeThemeChoice::parse("GitHub-Light"), Some(light));
            assert_eq!(CodeThemeChoice::parse("no-such-theme"), None);
            assert_eq!(CodeThemeChoice::from_selection(&open_selection()), None);
        });
    }
}
