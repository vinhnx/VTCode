//! Agent and subprocess actions that need no interaction-loop state. Slash
//! commands and clicks made while a turn runs share them.

use anyhow::{Context, Result};
use vtcode_core::subagents::{BackgroundSubprocessEntry, SubagentStatusEntry};
use vtcode_core::tools::registry::ToolRegistry;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineHandle;

use crate::agent::runloop::slash_commands::SubprocessManagerAction;
use crate::agent::runloop::unified::session_setup::refresh_local_agents;

use super::SUBAGENT_CONTROLLER_INACTIVE_MESSAGE;
use super::runtime::{render_background_subprocess_status_text, render_subprocess_status};

/// Identity of the completion that stopping `entry` produces.
pub(super) fn subprocess_completion_identity(entry: &BackgroundSubprocessEntry) -> String {
    format!("{}:{}", entry.id, entry.exec_session_id)
}

/// Open the agents drawer with current rows.
pub(crate) async fn show_agents_drawer(handle: &InlineHandle, registry: &ToolRegistry) {
    let controller = registry.subagent_controller();
    if let Err(error) = refresh_local_agents(handle, controller.as_ref(), registry.exec_session_manager()).await {
        tracing::warn!(%error, "Failed to refresh local agents before opening the drawer");
    }
    handle.show_local_agents();
}

/// Run a subprocess action without a modal. Returns the identity of a stopped
/// process, so that its completion does not start a turn on its own.
pub(crate) async fn run_subprocess_action(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    registry: &ToolRegistry,
    action: SubprocessManagerAction,
) -> Result<Option<String>> {
    if matches!(action, SubprocessManagerAction::List) {
        show_agents_drawer(handle, registry).await;
        return Ok(None);
    }
    let Some(controller) = registry.subagent_controller() else {
        renderer.line(MessageStyle::Info, SUBAGENT_CONTROLLER_INACTIVE_MESSAGE)?;
        return Ok(None);
    };
    let stopped = match action {
        SubprocessManagerAction::List => return Ok(None),
        SubprocessManagerAction::ToggleDefault => {
            if controller.background_subagents_enabled() && controller.configured_default_background_agent().is_some() {
                let entry = controller.toggle_default_background_subagent().await?;
                render_subprocess_status(renderer, &entry)?;
            } else {
                // The drawer's empty state carries the opt-in line, so the
                // transcript does not repeat it on every Ctrl+B.
                show_agents_drawer(handle, registry).await;
            }
            return Ok(None);
        }
        SubprocessManagerAction::Refresh => {
            let entries = controller.refresh_background_processes().await?;
            let message = if entries.is_empty() {
                "No managed background subprocesses.".to_string()
            } else {
                format!("Refreshed {} background subprocesses.", entries.len())
            };
            renderer.line(MessageStyle::Info, &message)?;
            return Ok(None);
        }
        SubprocessManagerAction::Inspect { id } => {
            let snapshot = controller.background_snapshot(&id).await?;
            render_background_subprocess_status_text(renderer, &snapshot)?;
            return Ok(None);
        }
        SubprocessManagerAction::Stop { id } => controller.graceful_stop_background(&id).await?,
        SubprocessManagerAction::Cancel { id } => controller.force_cancel_background(&id).await?,
    };
    refresh_local_agents(handle, Some(&controller), registry.exec_session_manager()).await?;
    render_subprocess_status(renderer, &stopped)?;
    Ok(Some(subprocess_completion_identity(&stopped)))
}

/// Close a delegated agent.
pub(crate) async fn close_agent(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    registry: &ToolRegistry,
    id: &str,
) -> Result<()> {
    let Some(controller) = registry.subagent_controller() else {
        return renderer.line(MessageStyle::Info, SUBAGENT_CONTROLLER_INACTIVE_MESSAGE);
    };
    let entry = controller.status_for(id).await?;
    controller
        .stop_by_user(&entry.id)
        .await
        .with_context(|| format!("stop subagent {}", entry.display_label))?;
    refresh_local_agents(handle, Some(&controller), registry.exec_session_manager()).await?;
    renderer.line(MessageStyle::Info, &agent_closed_message(&entry))
}

/// What closing did to the agent: a live one stopped, a finished one left the
/// panel. `entry` is its state before the close.
pub(super) fn agent_closed_message(entry: &SubagentStatusEntry) -> String {
    let verb = if entry.status.is_terminal() {
        "Removed"
    } else {
        "Stopped"
    };
    format!("{verb} subagent {}.", entry.display_label)
}
