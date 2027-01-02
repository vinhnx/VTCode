use anyhow::Result;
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

    super::agents::show_agents_drawer(&s.handle, &s.tool_registry).await;
    Ok(SlashCommandControl::Continue)
}
