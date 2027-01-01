//! Tasks tab: the latest typed checklist snapshot with the same resolved
//! title, completion count, and indented status tree as the CLI panel.

use super::super::transcript_activity::{task_row_color, task_text};
use super::*;
use vtcode_exec_events::tracker::{TrackerItemState, TrackerItemStatus, TrackerSnapshot};

/// Deepest tree indent rendered; deeper rows clamp so a pathological
/// `index_path` cannot push content out of the pane.
const MAX_TASK_DEPTH: usize = 6;

/// Line height of a task, shared by its text and its status glyph.
const TASK_LINE: gpui_kit::Rems = gpui_kit::rems(1.25);

impl DesktopView {
    pub(super) fn render_tasks_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let pane = div()
            .id("side-pane-tasks")
            .test_support()
            .track_focus(&self.side_pane.content_focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col();
        let Some(snapshot) = self.tracker_snapshot.as_ref().filter(|snapshot| !snapshot.items.is_empty()) else {
            return pane
                .child(centered_empty_state(
                    "No tasks yet",
                    "Task tracker updates will appear here.",
                    SidePaneTab::Tasks.icon(),
                ))
                .into_any_element();
        };
        let title = tracker_panel_title(snapshot);
        let progress = format!("{}/{} complete", snapshot.completed, snapshot.total);
        let current = tracker_current_index(&snapshot.items);
        let row_count = snapshot.items.len();
        let header = div()
            .id("tasks-pane-header")
            .test_support()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .child(
                div()
                    .id("tasks-title")
                    .test_support()
                    .aria_label(title.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(row_title(title, &colors)),
            )
            .child(
                div()
                    .id("tasks-progress")
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(progress.clone())
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(themes::muted_text(&colors))
                    .child(progress),
            );
        let rows = div()
            .id("tasks-rows")
            .test_support()
            .role(gpui_kit::Role::List)
            .aria_label("Checklist tasks".to_string())
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_4()
            .children(
                snapshot
                    .items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| render_task_row(item, index, row_count, Some(index) == current, &colors)),
            );
        pane.child(header)
            .child(pane_divider("tasks-pane-divider", false, &colors))
            .child(scroll_column("tasks-scroll", &self.side_pane.tasks_scroll, rows))
            .into_any_element()
    }
}

/// Resolved checklist title, matching the CLI panel's fallback chain.
fn tracker_panel_title(snapshot: &TrackerSnapshot) -> String {
    vtcode_commons::tracker_title::resolve_tracker_title(
        Some(snapshot.title.as_str()),
        snapshot.items.first().map(|item| item.description.as_str()),
        "Task tracker",
    )
}

/// Tree depth from a dotted (`1.2`) or flat (`1`) index path.
fn tracker_task_depth(index_path: &str) -> usize {
    index_path.split('.').count().saturating_sub(1).min(MAX_TASK_DEPTH)
}

/// Lowercase status fragment for accessible row labels ("Write code, in
/// progress").
fn tracker_status_label(status: TrackerItemStatus) -> &'static str {
    match status {
        TrackerItemStatus::Pending => "pending",
        TrackerItemStatus::InProgress => "in progress",
        TrackerItemStatus::Completed => "completed",
        TrackerItemStatus::Blocked => "blocked",
        TrackerItemStatus::Unknown => "unknown",
    }
}

/// Status glyph of a task, with an empty box for what is still to do, as the
/// CLI panel draws it.
fn task_status_icon(status: TrackerItemStatus) -> IconName {
    match status {
        TrackerItemStatus::Completed => IconName::Check,
        TrackerItemStatus::InProgress => IconName::ArrowRight,
        TrackerItemStatus::Blocked => IconName::CircleX,
        TrackerItemStatus::Pending | TrackerItemStatus::Unknown => IconName::Square,
    }
}

/// One task row: depth indent, status glyph, and the whole description,
/// wrapped. The glyph stays on the first line.
fn render_task_row(
    item: &TrackerItemState,
    index: usize,
    row_count: usize,
    is_current: bool,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> AnyElement {
    let depth = tracker_task_depth(item.index_path.as_str());
    let label = format!("{}, {}", item.description, tracker_status_label(item.status));
    let mut row = div()
        .id(format!("task-row-{}", item.index_path))
        .test_support()
        .role(gpui_kit::Role::ListItem)
        .aria_label(label)
        .aria_position_in_set(index + 1)
        .aria_size_of_set(row_count)
        .flex()
        .items_start()
        .gap_2()
        .w_full()
        .min_w_0()
        .child(
            div().flex_none().h(TASK_LINE).flex().items_center().child(
                Icon::new(task_status_icon(item.status))
                    .xsmall()
                    .text_color(task_row_color(item.status, colors)),
            ),
        )
        .child(task_text(item, is_current, colors).line_height(TASK_LINE))
        .into_any_element();
    for _ in 0..depth {
        row = div().pl_4().child(row).into_any_element();
    }
    row
}
