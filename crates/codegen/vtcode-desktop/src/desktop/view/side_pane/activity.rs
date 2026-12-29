//! Activity tab: commands and agents, running first. A task expands in place
//! to its command and the end of its output; the full capture opens in the
//! same tab.

use super::super::transcript_command::command_preview;
use super::*;
use crate::desktop::activity_tasks::{ActivityTasks, TaskRow, TaskSource, TaskState};
use crate::desktop::markdown::render_code_preview;
use vtcode_desktop_protocol::SubagentKind;

/// Output lines shown under an expanded task before "Open full output".
const TASK_OUTPUT_LINES: usize = 12;
const DURATION_TICK: Duration = Duration::from_secs(1);

impl DesktopView {
    /// The task list, rebuilt only when a row, a restored row, or the
    /// service's list changed. Output text is not an input.
    pub(in crate::desktop::view) fn activity_tasks(&self) -> Rc<ActivityTasks> {
        let key = ActivityKey {
            transcript: self.transcript.activity_revision(),
            restored: self.restored_history.restored_activity_revision,
            entries: self.activity.entries_revision(),
        };
        let mut memo = self.activity.projection.borrow_mut();
        if let Some((cached, tasks)) = memo.as_ref()
            && *cached == key
        {
            return tasks.clone();
        }
        let rows = self.restored_history.restored_activity.iter().chain(self.transcript.items());
        let tasks = Rc::new(ActivityTasks::project(rows, self.activity.entries(), self.activity.cleared()));
        *memo = Some((key, tasks.clone()));
        tasks
    }

    /// Accept a list for the selected session only. A late notification for a
    /// session the user left must not show its work under another thread.
    pub(in crate::desktop::view) fn apply_subagents(&mut self, changed: protocol::SubagentsChanged) -> bool {
        let applied =
            self.selected_session_id.as_deref() == Some(changed.session_id.as_str()) && self.activity.apply(changed);
        if applied {
            self.follow_agent();
        }
        applied
    }

    pub(super) fn render_activity_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.output_viewer.is_some() {
            return self.render_output_viewer(cx);
        }
        if self.activity.agent.is_some() {
            return self.render_agent_view(cx);
        }
        let tasks = self.activity_tasks();
        let colors = cx.theme().colors;
        let pane = div()
            .id("side-pane-activity")
            .test_support()
            .track_focus(&self.side_pane.content_focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col();
        if tasks.is_empty() {
            return pane
                .child(centered_empty_state(
                    rust_i18n::t!("app.side_pane.empty_activity_title").to_string(),
                    rust_i18n::t!("app.side_pane.empty_activity_description").to_string(),
                    SidePaneTab::Activity.icon(),
                ))
                .into_any_element();
        }
        if !tasks.running.is_empty() {
            self.ensure_activity_tick(cx);
        }
        let pane = pane.children(
            self.activity
                .notice
                .clone()
                .map(|notice| warning_alert("activity-notice", notice, &colors)),
        );
        let mut content = div().w_full().flex().flex_col().gap_1().p_2();
        if !tasks.running.is_empty() {
            content = content.child(self.render_running_header(&tasks, cx));
            for task in &tasks.running {
                content = content.child(self.render_task(task, &colors, cx));
            }
        }
        if !tasks.finished.is_empty() {
            content = content.child(self.render_finished_header(&tasks, cx));
            if !self.activity.finished_collapsed {
                for task in &tasks.finished {
                    content = content.child(self.render_task(task, &colors, cx));
                }
                if tasks.finished_total > tasks.finished.len() {
                    content = content.child(
                        div()
                            .id("activity-finished-capped")
                            .test_support()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .text_color(themes::muted_text(&colors))
                            .child(
                                rust_i18n::t!(
                                    "app.side_pane.finished_capped",
                                    count = tasks.finished.len(),
                                    total = tasks.finished_total
                                )
                                .to_string(),
                            ),
                    );
                }
            }
        }
        pane.child(scroll_column("activity-scroll", &self.activity.scroll, content))
            .into_any_element()
    }

    fn render_running_header(&self, tasks: &ActivityTasks, cx: &mut Context<Self>) -> AnyElement {
        let hint = rust_i18n::t!("app.side_pane.stop_commands_hint").to_string();
        let can_stop = tasks.foreground_commands().any(|id| !self.activity.stopping.contains(id));
        div()
            .id("activity-running")
            .test_support()
            .flex()
            .items_center()
            .justify_between()
            .pl_2()
            .child(section_label(
                rust_i18n::t!("app.side_pane.running_section").to_string(),
                tasks.running.len(),
                None,
                cx.theme().colors,
            ))
            .child(
                desktop_ghost_button("activity-stop-commands")
                    .label(rust_i18n::t!("app.side_pane.stop_commands").to_string())
                    .xsmall()
                    .tooltip(hint)
                    .desktop_disabled(self.backend.is_none() || !can_stop)
                    .on_click(cx.listener(|view, _, _, cx| view.stop_foreground_commands(cx))),
            )
            .into_any_element()
    }

    fn render_finished_header(&self, tasks: &ActivityTasks, cx: &mut Context<Self>) -> AnyElement {
        let expanded = !self.activity.finished_collapsed;
        let label = rust_i18n::t!("app.side_pane.finished_section").to_string();
        let failed = (tasks.failed_total > 0).then(|| format!("{} failed", tasks.failed_total));
        let name = [
            Some(label.clone()),
            Some(tasks.finished_total.to_string()),
            failed.clone(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
        let toggle = desktop_ghost_button("activity-finished-toggle")
            .flex_1()
            .min_w_0()
            .small()
            .aria_expanded(expanded)
            .accessibility_label(name)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section_label(label, tasks.finished_total, failed, cx.theme().colors))
                    .child(transcript_chevron_lane(expanded)),
            )
            .on_click(cx.listener(|view, _, _, cx| {
                view.activity.finished_collapsed = !view.activity.finished_collapsed;
                cx.notify();
            }));
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_1()
            .child(toggle)
            .child(
                desktop_ghost_button("activity-clear-finished")
                    .label("Clear")
                    .accessibility_label("Clear finished")
                    .tooltip("Take finished tasks off this list. The conversation keeps them.")
                    .xsmall()
                    .on_click(cx.listener(|view, _, window, cx| view.clear_finished_tasks(window, cx))),
            )
            .into_any_element()
    }

    fn render_task(
        &mut self,
        task: &TaskRow,
        colors: &gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let expanded = self.activity.expanded.contains(&task.key);
        let details = expanded.then(|| self.render_task_details(task, colors, cx));
        let key = task.key.clone();
        let state = task_state_label(task.state);
        let elapsed = self
            .task_elapsed(&task.source)
            .map(|elapsed| humanize_elapsed(i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)));
        let name = [Some(task.title.to_string()), Some(state.clone()), elapsed.clone()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");
        // Running and done are the expected outcomes and read from the icon;
        // anything else also says so in words.
        let note = (!matches!(task.state, TaskState::Running | TaskState::Done)).then_some(state);
        let color = task_state_color(task.state, colors);
        let icon = match task.state {
            TaskState::Running => running_indicator(format!("activity-spinner-{}", task.key), colors),
            TaskState::Queued | TaskState::Waiting => {
                Icon::new(IconName::Pause).xsmall().text_color(color).into_any_element()
            }
            TaskState::Done => Icon::new(IconName::Check).xsmall().text_color(color).into_any_element(),
            TaskState::Failed { .. } => Icon::new(IconName::CircleX).xsmall().text_color(color).into_any_element(),
            TaskState::Interrupted | TaskState::Unknown => {
                Icon::new(IconName::Minus).xsmall().text_color(color).into_any_element()
            }
        };
        let is_command = matches!(
            task.source,
            TaskSource::Command { .. } | TaskSource::Service { kind: SubagentKind::ExecSession, .. }
        );
        let mono = cx.theme().mono_font_family.clone();
        let header = desktop_ghost_button(format!("activity-task-{}", task.key))
            .flex_1()
            .min_w_0()
            .small()
            .aria_expanded(expanded)
            .accessibility_label(name)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(themes::layout::ICON_SLOT)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_left()
                            .when(is_command, |title| title.font_family(mono))
                            .child(task.title.clone()),
                    )
                    .when_some(note, |row, note| {
                        row.child(div().flex_shrink_0().text_xs().text_color(color).child(note))
                    })
                    .when_some(elapsed, |row, elapsed| {
                        row.child(
                            div()
                                .id(format!("activity-elapsed-{}", task.key))
                                .test_support()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(themes::muted_text(colors))
                                .child(elapsed),
                        )
                    }),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                if !view.activity.expanded.remove(&key) {
                    let _inserted = view.activity.expanded.insert(key.clone());
                }
                cx.notify();
            }));
        let live = task.state.is_live();
        let stop = self.stop_task_button(format!("activity-stop-{}", task.key), task, cx);
        let movable = live
            && matches!(task.source, TaskSource::Command { detached: false, .. })
            && self.foreground_command_running();
        let agent = match &task.source {
            TaskSource::Service { id, .. } if self.agent_has_view(id) => Some(id.clone()),
            _ => None,
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .when(live, |card| {
                card.rounded_lg()
                    .border_1()
                    .border_color(themes::soft_edge_color(colors))
                    .bg(colors.popover)
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(header)
                    .children(agent.map(|id| {
                        desktop_ghost_button(format!("activity-open-agent-{id}"))
                            .label("Open")
                            .accessibility_label(format!("Open agent: {}", task.title))
                            .xsmall()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.open_pane_target(PaneTarget::Subagent { id: id.clone() }, window, cx);
                            }))
                    }))
                    .children(movable.then(|| self.background_button(format!("activity-background-{}", task.key))))
                    .children(stop),
            )
            .children(details)
            .into_any_element()
    }

    /// Stop for this task alone.
    pub(super) fn stop_task_button(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        task: &TaskRow,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let (target, _) = task.stop_target()?;
        let stopping = self.activity.stopping.contains(target);
        let label = if stopping { "Stopping…" } else { "Stop" };
        let task = task.clone();
        let button = desktop_ghost_button(id);
        let button = if stopping {
            button.label(label)
        } else {
            button.icon(IconName::Square).tooltip("Stop this task")
        };
        Some(
            button
                .accessibility_label(format!("{label} {}", task.title))
                .xsmall()
                .desktop_disabled(stopping || self.backend.is_none())
                .on_click(cx.listener(move |view, _, window, cx| view.confirm_stop_task(&task, window, cx))),
        )
    }

    fn render_task_details(
        &mut self,
        task: &TaskRow,
        colors: &gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (kind, command, output) = match &task.source {
            TaskSource::Command { row_id, detached } => {
                let row = self
                    .transcript
                    .position_by_id(row_id)
                    .and_then(|index| self.transcript.get(index))
                    .or_else(|| self.restored_history.restored_activity.iter().rfind(|row| &row.id == row_id));
                let command = row.and_then(|row| row.command.clone());
                let output = row.and_then(|row| row.output.clone()).map(|output| {
                    resolve_tool_tail(row_id, &output, self.transcript.revision(), true, &mut self.tool_tail_cache)
                });
                let kind = if *detached {
                    rust_i18n::t!("app.side_pane.kind_background_command")
                } else {
                    rust_i18n::t!("app.side_pane.kind_command")
                };
                (kind.to_string(), command, output)
            }
            TaskSource::Service { id, kind } => {
                let entry = self.activity.entry(id);
                let output = entry
                    .map(|entry| entry.preview.as_str())
                    .filter(|preview| !preview.trim().is_empty())
                    .or_else(|| entry.and_then(|entry| entry.summary.as_deref()))
                    .map(|text| crate::desktop::output_tail::display_output_tail(&text.to_owned().into()));
                let kind = match kind {
                    SubagentKind::Delegated => rust_i18n::t!("app.side_pane.kind_agent"),
                    SubagentKind::Background => rust_i18n::t!("app.side_pane.kind_background_agent"),
                    SubagentKind::ExecSession => rust_i18n::t!("app.side_pane.kind_background_command"),
                };
                (kind.to_string(), None, output)
            }
        };
        let tail = output
            .as_deref()
            .map(|output| last_lines(output, TASK_OUTPUT_LINES))
            .filter(|tail| !tail.trim().is_empty());
        // Service entries carry only this bounded preview; there is no fuller
        // capture to open.
        let full_output = match &task.source {
            TaskSource::Command { row_id, .. } if tail.is_some() => Some(row_id.clone()),
            _ => None,
        };
        let has_tail = tail.is_some();
        let typed_command = command.clone();
        div()
            .id(format!("activity-details-{}", task.key))
            .test_support()
            .w_full()
            .min_w_0()
            .pl(themes::layout::padding::TITLE_SPINE)
            .pr_2()
            .pb_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_xs().text_color(themes::muted_text(colors)).child(kind))
            .when_some(command, |details, command| {
                details.child(render_code_preview(
                    format!("activity-command-{}", task.key),
                    "command.sh",
                    command_preview(&command, false).visible.into(),
                    cx,
                ))
            })
            .when_some(tail, |details, tail| {
                details.child(render_code_preview(
                    format!("activity-output-{}", task.key),
                    "output.txt",
                    tail.to_owned().into(),
                    cx,
                ))
            })
            .when(!has_tail, |details| {
                details.child(
                    div()
                        .text_xs()
                        .text_color(themes::muted_text(colors))
                        .child(rust_i18n::t!("app.side_pane.no_output").to_string()),
                )
            })
            .when(full_output.is_some() || typed_command.is_some(), |details| {
                details.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .when_some(full_output, |actions, row_id| {
                            actions.child(
                                desktop_ghost_button(format!("activity-open-output-{}", task.key))
                                    .label(rust_i18n::t!("app.side_pane.open_full_output").to_string())
                                    .xsmall()
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.open_output_viewer_for(row_id.clone(), window, cx);
                                    })),
                            )
                        })
                        .when_some(typed_command, |actions, command| {
                            actions.child(
                                desktop_ghost_button(format!("activity-type-command-{}", task.key))
                                    .label(rust_i18n::t!("app.side_pane.terminal_type_command").to_string())
                                    .xsmall()
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.type_in_terminal(&command, window, cx);
                                    })),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    pub(super) fn task_elapsed(&self, source: &TaskSource) -> Option<Duration> {
        match source {
            TaskSource::Command { row_id, .. } => {
                let index = self.transcript.position_by_id(row_id)?;
                self.transcript.get(index)?.observed_elapsed()
            }
            TaskSource::Service { id, .. } => self.activity.entry_elapsed(id),
        }
    }

    /// Redraw durations once a second while the tab shows running work. The
    /// task ends itself, so a hidden or idle tab costs nothing.
    pub(super) fn ensure_activity_tick(&mut self, cx: &mut Context<Self>) {
        if self.activity.tick.is_some() {
            return;
        }
        self.activity.tick = Some(cx.spawn(async move |weak_view, cx| {
            loop {
                cx.background_executor().timer(DURATION_TICK).await;
                let live = weak_view.update(cx, |view, cx| {
                    let live = view.side_pane_shows(&SidePaneTab::Activity)
                        && view.output_viewer.is_none()
                        && !view.activity_tasks().running.is_empty();
                    if live {
                        cx.notify();
                    } else {
                        view.activity.tick = None;
                    }
                    live
                });
                if !live.unwrap_or(false) {
                    break;
                }
            }
        }));
    }
}

fn section_label(
    label: String,
    count: usize,
    failed: Option<String>,
    colors: gpui_kit::component::theme::ThemeColor,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .font_medium()
        .child(label)
        .child(div().text_color(themes::muted_text(&colors)).child(count.to_string()))
        .children(failed.map(|failed| div().text_xs().text_color(colors.danger).child(failed)))
        .into_any_element()
}

pub(super) fn task_state_label(state: TaskState) -> String {
    match state {
        TaskState::Queued => rust_i18n::t!("app.side_pane.state_queued").to_string(),
        TaskState::Running => rust_i18n::t!("app.side_pane.status_running").to_string(),
        TaskState::Waiting => rust_i18n::t!("app.side_pane.state_waiting").to_string(),
        TaskState::Done => rust_i18n::t!("app.side_pane.status_done").to_string(),
        TaskState::Failed { exit_code: None } => rust_i18n::t!("app.side_pane.status_failed").to_string(),
        TaskState::Failed { exit_code: Some(code) } => {
            format!("{} ({code})", rust_i18n::t!("app.side_pane.status_failed"))
        }
        TaskState::Interrupted => rust_i18n::t!("app.side_pane.status_interrupted").to_string(),
        TaskState::Unknown => rust_i18n::t!("app.side_pane.status_other").to_string(),
    }
}

fn task_state_color(state: TaskState, colors: &gpui_kit::component::theme::ThemeColor) -> gpui_kit::Hsla {
    match state {
        TaskState::Failed { .. } => colors.danger,
        TaskState::Interrupted => colors.warning,
        TaskState::Done => colors.success,
        TaskState::Queued | TaskState::Running | TaskState::Waiting | TaskState::Unknown => themes::muted_text(colors),
    }
}

/// The last `count` lines of `text`, ignoring trailing blank lines.
fn last_lines(text: &str, count: usize) -> &str {
    let text = text.trim_end();
    let start = text
        .rmatch_indices('\n')
        .nth(count.saturating_sub(1))
        .map_or(0, |(index, _)| index + 1);
    text.get(start..).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::last_lines;

    #[test]
    fn last_lines_keeps_the_end_on_line_boundaries() {
        assert_eq!(last_lines("a\nb\nc\n\n", 2), "b\nc");
        assert_eq!(last_lines("a\nb", 2), "a\nb");
        assert_eq!(last_lines("界\n終", 1), "終");
        assert_eq!(last_lines("", 3), "");
    }
}
