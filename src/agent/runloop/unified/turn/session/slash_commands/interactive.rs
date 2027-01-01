use anyhow::Result;
use vtcode_core::subagents::{BackgroundSubprocessStatus, SubagentStatus};
use vtcode_core::tools::types::{VTCodeExecSession, VTCodeSessionLifecycleState};
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use super::ui::ensure_selection_ui_available;
use super::{Session, SlashCommandControl};

pub(crate) async fn handle_toggle_tasks_panel(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    let visible = !s.session_stats.task_panel_visible;
    s.session_stats.task_panel_visible = visible;
    if visible {
        s.handle.show_task_panel();
    } else {
        s.handle.hide_task_panel();
    }
    let message = if visible {
        "TODO panel enabled."
    } else {
        "TODO panel hidden."
    };
    s.renderer.line(MessageStyle::Info, message)?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_show_jobs_panel(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    if !ensure_selection_ui_available(s, "opening jobs")? {
        return Ok(SlashCommandControl::Continue);
    }

    if !s.renderer.supports_inline_ui() {
        return render_jobs_text(s).await;
    }

    super::agents::show_agents_drawer(&s.handle, &s.tool_registry).await;
    Ok(SlashCommandControl::Continue)
}

async fn render_jobs_text(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    let mut rendered = false;

    if let Some(controller) = s.tool_registry.subagent_controller() {
        for entry in controller.status_entries().await {
            if matches!(entry.status, SubagentStatus::Completed | SubagentStatus::Closed) {
                continue;
            }
            rendered = true;
            s.renderer
                .line(MessageStyle::Info, &format!("{} {} (delegated)", entry.display_label, entry.status.as_str()))?;
            if let Some(summary) = entry.summary.as_deref().or(entry.error.as_deref()) {
                s.renderer.line(MessageStyle::Output, &format!("Summary: {summary}"))?;
            }
        }

        let entries = match controller.refresh_background_processes().await {
            Ok(entries) => entries,
            Err(error) => {
                tracing::warn!(%error, "Failed to refresh managed background jobs for text output");
                controller.background_status_entries().await
            }
        };
        for entry in entries {
            if !(matches!(entry.status, BackgroundSubprocessStatus::Starting | BackgroundSubprocessStatus::Running)
                || entry.desired_enabled && matches!(entry.status, BackgroundSubprocessStatus::Error))
            {
                continue;
            }
            rendered = true;
            s.renderer.line(
                MessageStyle::Info,
                &format!(
                    "{} {} pid {} (managed)",
                    entry.display_label,
                    entry.status.as_str(),
                    entry.pid.map_or_else(|| "-".to_string(), |pid| pid.to_string())
                ),
            )?;
            if let Some(summary) = entry.summary.as_deref().or(entry.error.as_deref()) {
                s.renderer.line(MessageStyle::Output, &format!("Summary: {summary}"))?;
            }
        }
    }

    for snapshot in s.tool_registry.exec_session_manager().background_session_snapshots().await {
        rendered = true;
        let metadata = &snapshot.metadata;
        s.renderer.line(
            MessageStyle::Info,
            &format!("{} {} (exec-session)", exec_session_label(metadata), exec_session_status(metadata)),
        )?;
        s.renderer.line(
            MessageStyle::Output,
            &format!(
                "Summary: cwd {} · pid {}",
                metadata.working_dir.as_deref().unwrap_or("unknown"),
                metadata.child_pid.map_or_else(|| "-".to_string(), |pid| pid.to_string())
            ),
        )?;
    }

    if !rendered {
        s.renderer.line(MessageStyle::Info, "No active background jobs.")?;
    }
    Ok(SlashCommandControl::Continue)
}

fn exec_session_label(metadata: &VTCodeExecSession) -> String {
    std::iter::once(metadata.command.as_str())
        .chain(metadata.args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

fn exec_session_status(metadata: &VTCodeExecSession) -> String {
    match metadata.lifecycle_state {
        Some(VTCodeSessionLifecycleState::Running) => "running".to_string(),
        Some(VTCodeSessionLifecycleState::Exited) => metadata
            .exit_code
            .map_or_else(|| "exited".to_string(), |code| format!("exited ({code})")),
        None => "unknown".to_string(),
    }
}
