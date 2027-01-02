use anyhow::Result;
use tokio::task;
use vtcode_core::core::threads::{SessionQueryScope, list_recent_sessions_in_scope};
use vtcode_tui_runtime::ui::inline_theme_from_core_styles;
use vtcode_tui_runtime::ui::theme;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{InlineListItem, InlineListSelection, TransientSubmission};
use vtcode_ui::tui::ui::code_theme::code_theme_selection;

use super::{Session, SlashCommandControl};
use crate::agent::runloop::slash_commands::SessionPaletteMode;
use crate::agent::runloop::unified::display::{persist_theme_preference, sync_runtime_theme_selection};
use crate::agent::runloop::unified::model_selection::open_model_picker;
use crate::agent::runloop::unified::overlay_prompt::{OverlayWaitOutcome, wait_for_overlay_submission};
use crate::agent::runloop::unified::palettes::code_theme::{self, CodeThemeChoice};
use crate::agent::runloop::unified::palettes::{
    ActivePalette, apply_prompt_style, show_mode_palette, show_sessions_palette, show_theme_palette,
};

#[path = "ui/statusline.rs"]
mod statusline;
#[path = "ui/terminal_title.rs"]
mod terminal_title;

pub(crate) use statusline::handle_start_statusline_setup;
pub(crate) use terminal_title::handle_start_terminal_title_setup;

pub(super) fn ensure_selection_ui_available(s: &mut Session<'_>, activity: &str) -> Result<bool> {
    if s.model_picker_state.is_some() {
        s.renderer
            .line(MessageStyle::Error, &format!("Close the active model picker before {activity}."))?;
        return Ok(false);
    }
    if s.palette_state.is_some() {
        s.renderer.line(
            MessageStyle::Error,
            "Another selection modal is already open. Press Esc to dismiss it before starting a new one.",
        )?;
        return Ok(false);
    }
    Ok(true)
}

pub(crate) async fn wait_for_list_modal_selection(s: &mut Session<'_>) -> Option<InlineListSelection> {
    let outcome: OverlayWaitOutcome<InlineListSelection> =
        wait_for_overlay_submission(&s.handle, &mut s.session, &s.ctrl_c_state, &s.ctrl_c_notify, |submission| {
            match submission {
                TransientSubmission::Selection(selection) => Some(selection),
                _ => None,
            }
        })
        .await
        .ok()?;

    close_list_modal(s).await;

    match outcome {
        OverlayWaitOutcome::Submitted(selection) => Some(selection),
        OverlayWaitOutcome::Cancelled
        | OverlayWaitOutcome::Interrupted
        | OverlayWaitOutcome::Deferred
        | OverlayWaitOutcome::Exit => None,
    }
}

pub(crate) async fn close_list_modal(s: &mut Session<'_>) {
    s.handle.close_modal();
    s.handle.force_redraw();
    task::yield_now().await;
}

pub(crate) async fn handle_select_theme(s: &mut Session<'_>, name: &str) -> Result<SlashCommandControl> {
    if let Err(error) = theme::set_active_theme(name) {
        s.renderer
            .line(MessageStyle::Error, &format!("Theme '{name}' not available: {error}"))?;
        return Ok(SlashCommandControl::Continue);
    }
    let theme_id = theme::active_theme_id();
    let label = theme::active_theme_label();
    s.renderer.line(MessageStyle::Info, &format!("Theme switched to {label}"))?;
    sync_runtime_theme_selection(s.config, s.vt_cfg.as_mut(), &theme_id);
    persist_theme_preference(&mut s.renderer, &s.config.workspace, &theme_id).await?;
    let styles = theme::active_styles();
    s.handle.set_theme(inline_theme_from_core_styles(&styles));
    apply_prompt_style(&s.handle);
    s.handle.force_redraw();
    Ok(SlashCommandControl::Continue)
}

pub(crate) fn handle_code_theme_changed(s: &mut Session<'_>, choice: CodeThemeChoice) -> Result<SlashCommandControl> {
    code_theme::choose(choice, &mut s.renderer, &s.handle, &s.config.workspace, s.vt_cfg.as_mut())?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) fn handle_start_code_theme_palette(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    if ensure_selection_ui_available(s, "selecting a code theme")? {
        s.palette_state = Some(code_theme::open(&mut s.renderer, code_theme_selection()));
    }
    Ok(SlashCommandControl::Continue)
}

pub(crate) fn handle_start_theme_palette(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    if !ensure_selection_ui_available(s, "selecting a theme")? {
        return Ok(SlashCommandControl::Continue);
    }
    // The palette parks modal state that nothing can dismiss without inline
    // UI; list the ids as text instead so the choice stays expressible.

    if show_theme_palette(&mut s.renderer)? {
        s.palette_state = Some(ActivePalette::Theme {
            original_theme_id: theme::active_theme_id(),
            original_diff_palette: vtcode_commons::diff_theme::configured_diff_palette(),
        });
    }
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_start_session_palette(
    s: &mut Session<'_>,
    mode: SessionPaletteMode,
    limit: usize,
    show_all: bool,
) -> Result<SlashCommandControl> {
    let activity = match mode {
        SessionPaletteMode::Resume => "browsing sessions",
        SessionPaletteMode::Fork => "selecting a session to fork",
    };
    if !ensure_selection_ui_available(s, activity)? {
        return Ok(SlashCommandControl::Continue);
    }
    let scope = if show_all {
        SessionQueryScope::All
    } else {
        SessionQueryScope::CurrentWorkspace(s.config.workspace.clone())
    };

    match list_recent_sessions_in_scope(limit, &scope).await {
        Ok(listings) => {
            if show_sessions_palette(&mut s.renderer, mode, &listings)? {
                s.palette_state = Some(ActivePalette::Sessions { mode, listings, limit, show_all });
            }
        }
        Err(err) => {
            s.renderer
                .line(MessageStyle::Error, &format!("Failed to load session archives: {err}"))?;
        }
    }
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_start_history_picker(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    if !ensure_selection_ui_available(s, "opening command history")? {
        return Ok(SlashCommandControl::Continue);
    }

    s.handle.show_history_picker();
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_start_file_browser(
    s: &mut Session<'_>,
    initial_filter: Option<String>,
) -> Result<SlashCommandControl> {
    if !ensure_selection_ui_available(s, "opening file browser")? {
        return Ok(SlashCommandControl::Continue);
    }
    // Ensure stale inline modal state cannot overlap with the file palette overlay.
    s.handle.close_modal();
    s.handle.force_redraw();
    if let Some(filter) = initial_filter {
        s.handle.set_input(format!("@{filter}"));
    } else {
        s.handle.set_input("@".to_string());
    }
    Ok(SlashCommandControl::Continue)
}

fn config_action_item(
    title: &str,
    subtitle: &str,
    badge: &str,
    indent: u8,
    action: impl Into<String>,
    search_value: impl Into<String>,
) -> InlineListItem {
    InlineListItem {
        title: title.to_string(),
        subtitle: Some(subtitle.to_string()),
        badge: Some(badge.to_string()),
        indent,
        selection: Some(InlineListSelection::ConfigAction(action.into())),
        search_value: Some(search_value.into()),
        ..Default::default()
    }
}

pub(crate) async fn handle_start_model_selection(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    if !ensure_selection_ui_available(s, "selecting a model")? {
        return Ok(SlashCommandControl::Continue);
    }

    open_model_picker(s).await?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_start_mode_palette(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    if !ensure_selection_ui_available(s, "selecting an agent mode")? {
        return Ok(SlashCommandControl::Continue);
    }

    let specs = if let Some(controller) = s.tool_registry.subagent_controller() {
        controller.effective_specs().await
    } else {
        match vtcode_config::discover_subagents(&vtcode_config::SubagentDiscoveryInput::new(s.config.workspace.clone()))
        {
            Ok(discovered) => discovered.effective,
            Err(err) => {
                s.renderer
                    .line(MessageStyle::Error, &format!("Failed to discover agents: {err}"))?;
                return Ok(SlashCommandControl::Continue);
            }
        }
    };

    let current_name = s.active_primary_agent.active().identity.name.clone();

    if show_mode_palette(&mut s.renderer, &specs, &current_name)? {
        s.palette_state = Some(ActivePalette::Mode);
    }
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_select_primary_agent_from_slash(name: &str) -> Result<SlashCommandControl> {
    Ok(SlashCommandControl::SelectAgent(name.to_string()))
}

#[cfg(test)]
mod tests {}
