use crate::agent::runloop::ui_list;
use crate::agent::runloop::ui_list::Tone;
use anyhow::{Result, anyhow};
use std::time::Duration;
use vtcode_commons::modal_hints::truncate_modal_text;
use vtcode_core::subagents::{BackgroundSubprocessEntry, SubagentStatusEntry};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{
    InlineListItem, InlineListSearchConfig, InlineListSelection, ListOverlayRequest, TransientEvent, TransientHotkey,
    TransientHotkeyAction, TransientHotkeyKey, TransientRequest, TransientSelectionChange, TransientSubmission,
};

use crate::agent::runloop::unified::quit_guard::redeliver_quit;
use crate::agent::runloop::unified::session_setup::refresh_local_agents;

use super::actions::{agent_closed_message, subprocess_completion_identity};
use super::{
    ACTIVE_AGENT_INSPECTOR_REFRESH_MS, SUBAGENT_CONTROLLER_INACTIVE_MESSAGE, SUBPROCESS_ARCHIVE_PREFIX,
    SUBPROCESS_CANCEL_PREFIX, SUBPROCESS_STOP_PREFIX, SUBPROCESS_TRANSCRIPT_PREFIX, Session, SlashCommandControl,
    THREAD_CANCEL_PREFIX, THREAD_INSPECT_PREFIX, THREAD_TRANSCRIPT_PREFIX, render_missing_subagent_controller,
    selection_config_action, selection_path, status_label, wait_for_list_modal_selection,
};

fn background_completion_control(entry: &BackgroundSubprocessEntry) -> SlashCommandControl {
    SlashCommandControl::BackgroundCompletionHandled {
        completion_identity: subprocess_completion_identity(entry),
    }
}

pub(super) async fn show_threads_modal(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    let Some(controller) = s.tool_registry.subagent_controller() else {
        return render_missing_subagent_controller(s);
    };

    loop {
        let threads = visible_subagent_entries(controller.status_entries().await);
        let active_count = threads.iter().filter(|entry| !entry.status.is_terminal()).count();
        if threads.is_empty() {
            s.renderer
                .line(MessageStyle::Info, "No delegated agents are available in this session.")?;
            return Ok(SlashCommandControl::Continue);
        }

        let items = threads
            .iter()
            .map(|entry| InlineListItem {
                title: format!("{} {}", entry.display_label, status_label(entry.status)),
                subtitle: Some(format!(
                    "{} | {} | {}",
                    entry.agent_name,
                    entry.source,
                    entry.summary.as_deref().unwrap_or("No summary yet")
                )),
                badge: Some(if entry.background {
                    "Background".to_string()
                } else {
                    "Foreground".to_string()
                }),
                selection: Some(InlineListSelection::ConfigAction(format!("{THREAD_INSPECT_PREFIX}{}", entry.id))),
                search_value: Some(format!(
                    "{} {} {} {}",
                    entry.id, entry.display_label, entry.agent_name, entry.description
                )),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let selected = items.first().and_then(|item| item.selection.clone());
        s.handle.show_transient(TransientRequest::List(ListOverlayRequest {
            title: "Delegated agents".to_string(),
            lines: vec![if active_count > 0 {
                format!("{active_count} active • main stays on {}.", s.active_thread_label)
            } else {
                format!("No active agents • main stays on {}.", s.active_thread_label)
            }],
            footer_hint: Some("enter inspect · ctrl-r reload · ctrl-k close selected agent · esc close".to_string()),
            items,
            selected: selected.clone(),
            search: Some(InlineListSearchConfig {
                placeholder: Some("id, agent, source, status".to_string()),
                ..Default::default()
            }),
            hotkeys: vec![
                TransientHotkey {
                    key: TransientHotkeyKey::CtrlChar('r'),
                    action: TransientHotkeyAction::ReloadSubagentInspector,
                },
                TransientHotkey {
                    key: TransientHotkeyKey::CtrlChar('k'),
                    action: TransientHotkeyAction::GracefulStopSubagent,
                },
            ],
            ..Default::default()
        }));

        let Some(action) =
            wait_for_inspector_action(&s.handle, &mut s.session, &s.ctrl_c_state, &s.ctrl_c_notify, selected, None)
                .await
        else {
            return Ok(SlashCommandControl::Continue);
        };

        match action.kind {
            InspectorActionKind::Reload => continue,
            InspectorActionKind::Inspect | InspectorActionKind::GracefulStop | InspectorActionKind::ForceCancel => {
                let Some(id) = selection_config_action(action.selection.as_ref(), THREAD_INSPECT_PREFIX) else {
                    return Ok(SlashCommandControl::Continue);
                };
                let entry = threads
                    .iter()
                    .find(|entry| entry.id == id)
                    .cloned()
                    .ok_or_else(|| anyhow!("Unknown delegated thread {id}"))?;
                if matches!(action.kind, InspectorActionKind::Inspect) {
                    return show_active_agent_inspector(s, entry).await;
                }
                if confirm_subagent_cancellation(s, entry.display_label.as_str()).await? {
                    controller.stop_by_user(&entry.id).await?;
                    refresh_local_agents(&s.handle, Some(&controller), s.tool_registry.exec_session_manager()).await?;
                    s.renderer.line(MessageStyle::Info, &agent_closed_message(&entry))?;
                }
                return Ok(SlashCommandControl::Continue);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InspectorAction {
    kind: InspectorActionKind,
    selection: Option<InlineListSelection>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InspectorActionKind {
    Inspect,
    Reload,
    GracefulStop,
    ForceCancel,
}

pub(super) async fn wait_for_inspector_action(
    handle: &vtcode_ui::tui::app::InlineHandle,
    session: &mut vtcode_ui::tui::app::InlineSession,
    ctrl_c_state: &std::sync::Arc<crate::agent::runloop::unified::state::CtrlCState>,
    ctrl_c_notify: &std::sync::Arc<tokio::sync::Notify>,
    initial_selection: Option<InlineListSelection>,
    auto_reload_after: Option<Duration>,
) -> Option<InspectorAction> {
    let mut current_selection = initial_selection;
    loop {
        if ctrl_c_state.is_cancel_requested() {
            handle.close_transient();
            handle.force_redraw();
            return None;
        }

        let notify = ctrl_c_notify.clone();
        let maybe_event = tokio::select! {
            _ = notify.notified() => None,
            _ = async {
                if let Some(delay) = auto_reload_after {
                    tokio::time::sleep(delay).await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                return Some(InspectorAction {
                    kind: InspectorActionKind::Reload,
                    selection: current_selection.clone(),
                });
            }
            event = session.next_live_event() => event,
        };

        let Some(event) = maybe_event else {
            handle.close_transient();
            handle.force_redraw();
            return None;
        };

        match event {
            vtcode_ui::tui::app::InlineEvent::Transient(TransientEvent::SelectionChanged(
                TransientSelectionChange::List(selection),
            )) => {
                current_selection = Some(selection);
            }
            vtcode_ui::tui::app::InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
                selection,
            ))) => {
                ctrl_c_state.reset();
                return Some(InspectorAction {
                    kind: InspectorActionKind::Inspect,
                    selection: Some(selection),
                });
            }
            vtcode_ui::tui::app::InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Hotkey(
                action,
            ))) => {
                ctrl_c_state.reset();
                let kind = match action {
                    TransientHotkeyAction::ReloadSubagentInspector => InspectorActionKind::Reload,
                    TransientHotkeyAction::GracefulStopSubagent => InspectorActionKind::GracefulStop,
                    TransientHotkeyAction::ForceCancelSubagent => InspectorActionKind::ForceCancel,
                    _ => continue,
                };
                return Some(InspectorAction { kind, selection: current_selection.clone() });
            }
            vtcode_ui::tui::app::InlineEvent::Transient(TransientEvent::Cancelled)
            | vtcode_ui::tui::app::InlineEvent::Cancel => {
                ctrl_c_state.reset();
                return None;
            }
            vtcode_ui::tui::app::InlineEvent::Exit => {
                redeliver_quit(handle, ctrl_c_state);
                return None;
            }
            vtcode_ui::tui::app::InlineEvent::Interrupt => {
                handle.close_transient();
                handle.force_redraw();
                return None;
            }
            vtcode_ui::tui::app::InlineEvent::RejectedSteerFallback { seq, input } => {
                if let Err(error) =
                    handle.defer_event(vtcode_ui::tui::app::InlineEvent::RejectedSteerFallback { seq, input })
                {
                    tracing::warn!(%error, "could not re-defer rejected steer fallback during agent inspector");
                }
            }
            _ => {}
        }
    }
}

/// One refresh of an inspector: what it shows and how soon it reloads itself.
struct InspectorView {
    title: String,
    status: String,
    summary: String,
    error: Option<String>,
    footer: &'static str,
    items: Vec<InlineListItem>,
    hotkeys: Vec<TransientHotkey>,
    refresh_after: Option<Duration>,
}

/// Show one inspector refresh and wait for the user or the refresh timer.
/// `selected` keeps the highlighted row across refreshes.
async fn show_inspector(
    s: &mut Session<'_>,
    view: InspectorView,
    selected: &mut Option<InlineListSelection>,
) -> Option<InspectorAction> {
    let mut detail = truncate_modal_text(&view.summary, 120);
    if let Some(error) = view.error.as_deref() {
        if !detail.is_empty() {
            detail.push_str(vtcode_config::constants::ui::META_BULLET_SEPARATOR);
        }
        detail.push_str("Error: ");
        detail.push_str(&truncate_modal_text(error, 80));
    }
    let mut lines = vec![view.status];
    if !detail.is_empty() {
        lines.push(detail);
    }
    let current = selected
        .take()
        .or_else(|| view.items.first().and_then(|item| item.selection.clone()));
    s.handle.show_transient(TransientRequest::List(ListOverlayRequest {
        title: view.title,
        lines,
        footer_hint: Some(view.footer.to_string()),
        items: view.items,
        selected: current.clone(),
        hotkeys: view.hotkeys,
        ..Default::default()
    }));
    let action = wait_for_inspector_action(
        &s.handle,
        &mut s.session,
        &s.ctrl_c_state,
        &s.ctrl_c_notify,
        current,
        view.refresh_after,
    )
    .await?;
    selected.clone_from(&action.selection);
    Some(action)
}

fn hotkey(key: char, action: TransientHotkeyAction) -> TransientHotkey {
    TransientHotkey { key: TransientHotkeyKey::CtrlChar(key), action }
}

pub(super) async fn show_active_agent_inspector(
    s: &mut Session<'_>,
    entry: SubagentStatusEntry,
) -> Result<SlashCommandControl> {
    let Some(controller) = s.tool_registry.subagent_controller() else {
        return Ok(SlashCommandControl::Continue);
    };
    let agent_id = entry.id;
    let mut selected = None;
    loop {
        let entry = controller.status_for(&agent_id).await?;
        let snapshot = controller.snapshot_for_thread(&agent_id).await?;
        let refresh_after = active_agent_inspector_refresh_after(&entry, &snapshot);
        let mode = if entry.background { "background" } else { "foreground" };
        let view = InspectorView {
            title: format!("Agent {}", entry.display_label),
            status: format!("{} • {} • {}", entry.status.as_str(), mode, entry.source),
            summary: active_agent_summary(&entry, &snapshot),
            error: entry.error.clone(),
            footer: if refresh_after.is_some() {
                "live preview in sidebar · auto-refresh status · enter open action · ctrl-r reload · ctrl-k close agent · esc close"
            } else {
                "live preview in sidebar · enter open action · ctrl-r reload · ctrl-k close agent · esc close"
            },
            items: active_agent_inspector_items(&entry),
            hotkeys: vec![
                hotkey('r', TransientHotkeyAction::ReloadSubagentInspector),
                hotkey('k', TransientHotkeyAction::GracefulStopSubagent),
            ],
            refresh_after,
        };
        let Some(action) = show_inspector(s, view, &mut selected).await else {
            return Ok(SlashCommandControl::Continue);
        };

        let stop = match action.kind {
            InspectorActionKind::Reload => continue,
            InspectorActionKind::GracefulStop | InspectorActionKind::ForceCancel => true,
            InspectorActionKind::Inspect => {
                let selection = action.selection.as_ref();
                if let Some(path) =
                    selection_path(selection, THREAD_TRANSCRIPT_PREFIX, entry.transcript_path.as_deref())
                {
                    return launch_editor_path(s, path).await;
                }
                selection_config_action(selection, THREAD_CANCEL_PREFIX).is_some()
            }
        };
        if stop && confirm_subagent_cancellation(s, entry.display_label.as_str()).await? {
            controller.stop_by_user(&agent_id).await?;
            refresh_local_agents(&s.handle, Some(&controller), s.tool_registry.exec_session_manager()).await?;
            s.renderer.line(MessageStyle::Info, &agent_closed_message(&entry))?;
        }
        return Ok(SlashCommandControl::Continue);
    }
}

/// How the user asked a background subprocess to end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SubprocessStop {
    Graceful,
    Force,
}

pub(super) async fn show_background_subprocess_inspector(
    s: &mut Session<'_>,
    entry: BackgroundSubprocessEntry,
) -> Result<SlashCommandControl> {
    let Some(controller) = s.tool_registry.subagent_controller() else {
        return Ok(SlashCommandControl::Continue);
    };
    let record_id = entry.id;
    let mut selected = None;
    loop {
        let entry = controller.background_snapshot(&record_id).await?.entry;
        let refresh_after = background_subprocess_refresh_after(
            &entry,
            s.vt_cfg
                .as_ref()
                .map_or(2_000, |cfg| cfg.subagents.background.refresh_interval_ms),
        );
        let pid = entry.pid.map_or_else(|| "-".to_string(), |pid| pid.to_string());
        let view = InspectorView {
            title: format!("Subprocess {}", entry.display_label),
            status: format!("{} • pid {} • {}", entry.status.as_str(), pid, entry.source),
            summary: background_subprocess_summary(&entry),
            error: entry.error.clone(),
            footer: if refresh_after.is_some() {
                "auto-refresh while active · enter open action · ctrl-r reload · ctrl-k graceful stop · ctrl-x force cancel"
            } else {
                "enter open action · ctrl-r reload · ctrl-k graceful stop · ctrl-x force cancel"
            },
            items: background_subprocess_inspector_items(&entry),
            hotkeys: vec![
                hotkey('r', TransientHotkeyAction::ReloadSubagentInspector),
                hotkey('k', TransientHotkeyAction::GracefulStopSubagent),
                hotkey('x', TransientHotkeyAction::ForceCancelSubagent),
            ],
            refresh_after,
        };
        let Some(action) = show_inspector(s, view, &mut selected).await else {
            return Ok(SlashCommandControl::Continue);
        };

        let stop = match action.kind {
            InspectorActionKind::Reload => continue,
            InspectorActionKind::GracefulStop => Some(SubprocessStop::Graceful),
            InspectorActionKind::ForceCancel => Some(SubprocessStop::Force),
            InspectorActionKind::Inspect => {
                let selection = action.selection.as_ref();
                let file = selection_path(selection, SUBPROCESS_TRANSCRIPT_PREFIX, entry.transcript_path.as_deref())
                    .or_else(|| selection_path(selection, SUBPROCESS_ARCHIVE_PREFIX, entry.archive_path.as_deref()));
                if let Some(path) = file {
                    return launch_editor_path(s, path).await;
                }
                if selection_config_action(selection, SUBPROCESS_STOP_PREFIX).is_some() {
                    Some(SubprocessStop::Graceful)
                } else {
                    selection_config_action(selection, SUBPROCESS_CANCEL_PREFIX).map(|_| SubprocessStop::Force)
                }
            }
        };
        let Some(stop) = stop else {
            return Ok(SlashCommandControl::Continue);
        };
        if !confirm_subprocess_action(s, entry.display_label.as_str(), stop == SubprocessStop::Force).await? {
            return Ok(SlashCommandControl::Continue);
        }
        let updated = match stop {
            SubprocessStop::Graceful => controller.graceful_stop_background(&record_id).await?,
            SubprocessStop::Force => controller.force_cancel_background(&record_id).await?,
        };
        refresh_local_agents(&s.handle, Some(&controller), s.tool_registry.exec_session_manager()).await?;
        render_subprocess_status(&mut s.renderer, &updated)?;
        return Ok(background_completion_control(&updated));
    }
}

fn active_agent_inspector_refresh_after(
    entry: &SubagentStatusEntry,
    snapshot: &vtcode_core::subagents::SubagentThreadSnapshot,
) -> Option<Duration> {
    (!entry.status.is_terminal() || snapshot.snapshot.turn_in_flight)
        .then_some(Duration::from_millis(ACTIVE_AGENT_INSPECTOR_REFRESH_MS))
}

fn background_subprocess_refresh_after(
    entry: &BackgroundSubprocessEntry,
    refresh_interval_ms: u64,
) -> Option<Duration> {
    matches!(
        entry.status,
        vtcode_core::subagents::BackgroundSubprocessStatus::Starting
            | vtcode_core::subagents::BackgroundSubprocessStatus::Running
    )
    .then_some(Duration::from_millis(refresh_interval_ms.max(250)))
}

fn active_agent_summary(
    entry: &SubagentStatusEntry,
    snapshot: &vtcode_core::subagents::SubagentThreadSnapshot,
) -> String {
    entry
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|summary| !summary.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            if snapshot.snapshot.turn_in_flight {
                "Turn in flight; streaming live updates.".to_string()
            } else if matches!(entry.status, vtcode_core::subagents::SubagentStatus::Queued) {
                "Queued and waiting to start.".to_string()
            } else if entry.status.is_terminal() {
                "No summary recorded".to_string()
            } else {
                "Running without a final summary yet.".to_string()
            }
        })
}

pub(super) fn background_subprocess_summary(entry: &BackgroundSubprocessEntry) -> String {
    entry
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|summary| !summary.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| match entry.status {
            vtcode_core::subagents::BackgroundSubprocessStatus::Starting => {
                "Starting; waiting for subprocess output.".to_string()
            }
            vtcode_core::subagents::BackgroundSubprocessStatus::Running => {
                "Running; waiting for transcript output.".to_string()
            }
            vtcode_core::subagents::BackgroundSubprocessStatus::Stopped
            | vtcode_core::subagents::BackgroundSubprocessStatus::Error => "No summary recorded".to_string(),
        })
}

fn background_subprocess_preview_placeholder(entry: &BackgroundSubprocessEntry) -> String {
    match entry.status {
        vtcode_core::subagents::BackgroundSubprocessStatus::Starting => {
            "Waiting for the subprocess to emit output...".to_string()
        }
        vtcode_core::subagents::BackgroundSubprocessStatus::Running => {
            "Subprocess is running; waiting for the next transcript update.".to_string()
        }
        vtcode_core::subagents::BackgroundSubprocessStatus::Stopped
        | vtcode_core::subagents::BackgroundSubprocessStatus::Error => "No recent output yet.".to_string(),
    }
}

fn active_agent_inspector_items(entry: &SubagentStatusEntry) -> Vec<InlineListItem> {
    let mut items = Vec::new();
    if entry.transcript_path.is_some() {
        items.push(
            ui_list::action(
                "Open transcript",
                "Open the archived child transcript in your editor".to_string(),
                Some("Open".to_string()),
                Tone::Accent,
                Some(InlineListSelection::ConfigAction(format!("{THREAD_TRANSCRIPT_PREFIX}{}", entry.id))),
            )
            .with_search_value("open transcript".to_string()),
        );
    }
    items.push(
        ui_list::action(
            "Stop agent",
            "Stop this delegated agent and keep the main session active".to_string(),
            Some("Ctrl+X".to_string()),
            Tone::Accent,
            Some(InlineListSelection::ConfigAction(format!("{THREAD_CANCEL_PREFIX}{}", entry.id))),
        )
        .with_search_value("cancel active agent".to_string()),
    );
    items
}

fn background_subprocess_inspector_items(entry: &BackgroundSubprocessEntry) -> Vec<InlineListItem> {
    let mut items = Vec::new();
    if entry.transcript_path.is_some() {
        items.push(
            ui_list::action(
                "Open transcript",
                "Open the archived subprocess transcript".to_string(),
                Some("Open".to_string()),
                Tone::Accent,
                Some(InlineListSelection::ConfigAction(format!("{SUBPROCESS_TRANSCRIPT_PREFIX}{}", entry.id))),
            )
            .with_search_value("open subprocess transcript".to_string()),
        );
    }
    if entry.archive_path.is_some() {
        items.push(
            ui_list::action(
                "Open archive",
                "Open the persisted session archive".to_string(),
                Some("Open".to_string()),
                Tone::Accent,
                Some(InlineListSelection::ConfigAction(format!("{SUBPROCESS_ARCHIVE_PREFIX}{}", entry.id))),
            )
            .with_search_value("open subprocess archive".to_string()),
        );
    }
    items.push(
        ui_list::action(
            "Graceful stop",
            "Request a clean shutdown for this subprocess".to_string(),
            Some("Ctrl+K".to_string()),
            Tone::Accent,
            Some(InlineListSelection::ConfigAction(format!("{SUBPROCESS_STOP_PREFIX}{}", entry.id))),
        )
        .with_search_value("graceful stop subprocess".to_string()),
    );
    items.push(
        ui_list::action(
            "Force cancel",
            "Close the subprocess immediately and clean up".to_string(),
            Some("Ctrl+X".to_string()),
            Tone::Accent,
            Some(InlineListSelection::ConfigAction(format!("{SUBPROCESS_CANCEL_PREFIX}{}", entry.id))),
        )
        .with_search_value("force cancel subprocess".to_string()),
    );
    items
}

async fn confirm_subagent_cancellation(s: &mut Session<'_>, name: &str) -> Result<bool> {
    confirm_list_action(s, "Stop subagent", &format!("Stop `{name}`? The main session goes on."), "Stop agent").await
}

async fn confirm_subprocess_action(s: &mut Session<'_>, name: &str, force: bool) -> Result<bool> {
    let (title, message, confirm_label) = subprocess_action_prompt(name, force);
    confirm_list_action(s, title, &message, confirm_label).await
}

#[cfg(test)]
pub(super) fn active_subagent_entries(entries: Vec<SubagentStatusEntry>) -> Vec<SubagentStatusEntry> {
    entries.into_iter().filter(|entry| !entry.status.is_terminal()).collect()
}

pub(super) fn visible_subagent_entries(mut entries: Vec<SubagentStatusEntry>) -> Vec<SubagentStatusEntry> {
    entries.retain(|entry| entry.status != vtcode_core::subagents::SubagentStatus::Closed);
    entries.sort_by(|left, right| {
        left.status
            .is_terminal()
            .cmp(&right.status.is_terminal())
            .then_with(|| right.updated_at.cmp(&left.updated_at))
            .then_with(|| right.created_at.cmp(&left.created_at))
    });
    entries
}

pub(super) fn subprocess_action_prompt(name: &str, force: bool) -> (&'static str, String, &'static str) {
    if force {
        ("Force cancel subprocess", format!("Force cancel `{name}` immediately?"), "Force cancel")
    } else {
        ("Graceful stop subprocess", format!("Request a graceful shutdown for `{name}`?"), "Graceful stop")
    }
}

async fn confirm_list_action(s: &mut Session<'_>, title: &str, message: &str, confirm_label: &str) -> Result<bool> {
    s.handle.show_list_modal(
        title.to_string(),
        vec![message.to_string()],
        vec![
            ui_list::action(
                confirm_label.to_string(),
                "Proceed with the selected action".to_string(),
                Some("Confirm".to_string()),
                Tone::Accent,
                Some(InlineListSelection::ConfigAction("agents:confirm-action".to_string())),
            )
            .with_search_value("confirm action".to_string()),
            ui_list::action(
                "Cancel",
                "Keep the subprocess/session running".to_string(),
                None,
                Tone::Neutral,
                Some(InlineListSelection::ConfigAction("agents:cancel-action".to_string())),
            )
            .with_search_value("cancel".to_string()),
        ],
        Some(InlineListSelection::ConfigAction("agents:cancel-action".to_string())),
        None,
    );
    let Some(selection) = wait_for_list_modal_selection(s).await else {
        return Ok(false);
    };
    Ok(matches!(
        selection,
        InlineListSelection::ConfigAction(action) if action == "agents:confirm-action"
    ))
}

pub(super) fn render_background_setup_guidance(s: &mut Session<'_>) -> Result<()> {
    s.renderer.line(
        MessageStyle::Info,
        "Background subagents are opt-in. VT Code will not launch one until it is explicitly configured.",
    )?;
    s.renderer.line(
        MessageStyle::Output,
        r#"Add `[subagents.background] enabled = true` and `default_agent = "<agent-name>"`, then use `Ctrl+B` or `/config subprocess toggle`."#,
    )?;
    s.renderer.line(
        MessageStyle::Info,
        "Use `/agent` to browse available agent names. `/config subprocess` opens the Background panel.",
    )?;
    Ok(())
}

pub(super) fn render_active_agent_status_text(
    s: &mut Session<'_>,
    entry: &SubagentStatusEntry,
    snapshot: &vtcode_core::subagents::SubagentThreadSnapshot,
) -> Result<()> {
    s.renderer.line(
        MessageStyle::Info,
        &format!(
            "{} {} {}",
            entry.display_label,
            entry.status.as_str(),
            if entry.background {
                "(background)"
            } else {
                "(delegated)"
            }
        ),
    )?;
    s.renderer
        .line(MessageStyle::Output, &format!("Summary: {}", active_agent_summary(entry, snapshot)))?;
    if let Some(path) = entry.transcript_path.as_ref() {
        s.renderer
            .line(MessageStyle::Info, &format!("Transcript: {}", path.display()))?;
    }
    Ok(())
}

pub(super) fn render_background_subprocess_status_text(
    renderer: &mut AnsiRenderer,
    snapshot: &vtcode_core::subagents::BackgroundSubprocessSnapshot,
) -> Result<()> {
    render_subprocess_status(renderer, &snapshot.entry)?;
    if let Some(path) = snapshot.entry.transcript_path.as_ref().or(snapshot.entry.archive_path.as_ref()) {
        renderer.line(MessageStyle::Info, &format!("Transcript: {}", path.display()))?;
    }
    let preview = if snapshot.preview.trim().is_empty() {
        background_subprocess_preview_placeholder(&snapshot.entry)
    } else {
        snapshot.preview.clone()
    };
    renderer.line(MessageStyle::Output, &format!("Preview: {preview}"))?;
    Ok(())
}

pub(super) fn render_subprocess_status(renderer: &mut AnsiRenderer, entry: &BackgroundSubprocessEntry) -> Result<()> {
    renderer.line(
        MessageStyle::Info,
        &format!(
            "{} {} pid {}",
            entry.display_label,
            entry.status.as_str(),
            entry.pid.map(|pid| pid.to_string()).unwrap_or_else(|| "-".to_string())
        ),
    )?;
    renderer.line(MessageStyle::Output, &format!("Summary: {}", background_subprocess_summary(entry)))?;
    if let Some(error) = entry.error.as_deref() {
        renderer.line(MessageStyle::Error, &format!("Error: {error}"))?;
    }
    Ok(())
}

pub(super) async fn handle_list_subprocesses_text(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    let Some(controller) = s.tool_registry.subagent_controller() else {
        s.renderer.line(MessageStyle::Info, SUBAGENT_CONTROLLER_INACTIVE_MESSAGE)?;
        return Ok(SlashCommandControl::Continue);
    };

    let entries = controller.refresh_background_processes().await?;
    if entries.is_empty() {
        s.renderer.line(MessageStyle::Info, "No managed background subprocesses.")?;
        return Ok(SlashCommandControl::Continue);
    }

    for entry in entries {
        render_subprocess_status(&mut s.renderer, &entry)?;
    }

    Ok(SlashCommandControl::Continue)
}

async fn launch_editor_path(s: &mut Session<'_>, path: String) -> Result<SlashCommandControl> {
    super::super::apps::launch_editor_from_context(s, Some(path)).await
}

pub(super) async fn handle_list_threads_text(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    let Some(controller) = s.tool_registry.subagent_controller() else {
        s.renderer.line(MessageStyle::Info, SUBAGENT_CONTROLLER_INACTIVE_MESSAGE)?;
        return Ok(SlashCommandControl::Continue);
    };

    let threads = visible_subagent_entries(controller.status_entries().await);
    if threads.is_empty() {
        s.renderer
            .line(MessageStyle::Info, &format!("No delegated agents in main thread {}.", s.turn_run_id.0))?;
        return Ok(SlashCommandControl::Continue);
    }

    let active_count = threads.iter().filter(|entry| !entry.status.is_terminal()).count();
    s.renderer.line(
        MessageStyle::Info,
        &format!("Delegated agents for main thread {} ({} active):", s.turn_run_id.0, active_count),
    )?;
    for entry in threads {
        let summary = entry.summary.unwrap_or_default();
        let summary = summary.trim();
        let suffix = if summary.is_empty() {
            String::new()
        } else {
            format!(" - {summary}")
        };
        s.renderer.line(
            MessageStyle::Output,
            &format!("{} {} {}{}", entry.id, entry.agent_name, status_label(entry.status), suffix),
        )?;
    }
    Ok(SlashCommandControl::Continue)
}
