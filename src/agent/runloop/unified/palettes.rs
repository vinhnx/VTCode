use crate::agent::runloop::ui_list;
use std::time::Duration;

use anyhow::Result;
use chrono::Local;

use vtcode_commons::diff_theme::{DIFF_PALETTE_ENV, DiffPalette, configured_diff_palette, set_diff_palette};
use vtcode_commons::ui_protocol::{InlineStatus, InlineTone};
use vtcode_core::config::loader::{ConfigManager, VTCodeConfig};
use vtcode_core::utils::session_archive::SessionListing;
use vtcode_tui_runtime::ui::theme;
use vtcode_tui_runtime::ui::{inline_theme_from_core_styles, to_tui_appearance, to_tui_fullscreen};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{
    InlineHandle, InlineListItem, InlineListSearchConfig, InlineListSelection, TransientRequest,
};
use vtcode_ui::tui::core::convert_style;
use vtcode_ui::tui::ui::code_theme::{CodeThemeSelection, code_theme_selection, set_code_theme_selection};

use crate::agent::runloop::slash_commands::SessionPaletteMode;
use crate::agent::runloop::ui::build_inline_header_context;
use crate::agent::runloop::unified::settings_interactive::secrets::{self, SecretPaletteConfig};
use crate::agent::runloop::unified::settings_interactive::{
    ACTION_BACK, ACTION_OPEN_ROOT, ACTION_RELOAD, ACTION_RESET, ACTION_RESET_CANCEL, ACTION_RESET_CONFIRM,
    SettingsApplyOutcome, SettingsPaletteState, apply_settings_action, parent_view_path, show_settings_palette,
};
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::url_guard::UrlGuardPrompt;
use crate::agent::runloop::welcome::SessionBootstrap;

pub(crate) mod code_theme;

use super::display::{persist_diff_palette, persist_theme_preference, sync_runtime_theme_selection};

const THEME_PALETTE_TITLE: &str = "Theme";
const THEME_ACTIVE_BADGE: &str = "Active";
const THEME_SEARCH_PLACEHOLDER: &str = "name, id, appearance, or \"code\"";
const DIFF_PALETTE_ACTION: &str = "ui.diff_palette:toggle";
const SESSION_FORK_PALETTE_TITLE: &str = "Fork session";
const SESSION_FORK_MODE_PALETTE_TITLE: &str = "Fork mode";
const SESSION_RESUME_PALETTE_TITLE: &str = "Resume session";
const SESSIONS_LATEST_BADGE: &str = "Latest";
const SESSIONS_SEARCH_PLACEHOLDER: &str = "workspace, provider, model, date";
const MODE_PALETTE_TITLE: &str = "Agent mode";
const MODE_SEARCH_PLACEHOLDER: &str = "name or description";
pub(crate) const MODE_ACTION_PREFIX: &str = "mode:";

#[derive(Clone)]
pub(crate) enum ActivePalette {
    Theme {
        original_theme_id: String,
        /// Saved diff palette, restored when the preview is left.
        original_diff_palette: DiffPalette,
    },
    CodeTheme {
        /// Saved code themes, restored when the preview is left.
        original: CodeThemeSelection,
    },
    Sessions {
        mode: SessionPaletteMode,
        listings: Vec<SessionListing>,
        limit: usize,
        show_all: bool,
    },
    ForkMode {
        session_id: String,
        listings: Vec<SessionListing>,
        limit: usize,
        show_all: bool,
    },
    Settings {
        state: Box<SettingsPaletteState>,
        esc_armed: bool,
    },
    Mode,
    UrlGuard {
        prompt: UrlGuardPrompt,
        previous: Option<Box<ActivePalette>>,
    },
}

pub(crate) fn show_theme_palette(renderer: &mut AnsiRenderer) -> Result<bool> {
    let current_id = theme::active_theme_id();
    let current_label = theme::active_theme_label().to_string();
    let mut items = Vec::new();

    for id in theme::available_themes() {
        let label = theme::theme_label(id).unwrap_or(id);
        let badge = if id == current_id {
            Some(THEME_ACTIVE_BADGE.to_string())
        } else {
            None
        };
        let scheme_hint = if theme::is_light_theme(id) { "light" } else { "dark" };
        let mut row = ui_list::choice(
            label.to_string(),
            Some(format!("id: {id} • {scheme_hint}")),
            Some(InlineListSelection::Theme(id.to_string())),
        );
        row.badge = badge;
        row.search_value = Some(theme_search_value(id, label));
        items.push(row);
    }

    if items.is_empty() {
        renderer.line(MessageStyle::Info, "No themes available.")?;
        return Ok(false);
    }

    items.push(code_theme::open_row());
    items.push(diff_palette_row());

    let lines = vec![format!("The active theme is {current_label}.")];
    renderer.show_list_modal(
        THEME_PALETTE_TITLE,
        lines,
        items,
        Some(InlineListSelection::Theme(current_id)),
        Some(InlineListSearchConfig {
            placeholder: Some(THEME_SEARCH_PLACEHOLDER.to_string()),
            ..Default::default()
        }),
    );

    Ok(true)
}

fn diff_palette_selection() -> InlineListSelection {
    InlineListSelection::ConfigAction(DIFF_PALETTE_ACTION.to_string())
}

/// The row under the themes that turns the colorblind-friendly diffs on or off.
fn diff_palette_row() -> InlineListItem {
    let subtitle = if DiffPalette::env_override().is_some() {
        format!("{DIFF_PALETTE_ENV} is set and overrides this choice")
    } else {
        "Blue additions and red deletions. Press Enter to turn on or off".to_string()
    };
    let mut row = ui_list::choice(
        "Colorblind-friendly diffs (dark themes)".to_string(),
        Some(subtitle),
        Some(diff_palette_selection()),
    );
    row.badge = (configured_diff_palette() == DiffPalette::ColorblindDark).then(|| THEME_ACTIVE_BADGE.to_string());
    row.search_value = Some("colorblind friendly diff colors palette blue red accessibility".to_string());
    row
}

fn toggled_diff_palette(palette: DiffPalette) -> DiffPalette {
    match palette {
        DiffPalette::Default => DiffPalette::ColorblindDark,
        DiffPalette::ColorblindDark => DiffPalette::Default,
    }
}

/// Activate a theme and diff palette and repaint the screen with them.
fn apply_theme_colors(handle: &InlineHandle, theme_id: &str, diff_palette: DiffPalette) -> Result<()> {
    theme::set_active_theme(theme_id)?;
    set_diff_palette(diff_palette);
    repaint_theme(handle);
    Ok(())
}

fn repaint_theme(handle: &InlineHandle) {
    handle.set_theme(inline_theme_from_core_styles(&theme::active_styles()));
    apply_prompt_style(handle);
    handle.force_redraw();
}

fn theme_search_value(theme_id: &str, theme_label: &str) -> String {
    format!("{theme_label} {theme_id} theme appearance colors")
}

pub(crate) fn show_mode_palette(
    renderer: &mut AnsiRenderer,
    specs: &[vtcode_config::SubagentSpec],
    current_name: &str,
) -> Result<bool> {
    let primary_specs: Vec<_> = specs.iter().filter(|s| s.is_primary()).collect();

    if primary_specs.is_empty() {
        renderer.line(MessageStyle::Info, "No primary agents available.")?;
        return Ok(false);
    }

    let mut items = Vec::new();
    let mut canonical_current = current_name;
    let mut current_label = current_name;
    for spec in &primary_specs {
        let is_current = spec.name.eq_ignore_ascii_case(current_name);
        if is_current {
            canonical_current = spec.name.as_str();
            current_label = spec.display_name();
        }
        let badge = if is_current { Some("Active".to_string()) } else { None };
        let subtitle = Some(spec.description.clone());
        items.push(InlineListItem {
            title: spec.display_name().to_owned(),
            subtitle,
            badge,
            selection: Some(InlineListSelection::ConfigAction(format!("{}{}", MODE_ACTION_PREFIX, spec.name))),
            search_value: Some(format!("{} {} {} agent mode", spec.name, spec.display_name(), spec.description)),
            ..Default::default()
        });
    }

    renderer.show_list_modal(
        MODE_PALETTE_TITLE,
        vec![format!("The current agent is {current_label}.")],
        items,
        Some(InlineListSelection::ConfigAction(format!("{MODE_ACTION_PREFIX}{canonical_current}"))),
        Some(InlineListSearchConfig {
            placeholder: Some(MODE_SEARCH_PLACEHOLDER.to_string()),
            ..Default::default()
        }),
    );

    Ok(true)
}

fn session_search_value(
    listing: &SessionListing,
    ended_local: &str,
    duration_label: &str,
    tool_count: usize,
) -> String {
    let tool_names = if listing.snapshot.distinct_tools.is_empty() {
        String::new()
    } else {
        listing.snapshot.distinct_tools.join(" ")
    };

    format!(
        "{} {} {} {} {} {} {} messages {} msgs {} tools {} {} {}",
        listing.snapshot.metadata.workspace_label,
        listing.snapshot.metadata.workspace_path,
        listing.snapshot.metadata.model,
        listing.snapshot.metadata.provider,
        ended_local,
        duration_label,
        listing.snapshot.total_messages,
        listing.snapshot.total_messages,
        tool_count,
        tool_names,
        listing.snapshot.metadata.theme,
        listing.snapshot.metadata.reasoning_effort,
    )
}

pub(crate) fn show_sessions_palette(
    renderer: &mut AnsiRenderer,
    mode: SessionPaletteMode,
    listings: &[SessionListing],
) -> Result<bool> {
    if listings.is_empty() {
        renderer.line(MessageStyle::Info, "No archived sessions found.")?;
        return Ok(false);
    }

    let mut items = Vec::with_capacity(listings.len());
    for (index, listing) in listings.iter().enumerate() {
        let ended_local = listing.snapshot.ended_at.with_timezone(&Local).format("%Y-%m-%d %H:%M");
        let duration = listing.snapshot.ended_at.signed_duration_since(listing.snapshot.started_at);
        let duration_std = duration.to_std().unwrap_or_else(|_| Duration::from_secs(0));
        let duration_label = vtcode_commons::message_timestamp::format_turn_elapsed(duration_std);
        let tool_count = listing.snapshot.distinct_tools.len();
        let detail = format!(
            "{} • {} / {} • {} • {} msgs • {} tools",
            ended_local,
            listing.snapshot.metadata.provider,
            listing.snapshot.metadata.model,
            duration_label,
            listing.snapshot.total_messages,
            tool_count,
        );
        let badge = (index == 0).then(|| SESSIONS_LATEST_BADGE.to_string());
        items.push(InlineListItem {
            title: listing.snapshot.metadata.workspace_label.clone(),
            subtitle: Some(detail),
            badge,
            selection: Some(InlineListSelection::Session(listing.identifier())),
            search_value: Some(session_search_value(listing, &ended_local.to_string(), &duration_label, tool_count)),
            ..Default::default()
        });
    }

    let title = match mode {
        SessionPaletteMode::Resume => SESSION_RESUME_PALETTE_TITLE,
        SessionPaletteMode::Fork => SESSION_FORK_PALETTE_TITLE,
    };

    let action_noun = match mode {
        SessionPaletteMode::Resume => "resumed",
        SessionPaletteMode::Fork => "forked",
    };
    let lines = vec![format!(
        "{} archived sessions are available. Select one to have it {action_noun}.",
        listings.len()
    )];
    let selected = listings
        .first()
        .map(|listing| InlineListSelection::Session(listing.identifier()));
    renderer.show_list_modal(
        title,
        lines,
        items,
        selected,
        Some(InlineListSearchConfig {
            placeholder: Some(SESSIONS_SEARCH_PLACEHOLDER.to_string()),
            ..Default::default()
        }),
    );
    Ok(true)
}

pub(crate) fn show_fork_mode_palette(renderer: &mut AnsiRenderer, session_id: &str) -> Result<bool> {
    let items = vec![
        ui_list::choice(
            "Copy full history",
            Some("Start the fork with the full archived transcript.".to_string()),
            Some(InlineListSelection::SessionForkMode {
                session_id: session_id.to_string(),
                summarize: false,
            }),
        )
        .with_search_value("copy full history fork transcript".to_string()),
        ui_list::choice(
            "Start summarized fork",
            Some("Compact the source session into summary plus retained user prompts.".to_string()),
            Some(InlineListSelection::SessionForkMode {
                session_id: session_id.to_string(),
                summarize: true,
            }),
        )
        .with_search_value("summary summarized compact fork handoff".to_string()),
    ];

    let lines = vec![format!("This fork starts from session {session_id}.")];

    renderer.show_list_modal(
        SESSION_FORK_MODE_PALETTE_TITLE,
        lines,
        items,
        Some(InlineListSelection::SessionForkMode {
            session_id: session_id.to_string(),
            summarize: false,
        }),
        None,
    );

    Ok(true)
}

/// Load the configuration files again and put them into effect in the session.
pub(crate) async fn refresh_runtime_config(s: &mut Session<'_>) -> Result<()> {
    ConfigManager::invalidate_workspace_cache(&s.config.workspace);
    let mut loaded = ConfigManager::load_from_workspace(&s.config.workspace)?.config().clone();
    crate::agent::agents::apply_live_reload_overrides(Some(&mut loaded), s.config);
    if s.vt_cfg
        .as_ref()
        .is_none_or(|old| old.custom_providers != loaded.custom_providers)
    {
        vtcode_core::llm::factory::register_custom_providers(&loaded.custom_providers);
    }
    let cfg = &*s.vt_cfg.insert(loaded);
    s.config.reasoning_effort = cfg.agent.reasoning_effort;
    s.config.theme.clone_from(&cfg.agent.theme);
    apply_ui_config(&mut s.renderer, &s.handle, cfg, &s.session_bootstrap);

    let label = crate::agent::runloop::unified::session_setup::resolve_provider_label(s.config, Some(cfg));
    let provider_label = if label.is_empty() {
        s.provider_client.name().to_string()
    } else {
        label
    };
    let header_context = build_inline_header_context(
        s.config,
        Some(cfg),
        &s.session_bootstrap,
        provider_label,
        s.config.model.clone(),
        s.provider_client.effective_context_size(&s.config.model),
        s.config.reasoning_effort.as_str().to_string(),
    )
    .await;
    if let Ok(header_context) = header_context {
        s.handle.set_header_context(header_context);
    }
    Ok(())
}

/// Put the display settings into effect.
pub(crate) fn apply_ui_config(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    cfg: &VTCodeConfig,
    session_bootstrap: &SessionBootstrap,
) {
    renderer.set_show_diagnostics_in_transcript(cfg.ui.show_diagnostics_in_transcript);
    renderer.set_show_message_timestamps(cfg.ui.show_message_timestamps);
    renderer.set_tool_display_mode(cfg.ui.tool_display_mode);
    renderer.set_communication_style(cfg.ui.communication_style);
    vtcode_ui::tui::panic_hook::set_show_diagnostics(cfg.ui.show_diagnostics_in_transcript);

    theme::set_color_accessibility_config(theme::ColorAccessibilityConfig {
        minimum_contrast: cfg.ui.effective_minimum_contrast(),
        bold_is_bright: cfg.ui.bold_is_bright,
        safe_colors_only: cfg.ui.safe_colors_only,
    });
    set_diff_palette(cfg.ui.diff_palette);
    set_code_theme_selection(CodeThemeSelection::from_config(&cfg.syntax_highlighting));
    let selected = match cfg.agent.theme.trim() {
        "" => theme::DEFAULT_THEME_ID,
        selected => selected,
    };
    if let Err(error) = theme::set_active_theme(selected) {
        tracing::warn!(theme = selected, %error, "Failed to activate configured theme; falling back to default");
        let _ = theme::set_active_theme(theme::DEFAULT_THEME_ID);
    }
    handle.set_theme(inline_theme_from_core_styles(&theme::active_styles()));
    handle.set_appearance(to_tui_appearance(cfg));
    handle.program_status(vtcode_commons::program_status::ProgramStatusUpdate::Configure {
        enabled: cfg.ui.program_status.enabled,
    });
    handle.program_resume(vtcode_commons::program_resume::ProgramResumeUpdate::Configure {
        enabled: cfg.ui.program_resume.enabled,
    });
    handle.set_fullscreen_interaction(to_tui_fullscreen(cfg));
    handle.set_key_bindings(session_bootstrap.effective_key_bindings(cfg));
    apply_prompt_style(handle);
    handle.force_redraw();
}

/// Report what a settings change did, and put a saved one into effect. Returns
/// the new status line of the palette.
pub(crate) async fn apply_settings_change(
    s: &mut Session<'_>,
    outcome: Result<SettingsApplyOutcome>,
) -> Result<Option<InlineStatus>> {
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(err) => {
            let message = format!("Could not apply settings change; keeping the last valid configuration: {err:#}");
            s.renderer.line(MessageStyle::Error, &message)?;
            return Ok(Some(InlineStatus::error(message)));
        }
    };
    let mut status = None;
    if let Some(message) = outcome.message {
        s.renderer.line(MessageStyle::Info, &format!("Settings: {message}"))?;
        let default_tone = if outcome.saved {
            InlineTone::Success
        } else {
            InlineTone::Accent
        };
        status = Some(InlineStatus::new(outcome.tone.unwrap_or(default_tone), message));
    }
    if outcome.saved
        && let Err(err) = refresh_runtime_config(s).await
    {
        let message = format!("Settings saved, but the running session kept its last valid runtime config: {err:#}");
        s.renderer.line(MessageStyle::Warning, &message)?;
        status = Some(InlineStatus::warning(message));
    }
    Ok(status)
}

/// Show a palette again that another dialog covered. Returns it if it is open.
pub(crate) fn reopen_palette(
    s: &mut Session<'_>,
    palette: Option<Box<ActivePalette>>,
) -> Result<Option<ActivePalette>> {
    let Some(mut palette) = palette else {
        return Ok(None);
    };
    let shown = match &mut *palette {
        ActivePalette::Theme { .. } => show_theme_palette(&mut s.renderer)?,
        ActivePalette::CodeTheme { original } => return Ok(Some(code_theme::open(&mut s.renderer, *original))),
        ActivePalette::Sessions { mode, listings, .. } => show_sessions_palette(&mut s.renderer, *mode, listings)?,
        ActivePalette::ForkMode { session_id, .. } => show_fork_mode_palette(&mut s.renderer, session_id)?,
        ActivePalette::Settings { state, esc_armed } => {
            *esc_armed = false;
            match &state.pending_secret {
                Some(pending) => {
                    s.handle.show_transient(TransientRequest::Wizard(pending.wizard()));
                    true
                }
                None => show_settings_palette(&mut s.renderer, state, None)?,
            }
        }
        ActivePalette::Mode | ActivePalette::UrlGuard { .. } => false,
    };
    Ok(shown.then_some(*palette))
}

/// Act on the picked row. Returns the palette that is open afterwards.
pub(crate) async fn handle_palette_selection(
    s: &mut Session<'_>,
    palette: ActivePalette,
    selection: InlineListSelection,
) -> Result<Option<ActivePalette>> {
    match palette {
        ActivePalette::Theme { original_theme_id, original_diff_palette } => match selection {
            InlineListSelection::Theme(theme_id) => {
                match apply_theme_colors(&s.handle, &theme_id, original_diff_palette) {
                    Ok(()) => {
                        let label = theme::active_theme_label();
                        s.renderer.line(MessageStyle::Info, &format!("Theme switched to {label}"))?;
                        sync_runtime_theme_selection(s.config, s.vt_cfg.as_mut(), &theme_id);
                        persist_theme_preference(&mut s.renderer, &s.config.workspace, &theme_id).await?;
                    }
                    Err(err) => {
                        s.renderer
                            .line(MessageStyle::Error, &format!("Theme '{theme_id}' not available: {err}"))?;
                    }
                }
                Ok(None)
            }
            selection if selection == diff_palette_selection() => {
                let palette = toggled_diff_palette(original_diff_palette);
                apply_theme_colors(&s.handle, &original_theme_id, palette)?;
                let state = match palette {
                    DiffPalette::ColorblindDark => "on",
                    DiffPalette::Default => "off",
                };
                s.renderer
                    .line(MessageStyle::Info, &format!("Colorblind-friendly diffs turned {state}"))?;
                if DiffPalette::env_override().is_some() {
                    s.renderer
                        .line(MessageStyle::Warning, &format!("{DIFF_PALETTE_ENV} is set and overrides it"))?;
                }
                persist_diff_palette(&mut s.renderer, &s.config.workspace, s.vt_cfg.as_mut(), palette)?;
                Ok(None)
            }
            selection if selection == code_theme::open_selection() => {
                apply_theme_colors(&s.handle, &original_theme_id, original_diff_palette)?;
                Ok(Some(code_theme::open(&mut s.renderer, code_theme_selection())))
            }
            _ => Ok(Some(ActivePalette::Theme { original_theme_id, original_diff_palette })),
        },
        ActivePalette::CodeTheme { original } => {
            let done =
                code_theme::select(&selection, &mut s.renderer, &s.handle, &s.config.workspace, s.vt_cfg.as_mut())?;
            Ok((!done).then_some(ActivePalette::CodeTheme { original }))
        }
        ActivePalette::Settings { mut state, esc_armed: _ } => {
            let normalized_selection = normalize_config_selection(&selection);
            let current_view = state.view_path.clone();
            if should_remember_settings_selection(&normalized_selection) {
                state.remember_selection(current_view.as_deref(), normalized_selection.clone());
            }

            if let InlineListSelection::ConfigAction(action) = &selection {
                let outcome = apply_settings_action(&mut state, action);
                if let Some(status) = apply_settings_change(s, outcome).await? {
                    state.status = Some(status);
                }
            }

            state.secret_config = s.vt_cfg.as_ref().map(SecretPaletteConfig::from);
            let shown = show_settings_palette(&mut s.renderer, &state, Some(normalized_selection))?;
            Ok(shown.then_some(ActivePalette::Settings { state, esc_armed: false }))
        }
        palette @ (ActivePalette::Sessions { .. } | ActivePalette::ForkMode { .. }) => {
            reopen_palette(s, Some(Box::new(palette)))
        }
        ActivePalette::UrlGuard { prompt, previous } => Ok(Some(ActivePalette::UrlGuard { prompt, previous })),
        ActivePalette::Mode => Ok(None),
    }
}

pub(crate) fn handle_palette_preview(
    palette: ActivePalette,
    selection: InlineListSelection,
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
) -> Result<Option<ActivePalette>> {
    match palette {
        ActivePalette::Theme { original_theme_id, original_diff_palette } => {
            let preview = match selection {
                InlineListSelection::Theme(theme_id) => Some((theme_id, original_diff_palette)),
                selection if selection == diff_palette_selection() => {
                    Some((original_theme_id.clone(), toggled_diff_palette(original_diff_palette)))
                }
                selection if selection == code_theme::open_selection() => {
                    Some((original_theme_id.clone(), original_diff_palette))
                }
                _ => None,
            };
            if let Some((theme_id, diff_palette)) = preview
                && let Err(err) = apply_theme_colors(handle, &theme_id, diff_palette)
            {
                renderer.line(MessageStyle::Error, &format!("Theme '{theme_id}' not available: {err}"))?;
            }
            Ok(Some(ActivePalette::Theme { original_theme_id, original_diff_palette }))
        }
        ActivePalette::CodeTheme { original } => {
            code_theme::preview(original, &selection, handle);
            Ok(Some(ActivePalette::CodeTheme { original }))
        }
        ActivePalette::UrlGuard { prompt, previous } => Ok(Some(ActivePalette::UrlGuard { prompt, previous })),
        ActivePalette::Settings { state, .. } => Ok(Some(ActivePalette::Settings { state, esc_armed: false })),
        other => Ok(Some(other)),
    }
}

fn normalize_config_selection(selection: &InlineListSelection) -> InlineListSelection {
    match selection {
        InlineListSelection::ConfigAction(action) if action.ends_with(":cycle_prev") => {
            let normalized = action.trim_end_matches(":cycle_prev");
            InlineListSelection::ConfigAction(format!("{normalized}:cycle"))
        }
        InlineListSelection::ConfigAction(action) if action.ends_with(":dec") => {
            let normalized = action.trim_end_matches(":dec");
            InlineListSelection::ConfigAction(format!("{normalized}:inc"))
        }
        value => value.clone(),
    }
}

fn should_remember_settings_selection(selection: &InlineListSelection) -> bool {
    match selection {
        InlineListSelection::ConfigAction(action) => !matches!(
            action.as_str(),
            ACTION_OPEN_ROOT | ACTION_RELOAD | ACTION_RESET | ACTION_RESET_CANCEL | ACTION_RESET_CONFIRM | ACTION_BACK
        ),
        _ => true,
    }
}

pub(crate) fn handle_palette_cancel(
    palette: ActivePalette,
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
) -> Result<Option<ActivePalette>> {
    match palette {
        ActivePalette::Theme { original_theme_id, original_diff_palette } => {
            if (theme::active_theme_id() != original_theme_id || configured_diff_palette() != original_diff_palette)
                && let Err(err) = apply_theme_colors(handle, &original_theme_id, original_diff_palette)
            {
                tracing::warn!(theme = %original_theme_id, error = %err, "Failed to restore the previewed theme");
            }
            if !renderer.supports_inline_ui() {
                renderer.line(MessageStyle::Info, "Theme selection cancelled.")?;
            }
            Ok(None)
        }
        ActivePalette::CodeTheme { original } => {
            code_theme::restore(original, handle);
            Ok(None)
        }
        ActivePalette::Sessions { .. } => {
            if !renderer.supports_inline_ui() {
                renderer.line(MessageStyle::Info, "Closed session browser.")?;
            }
            Ok(None)
        }
        ActivePalette::ForkMode { listings, limit, show_all, .. } => {
            if show_sessions_palette(renderer, SessionPaletteMode::Fork, &listings)? {
                Ok(Some(ActivePalette::Sessions {
                    mode: SessionPaletteMode::Fork,
                    listings,
                    limit,
                    show_all,
                }))
            } else {
                Ok(None)
            }
        }
        ActivePalette::Settings { mut state, esc_armed } => {
            if esc_armed {
                return Ok(None);
            }

            let Some(current_path) = state.view_path.clone() else {
                if !renderer.supports_inline_ui() {
                    renderer.line(MessageStyle::Info, "Closed interactive settings.")?;
                }
                return Ok(None);
            };

            let parent_path = if current_path == "__settings_reset_confirmation" {
                None
            } else {
                parent_view_path(&current_path)
            };
            let selected = state.selection_for_view(parent_path.as_deref());
            state.view_path = parent_path;
            if show_settings_palette(renderer, state.as_ref(), selected)? {
                Ok(Some(ActivePalette::Settings {
                    state,
                    esc_armed: secrets::view_title(&current_path).is_none(),
                }))
            } else {
                Ok(None)
            }
        }
        ActivePalette::Mode => Ok(None),
        ActivePalette::UrlGuard { previous, .. } => Ok(previous.map(|palette| *palette)),
    }
}

pub(crate) fn apply_prompt_style(handle: &InlineHandle) {
    let styles = theme::active_styles();
    let style = convert_style(styles.primary);
    handle.set_prompt("".to_string(), style);
}

#[cfg(test)]
mod tests;
