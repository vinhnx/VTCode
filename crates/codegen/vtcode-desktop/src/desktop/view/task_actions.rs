//! What the user does to running work, and what the service answers: move the
//! foreground command to the background, stop one task, message one agent.

use super::*;
use crate::desktop::activity_tasks::{ActivityTasks, TaskRow};
use crate::desktop::task_requests::TaskRequest;
use vtcode_desktop_protocol::SubagentKind;

impl DesktopView {
    /// Whether "Run in background" would move something. A command that still
    /// waits for the user's approval is listed as in progress but has not
    /// started.
    pub(super) fn foreground_command_running(&self) -> bool {
        self.running
            && self.backend.is_some()
            && self.interaction_panel.interaction.is_none()
            && self.activity_tasks().has_foreground_command()
    }

    /// The labelled way to move the running command to the background. Drawn
    /// only while [`Self::foreground_command_running`] holds.
    pub(super) fn background_button(&self, id: impl Into<gpui_kit::ElementId>) -> Button {
        let label = "Run in background";
        desktop_ghost_button(id)
            .icon(IconName::ChevronsDown)
            .label(label)
            .accessibility_label(label)
            .xsmall()
            .tooltip_with_action(
                rust_i18n::t!("app.composer.background_operation_tooltip").to_string(),
                &BackgroundOperation,
                Some(key_context::DESKTOP),
            )
            .desktop_disabled(self.activity.background_pending)
            .dispatches_desktop_action(BackgroundOperation, self.focus_handle.clone())
    }

    /// The same action on the row of the running command itself. It keeps its
    /// place and shows while the pointer is over `group` or it has the keyboard
    /// focus, so nothing moves and a quiet transcript stays quiet.
    pub(super) fn background_row_action(&self, id: String, group: gpui_kit::SharedString) -> AnyElement {
        let label = "Run in background";
        div()
            .id(format!("{id}-reveal"))
            .test_support()
            .flex_none()
            .opacity(0.)
            .group_hover(group, |style| style.opacity(1.))
            .in_focus(|style| style.opacity(1.))
            .child(
                desktop_ghost_button(id)
                    .icon(IconName::ChevronsDown)
                    .accessibility_label(label)
                    .xsmall()
                    .tooltip_with_action(label, &BackgroundOperation, Some(key_context::DESKTOP))
                    .desktop_disabled(self.activity.background_pending)
                    .dispatches_desktop_action(BackgroundOperation, self.focus_handle.clone()),
            )
            .into_any_element()
    }

    /// Under the conversation: the way to the work that runs beside it.
    pub(super) fn render_task_links(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let background = self.activity_tasks().background_running();
        if background == 0 {
            return None;
        }
        let label = match background {
            1 => "1 background task running".to_owned(),
            count => format!("{count} background tasks running"),
        };
        let links = div()
            .id("transcript-task-links")
            .test_support()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .pb_2()
            .child(pane_link(
                desktop_ghost_button("transcript-background-tasks")
                    .icon(IconName::Activity)
                    .label(label.clone())
                    .accessibility_label(label)
                    .xsmall(),
                PaneTarget::Tab(SidePaneTab::Activity),
                self,
                cx,
            ));
        Some(self.conversation_content_column(div().child(links)).into_any_element())
    }

    pub(super) fn confirm_stop_task(&self, task: &TaskRow, window: &mut Window, cx: &mut Context<Self>) {
        let (Some((id, kind)), Some(session_id)) = (task.stop_target(), self.selected_session_id.clone()) else {
            return;
        };
        let detail = match kind {
            SubagentKind::ExecSession => "The command ends now. Work it has not finished is lost.",
            SubagentKind::Delegated | SubagentKind::Background => {
                "The agent ends now, with any agents it started. Work it has not finished is lost."
            }
        };
        let id = id.to_owned();
        prompt_confirm::spawn_destructive_confirm(
            format!("Stop \"{}\"?", task.title),
            detail.to_owned(),
            "Stop".to_owned(),
            rust_i18n::t!("app.side_pane.rename_cancel").to_string(),
            window,
            cx,
            move |view, _, cx| view.stop_task_after_confirm(session_id, id, kind, cx),
        );
    }

    /// Split from the native prompt, which a headless test cannot answer.
    pub(super) fn stop_task_after_confirm(
        &mut self,
        session_id: String,
        task_id: String,
        kind: SubagentKind,
        cx: &mut Context<Self>,
    ) {
        // The answer may come after the task ended or the user moved on.
        if self.selected_session_id.as_deref() != Some(session_id.as_str())
            || !self
                .activity_tasks()
                .running
                .iter()
                .any(|task| task.stop_target().is_some_and(|(id, _)| id == task_id))
            || self.activity.stopping.contains(&task_id)
        {
            return;
        }
        self.activity.notice = None;
        let params = protocol::TaskStopParams { session_id, task_id: task_id.clone(), kind };
        if self.request(protocol::method::TASK_STOP, json!(params)) {
            let _new = self.activity.stopping.insert(task_id);
        } else {
            self.activity.notice = Some(rust_i18n::t!(i18n::QUEUE_FULL).to_string());
        }
        cx.notify();
    }

    /// Stop each foreground command by itself. The session-wide force-cancel is
    /// no substitute: during a turn it also ends the turn and background work.
    pub(super) fn stop_foreground_commands(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        let commands: Vec<_> = self.activity_tasks().foreground_commands().map(str::to_owned).collect();
        for id in commands {
            self.stop_task_after_confirm(session_id.clone(), id, SubagentKind::ExecSession, cx);
        }
    }

    /// Take every finished task off the list. The transcript keeps them.
    pub(super) fn clear_finished_tasks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.restored_history.restored_activity.iter().chain(self.transcript.items());
        let finished: Vec<_> = ActivityTasks::finished_keys(rows, self.activity.entries()).collect();
        self.activity.clear_finished(finished.into_iter());
        // The button that had focus may be gone.
        self.side_pane.content_focus.focus(window, cx);
        cx.notify();
    }

    /// Settle one answer. Returns whether anything changed on screen.
    pub(super) fn handle_task_response(
        &mut self,
        request: TaskRequest,
        result: Option<Value>,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selected = |session_id: &str| self.selected_session_id.as_deref() == Some(session_id);
        match request {
            TaskRequest::Background { session_id } => {
                if !selected(&session_id) {
                    return false;
                }
                self.activity.background_pending = false;
                if let Some(error) = error {
                    self.error = Some(error);
                    return true;
                }
                let outcome = result
                    .and_then(|result| serde_json::from_value::<protocol::ExecBackgroundResult>(result).ok())
                    .map(|result| result.outcome);
                match outcome {
                    Some(protocol::ExecBackgroundOutcome::Requested) => {
                        self.clear_error();
                        self.status = rust_i18n::t!("app.service.background_accepted").to_string();
                        self.show_activity_beside_conversation(window, cx);
                    }
                    Some(protocol::ExecBackgroundOutcome::AtCapacity) => {
                        crate::desktop::notifications::background_not_moved(
                            "Too many commands already run in the background. Stop one, then try again.",
                            window,
                            cx,
                        );
                    }
                    Some(protocol::ExecBackgroundOutcome::NoForeground) => {
                        crate::desktop::notifications::background_not_moved(
                            "No command is running that could move to the background.",
                            window,
                            cx,
                        );
                    }
                    None => self.error = Some("The service gave an answer this app does not know.".into()),
                }
                true
            }
            TaskRequest::Stop { session_id, task_id } => {
                if !selected(&session_id) {
                    return false;
                }
                // On success the row stays "Stopping" until the list says that
                // the task ended.
                if let Some(error) = error {
                    let _was_stopping = self.activity.stopping.remove(&task_id);
                    self.activity.notice = Some(format!("Could not stop the task: {error}"));
                }
                true
            }
            TaskRequest::Message { session_id, agent_id, message } => {
                selected(&session_id) && self.settle_agent_message(&agent_id, &message, error, window, cx)
            }
            TaskRequest::History { request_id } => self.accept_agent_history(&request_id, result, error),
        }
    }

    /// Bring Activity up without taking focus, and only where it fits beside
    /// the conversation. Someone typing in the pane keeps their tab.
    fn show_activity_beside_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open()
            || self.current_route() != Route::Workspace
            || self.side_pane_contains_focus(window, cx)
            || self.side_pane.maximized
        {
            return;
        }
        let was_open = self.side_pane_placement(window) != SidePanePlacement::Hidden;
        self.side_pane.reveal();
        if !matches!(self.side_pane_placement(window), SidePanePlacement::Beside(_)) {
            if !was_open {
                self.side_pane.hide();
            }
            return;
        }
        self.side_pane.select(SidePaneTab::Activity);
        self.save_preferences();
    }
}
