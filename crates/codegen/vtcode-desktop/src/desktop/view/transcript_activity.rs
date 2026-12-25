use vtcode_commons::tool_headlines::strip_mcp_prefix;

use super::transcript_changes_card::change_counts;
use super::*;
use vtcode_exec_events::tracker::{TrackerItemState, TrackerItemStatus};

/// The dotted rule's centerline segment in window coordinates.
///
/// Pure geometry for the canvas prepaint phase: the stroke runs from the
/// resolved left edge to `right()` at a half-pixel y offset for 1 px
/// alignment. Kept separate from [`dotted_rule_path`] so the coordinates
/// stay testable now that `gpui::Path` is opaque (0.3.14 removed the
/// generic `Path<P>` tessellated-vertex API and its public `bounds`).
fn dotted_rule_segment(bounds: gpui_kit::Bounds<Pixels>) -> (gpui_kit::Point<Pixels>, gpui_kit::Point<Pixels>) {
    let y = bounds.origin.y + px(0.5);
    (point(bounds.origin.x, y), point(bounds.right(), y))
}

/// Prepare the dotted rule's geometry from resolved frame bounds.
///
/// Called by the canvas prepaint phase; the resulting path is passed to paint
/// unchanged. A single dashed stroke replaces the old loop of up to 1024
/// filled quads built during paint, and does not truncate rows wider than
/// 3072 px. The half-pixel offset keeps the 1 px stroke pixel-aligned.
/// Collapsed bounds build an empty path that paints nothing; a failed
/// build degrades the same way instead of panicking inside prepaint.
fn dotted_rule_path(bounds: gpui_kit::Bounds<Pixels>) -> Option<gpui_kit::Path> {
    let mut builder = gpui_kit::PathBuilder::stroke(px(1.0)).dash_array(&[px(1.0), px(2.0)]);
    let (start, end) = dotted_rule_segment(bounds);
    builder.move_to(start);
    builder.line_to(end);
    builder.build().ok()
}

impl DesktopView {
    /// Bounded tail for an expanded transcript tool row, memoized per
    /// transcript revision so chatty outputs are not rescanned every frame.
    /// The row predicate owns the inline-vs-Output-tab split so projection
    /// and render can never disagree.
    pub(super) fn expanded_tool_tail(&mut self, index: usize) -> Option<gpui_kit::SharedString> {
        let item = self.transcript.get(index)?;
        if !(item.is_tool() && item.expanded) || !item.shows_inline_tail() {
            return None;
        }
        let revision = self.transcript.revision();
        // Cache hit first: the memoized tail is current-revision, so the
        // row renders without cloning the full output text every frame.
        if let Some(tail) = cached_tool_tail(&self.tool_tail_cache, &item.id, revision) {
            return Some(tail);
        }
        let output = item.output.as_ref().cloned().unwrap_or_else(|| item.text.clone().into());
        let id = item.id.clone();
        let command = item.command.is_some();
        Some(resolve_tool_tail(&id, &output, revision, command, &mut self.tool_tail_cache))
    }

    /// A small, theme-colored dotted rule under an actionable filename.
    pub(super) fn filename_dotted_underline(color: gpui_kit::Hsla) -> impl IntoElement {
        gpui_kit::canvas(
            |bounds, _, _| dotted_rule_path(bounds),
            move |_, path, window, _| {
                if let Some(path) = path {
                    window.paint_path(path, color);
                }
            },
        )
        .absolute()
        .bottom_0()
        .left_0()
        .w_full()
        .h(px(1.0))
    }
    /// Collapsed turn work log: one muted `Completed N steps in Mm Ss` row with
    /// shared `+added / −deleted` counts, the disclosure chevron, and a
    /// keyboard-reachable entry point into Changes. The phrase stays an English
    /// literal per the crate rule (new copy is untranslated until every locale
    /// follows); the duration and action reuse existing locale keys.
    pub(super) fn render_turn_work_header(
        &self,
        turn_id: &str,
        expanded: bool,
        work: Option<&TurnWorkSummary>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let toggle_id = format!("turn-work-{turn_id}");
        let label_id = format!("turn-work-label-{turn_id}");
        let summary_id = format!("turn-work-summary-label-{turn_id}");
        let counts_id = format!("turn-work-change-counts-{turn_id}");
        let (label, counts_label) = match work {
            Some(work) => {
                let noun = if work.steps == 1 { "step" } else { "steps" };
                let label = match work.elapsed.as_deref() {
                    Some(elapsed) => format!("Completed {} {noun} in {}", work.steps, elapsed),
                    None => format!("Completed {} {noun}", work.steps),
                };
                (
                    label,
                    work.change_totals
                        .map(|(added, deleted)| format!(" +{added} \u{2212}{deleted}")),
                )
            }
            None => ("Activity".to_string(), None),
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(themes::layout::gap::TITLE)
            .child(transcript_icon_slot(div()))
            .child(
                desktop_ghost_button(toggle_id)
                    .accessibility_label(format!(
                        "{} {label}{}",
                        if expanded {
                            rust_i18n::t!("app.transcript.collapse")
                        } else {
                            rust_i18n::t!("app.transcript.expand")
                        },
                        counts_label.unwrap_or_default()
                    ))
                    .toggled(expanded)
                    .child(
                        div()
                            .id(label_id)
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().id(summary_id).test_support().min_w_0().truncate().child(label.clone()))
                            .when_some(work.and_then(|work| work.change_totals), |row, (added, deleted)| {
                                row.child(
                                    div()
                                        .id(counts_id)
                                        .test_support()
                                        .flex_shrink_0()
                                        .child(change_counts(added, deleted, &colors)),
                                )
                            })
                            .child(transcript_chevron_lane(expanded)),
                    )
                    .small()
                    .flex_1()
                    .min_w_0()
                    .justify_start()
                    .text_color(themes::muted_text(&colors))
                    .on_click(cx.listener({
                        let turn_id = turn_id.to_string();
                        move |view, _, _, cx| {
                            view.transcript.set_turn_group_expanded(&turn_id, !expanded);
                            cx.notify();
                        }
                    })),
            )
            .into_any_element()
    }

    pub(super) fn render_activity_group(&self, range: std::ops::Range<usize>, cx: &mut Context<Self>) -> AnyElement {
        let Some(head) = self.transcript.get(range.start) else {
            return div().into_any_element();
        };
        let id = head.id.clone();
        let summary = head.activity_group_summary;
        let failed = summary.failed;
        let running = summary.running;
        let colors = cx.theme().colors;
        let mut counts = ToolCategoryCounts::default();
        for index in range.clone() {
            if let Some(item) = self.transcript.get(index)
                && let Some(category) = item.activity_category
            {
                counts.add(category);
            }
        }
        let mut label = describe_activity_verbs(&counts)
            .unwrap_or_else(|| rust_i18n::t!("app.transcript.activity_total", total = summary.total).to_string());
        if running > 0 {
            label.push_str(display::MIDDOT);
            label.push_str(rust_i18n::t!("app.transcript.activity_running", count = running).as_ref());
        }
        if failed > 0 {
            label.push_str(display::MIDDOT);
            label.push_str(rust_i18n::t!("app.transcript.activity_failed", count = failed).as_ref());
        }
        let toggle = desktop_ghost_button(format!("activity-group-{}", head.id))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_start()
                    .gap(themes::layout::gap::TITLE)
                    .child(
                        div()
                            .id(format!("activity-group-label-{}", head.id))
                            .test_support()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(label.clone()),
                    )
                    .child(transcript_chevron_lane(head.activity_expanded)),
            )
            .accessibility_label(format!(
                "{} {label}",
                if head.activity_expanded {
                    rust_i18n::t!("app.transcript.collapse")
                } else {
                    rust_i18n::t!("app.transcript.expand")
                }
            ))
            .toggled(head.activity_expanded)
            .small()
            .flex_1()
            .min_w_0()
            .justify_start()
            .text_color(themes::muted_text(&colors))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.transcript.toggle_activity_group(&id);
                cx.notify();
            }));
        // The leading slot sits beside the toggle, never inside it: the
        // toggle keeps the flexible width and truncates first on narrow rows,
        // while the slot holds running status or, when idle, a static activity
        // marker. Status wins over the marker: a running group always shows
        // its spinner.
        let leading = if running > 0 {
            transcript_icon_slot(
                div()
                    .id(format!("activity-group-running-indicator-{}", head.id))
                    .test_support()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Spinner::new().xsmall().color(Self::transcript_tool_icon_color(colors))),
            )
            .into_any_element()
        } else {
            transcript_icon_slot(
                div()
                    .id(format!("activity-group-glyph-{}", head.id))
                    .test_support()
                    .child(Icon::new(IconName::Activity).xsmall()),
            )
            .into_any_element()
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(themes::layout::gap::TITLE)
            .child(leading)
            .child(toggle)
            .into_any_element()
    }

    /// Jump button beside an expanded tool row's copy action that opens that
    /// exact capture in the output viewer. Same affordance as the palette's
    /// per-row output action; callers gate on captured or archived output so
    /// the CTA never lands on an unrelated fallback.
    pub(super) fn tool_output_cta(&self, item: &TranscriptItem, cx: &mut Context<Self>) -> impl IntoElement {
        let output_title = item.title.to_string();
        let button = desktop_ghost_button(format!("tool-open-output-{}", item.id))
            .icon(IconName::Terminal)
            .xsmall()
            .when(item.command.is_some(), |button| button.label("View output"))
            .accessibility_label(
                rust_i18n::t!("app.inspector.view_output_for", title = output_title.as_str()).to_string(),
            )
            .tooltip(rust_i18n::t!("app.inspector.view_captured_output").to_string());
        pane_link(button, PaneTarget::Output { row_id: item.id.clone() }, self, cx)
    }

    /// Tool-kind icon for a transcript callout, Codex-style: what ran, not
    /// whether it worked (book for reads, folder for listings, terminal for
    /// runs, magnifier for searches, pencil for edits, checklist for tracker
    /// updates). Icons follow the projected category; only tools whose icon
    /// differs from their category default are named (listings show a folder,
    /// PTY session tools show terminal work). Unknown names — including
    /// future tools — and nameless rows resolve by category, then to the
    /// neutral activity glyph, so a registry addition can never break the
    /// icon.
    pub(super) fn transcript_tool_kind_icon(tool_name: Option<&str>, category: Option<ToolCategory>) -> IconName {
        if let Some(name) = tool_name {
            match strip_mcp_prefix(name) {
                "list_files" => return IconName::Folder,
                "read_pty_session" | "send_pty_input" | "write_stdin" => return IconName::Terminal,
                _ => {}
            }
        }
        match category {
            Some(ToolCategory::Read) => IconName::BookOpen,
            Some(ToolCategory::Edit) => IconName::Pencil,
            Some(ToolCategory::Run) => IconName::Terminal,
            Some(ToolCategory::Search) => IconName::Search,
            Some(ToolCategory::Tracker) => IconName::ListChecks,
            Some(ToolCategory::Other) | None => IconName::Activity,
        }
    }

    /// Verb-first tool title callout, Codex-style: the action verb in the UI
    /// font, the command/object in mono, both dim. The verb never truncates;
    /// the remainder ellipsizes like the old single-span title. Single-word
    /// titles keep the flat shape. The accessible name stays on the owning
    /// button (full title plus status), so these spans carry test ids only.
    pub(super) fn transcript_tool_title(
        item_id: &str,
        title: &str,
        title_color: gpui_kit::Hsla,
        mono_family: gpui_kit::SharedString,
    ) -> AnyElement {
        let (verb, rest) = split_tool_title_verb(title);
        let title_row = div()
            .id(format!("tool-title-{item_id}"))
            .test_support()
            .min_w_0()
            .flex_1()
            .text_color(title_color);
        if rest.is_empty() {
            title_row.truncate().child(verb.to_string()).into_any_element()
        } else {
            title_row
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id(format!("tool-title-verb-{item_id}"))
                        .test_support()
                        .flex_shrink_0()
                        .child(verb.to_string()),
                )
                .child(
                    div()
                        .id(format!("tool-title-rest-{item_id}"))
                        .test_support()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .font_family(mono_family)
                        .child(rest.to_string()),
                )
                .into_any_element()
        }
    }
}

impl DesktopView {
    pub(in super::super) fn transcript_tool_icon_color(
        colors: gpui_kit::component::theme::ThemeColor,
    ) -> gpui_kit::Hsla {
        themes::muted_text(&colors)
    }

    pub(in super::super) fn activity_status_color(
        state: ActivityState,
        colors: gpui_kit::component::theme::ThemeColor,
    ) -> gpui_kit::Hsla {
        match state {
            ActivityState::Running => colors.primary,
            ActivityState::Failed => colors.danger,
            ActivityState::Interrupted => colors.warning,
            // Success is the expected outcome, so it stays quiet and leaves
            // color to the rows that need attention. Subdued rows still carry
            // small text, so they use the brighter secondary ramp instead of
            // the caption-grade muted floor.
            ActivityState::Completed | ActivityState::Other => themes::muted_text(&colors),
        }
    }

    pub(in super::super) fn tool_row_title_color(
        _state: ActivityState,
        colors: gpui_kit::component::theme::ThemeColor,
    ) -> gpui_kit::Hsla {
        themes::muted_text(&colors)
    }

    pub(in super::super) fn render_transcript_tool_indicator(
        id_prefix: &str,
        row_id: &str,
        state: ActivityState,
        color: gpui_kit::Hsla,
        kind: IconName,
    ) -> AnyElement {
        if state == ActivityState::Running {
            render_activity_spinner(id_prefix, row_id, color)
        } else {
            let icon = match state {
                ActivityState::Failed | ActivityState::Interrupted => IconName::X,
                ActivityState::Running | ActivityState::Completed | ActivityState::Other => kind,
            };
            div()
                .id(format!("tool-kind-glyph-{row_id}"))
                .test_support()
                .child(Icon::new(icon).xsmall().text_color(color))
                .into_any_element()
        }
    }

    pub(in super::super) fn render_tracker_inline_block(
        &self,
        row_id: &str,
        expanded: bool,
        colors: &gpui_kit::component::theme::ThemeColor,
    ) -> Option<AnyElement> {
        let snapshot = self.tracker_snapshot.as_ref()?;
        if snapshot.items.is_empty() {
            return None;
        }
        let title = vtcode_commons::tracker_title::resolve_tracker_title(
            Some(snapshot.title.as_str()),
            snapshot.items.first().map(|item| item.description.as_str()),
            "Tasks",
        );
        let header = format!("{} {}/{}", title, snapshot.completed, snapshot.total);
        let current = tracker_current_index(&snapshot.items);
        // Indent to the owning row's title spine (button inset + icon slot +
        // gap), so the checklist reads as that row's detail instead of
        // starting left of its title.
        let mut block = div()
            .flex()
            .flex_col()
            .gap_1()
            .pl(themes::layout::padding::TITLE_SPINE)
            .pr(themes::layout::padding::ROW_INSET)
            .child(
                div()
                    .text_size(themes::layout::typography::ROW)
                    .font_medium()
                    .text_color(colors.muted_foreground)
                    .child(header),
            );
        if expanded {
            let shown = snapshot.items.len().min(TRACKER_INLINE_MAX_ROWS);
            block = block.children(snapshot.items.iter().take(shown).enumerate().map(|(index, item)| {
                div()
                    // The task's canonical path, the same identity the
                    // virtualized `task-row-*` uses. The snapshot can change
                    // as tasks advance, so the slot index is not an identity.
                    .id(format!("tracker-inline-{row_id}-row-{}", item.index_path))
                    .test_support()
                    .child(render_task_line(item, Some(index) == current, colors))
            }));
            if snapshot.items.len() > shown {
                block = block.child(
                    div()
                        .id(format!("tracker-inline-{row_id}-overflow"))
                        .test_support()
                        .text_xs()
                        .text_color(colors.muted_foreground)
                        .child(format!("… {} more", snapshot.items.len() - shown)),
                );
            }
        } else if let Some(index) = current
            && let Some(item) = snapshot.items.get(index)
        {
            block = block.child(render_task_line(item, true, colors));
        }
        Some(block.into_any_element())
    }
}

impl DesktopView {
    pub(super) fn select_activity_output(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let row_id = self
            .restored_history
            .restored_activity
            .iter()
            .chain(self.transcript.items())
            .find(|row| row.id == id || row.output_item_id.as_deref() == Some(id.as_str()))
            .map(|row| row.id.clone())
            .unwrap_or(id);
        self.open_output_viewer_for(row_id, window, cx);
    }
}

pub(super) const TRACKER_INLINE_MAX_ROWS: usize = 30;

pub(super) fn tracker_current_index(items: &[TrackerItemState]) -> Option<usize> {
    // One pass over the index paths collects every ancestor prefix, so each
    // leaf test is O(1) instead of rescanning all items per candidate status.
    // A grandchild makes *both* its parent and its grandparent non-leaves.
    let parents: HashSet<&str> = items
        .iter()
        .flat_map(|item| {
            let path = item.index_path.as_str();
            path.char_indices()
                .filter(|(_, ch)| *ch == '.')
                .filter_map(move |(ix, _)| path.get(..ix))
        })
        .collect();
    for want_leaf in [true, false] {
        for status in [
            TrackerItemStatus::InProgress,
            TrackerItemStatus::Pending,
            TrackerItemStatus::Blocked,
        ] {
            if let Some((index, _)) = items
                .iter()
                .enumerate()
                .find(|(_, item)| item.status == status && (!want_leaf || !parents.contains(item.index_path.as_str())))
            {
                return Some(index);
            }
        }
    }
    None
}

/// Styled task description line shared by the panel rows and the inline
/// transcript block. Completed rows read dim italic struck-through; the
/// current row reads semibold primary; other rows read by status color.
pub(super) fn render_task_line(
    item: &TrackerItemState,
    is_current: bool,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> AnyElement {
    div()
        .min_w_0()
        .flex_1()
        .truncate()
        .text_sm()
        .text_color(task_row_color(item.status, colors))
        .when(item.status == TrackerItemStatus::Completed, |line| line.italic().line_through())
        .when(is_current, |line| line.font_semibold())
        .child(item.description.clone())
        .into_any_element()
}

fn render_activity_spinner(id_prefix: &str, row_id: &str, color: gpui_kit::Hsla) -> AnyElement {
    div()
        .id(format!("{id_prefix}-{row_id}-spinner"))
        .test_support()
        .flex()
        .items_center()
        .justify_center()
        .child(Spinner::new().xsmall().color(color))
        .into_any_element()
}

/// Status text color for one task row, mirroring the CLI tracker block:
/// completed reads dim, in-progress reads primary (the current row adds
/// semibold plus the marker), blocked reads warning, pending reads default.
fn task_row_color(status: TrackerItemStatus, colors: &gpui_kit::component::theme::ThemeColor) -> gpui_kit::Hsla {
    match status {
        TrackerItemStatus::Completed => colors.muted_foreground,
        TrackerItemStatus::Blocked => colors.warning,
        TrackerItemStatus::InProgress => colors.primary,
        TrackerItemStatus::Pending | TrackerItemStatus::Unknown => colors.foreground,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotted_rule_prepaint_builds_a_full_width_half_pixel_path() {
        let wide = gpui_kit::Bounds {
            origin: point(px(10.), px(20.)),
            size: size(px(4000.), px(1.)),
        };
        let (start, end) = dotted_rule_segment(wide);
        assert!(
            (end.x - start.x) >= px(3998.),
            "the rule follows the full resolved width, with no 1024-dot cap: {start:?} -> {end:?}",
        );
        assert!(
            (px(20.4)..=px(20.6)).contains(&start.y),
            "the 1 px stroke stays pixel-aligned on the half pixel: {start:?} -> {end:?}",
        );
        assert!(dotted_rule_path(wide).is_some(), "the dashed rule must build from resolved bounds",);
        // A non-zero origin pins the canvas path to window coordinates: the
        // stroke starts at the resolved left edge and ends at `right()`, with
        // no origin applied a second time during paint.
        let short = gpui_kit::Bounds {
            origin: point(px(13.), px(7.)),
            size: size(px(30.), px(1.)),
        };
        let (short_start, short_end) = dotted_rule_segment(short);
        assert!(
            (px(12.9)..=px(13.1)).contains(&short_start.x),
            "the stroke starts at the resolved window-space left edge: {short_start:?} -> {short_end:?}",
        );
        // The segment ends exactly at the resolved right edge; the dashed
        // paint may end on its last dash inside that edge (upstream's call).
        assert!(
            short_end.x == short.right() && short_end.x > px(38.),
            "the stroke stays within the resolved window-space bounds: {short_start:?} -> {short_end:?}",
        );
        assert!(
            (px(7.4)..=px(7.6)).contains(&short_start.y),
            "the half-pixel stroke stays on the resolved row: {short_start:?} -> {short_end:?}",
        );
        assert!(dotted_rule_path(short).is_some(), "short rule must build from resolved bounds",);
    }

    #[test]
    fn dotted_rule_degenerate_bounds_never_tessellate_a_wide_rule() {
        // A path is built in prepaint from resolved bounds, which can collapse
        // to zero width before layout settles. Asymmetric boundary widths:
        // zero width builds an empty path and a sub-pixel width a real
        // narrow path; neither may become a stray wide rule.
        for size in [size(px(0.), px(1.)), size(px(0.5), px(1.))] {
            let bounds = gpui_kit::Bounds { origin: point(px(13.), px(7.)), size };
            let (start, end) = dotted_rule_segment(bounds);
            assert!((end.x - start.x) <= px(1.), "a collapsed rule must not become a wide shape: {start:?} -> {end:?}",);
            assert!(dotted_rule_path(bounds).is_some(), "a narrow rule still builds",);
        }
    }

    #[test]
    fn kind_icons_name_the_tool_not_the_outcome() {
        use ToolCategory as Category;
        let icon = DesktopView::transcript_tool_kind_icon;
        // One arm per tool family, each with an MCP-wrapped twin proving the
        // prefix strip: the twin must icon identically to the bare name.
        for (name, category, expected) in [
            ("read_file", Some(Category::Read), IconName::BookOpen),
            ("mcp__fs__read_file", Some(Category::Read), IconName::BookOpen),
            ("list_files", Some(Category::Read), IconName::Folder),
            ("mcp__fs__list_files", Some(Category::Read), IconName::Folder),
            ("web_fetch", Some(Category::Read), IconName::BookOpen),
            ("get_errors", Some(Category::Read), IconName::BookOpen),
            ("edit_file", Some(Category::Edit), IconName::Pencil),
            ("mcp__fs__edit_file", Some(Category::Edit), IconName::Pencil),
            ("apply_patch", Some(Category::Edit), IconName::Pencil),
            ("exec_command", Some(Category::Run), IconName::Terminal),
            ("mcp__sh__exec_command", Some(Category::Run), IconName::Terminal),
            ("shell", Some(Category::Run), IconName::Terminal),
            ("run_pty_cmd", Some(Category::Run), IconName::Terminal),
            ("create_pty_session", Some(Category::Run), IconName::Terminal),
            ("code_search", Some(Category::Search), IconName::Search),
            ("grep_file", Some(Category::Search), IconName::Search),
            ("task_tracker", Some(Category::Tracker), IconName::ListChecks),
        ] {
            assert_eq!(icon(Some(name), category), expected, "{name} icons by name");
        }
        // Asymmetric: PTY session tools icon as terminal work even though
        // `read_pty_session` categorizes as a read.
        assert_eq!(icon(Some("read_pty_session"), Some(Category::Read)), IconName::Terminal);
        assert_eq!(icon(Some("send_pty_input"), Some(Category::Other)), IconName::Terminal);
        assert_eq!(icon(Some("write_stdin"), Some(Category::Other)), IconName::Terminal);
        // Unknown names — including future tools — fall back to the
        // projected category, never to a broken or missing icon.
        assert_eq!(icon(Some("DiagramCommand"), Some(Category::Edit)), IconName::Pencil);
        assert_eq!(icon(Some("diagram_render"), Some(Category::Run)), IconName::Terminal);
        assert_eq!(icon(Some("whatever"), Some(Category::Other)), IconName::Activity);
        // Unified tools carry no name arm: the action-aware projected
        // category decides, so a read icons as a book and a run as terminal.
        assert_eq!(icon(Some("file_operation_internal"), Some(Category::Read)), IconName::BookOpen);
        assert_eq!(icon(Some("file_operation_internal"), Some(Category::Edit)), IconName::Pencil);
        assert_eq!(icon(Some("command_session_internal"), Some(Category::Run)), IconName::Terminal);
        // Asymmetric: exceptions are name-driven and need no category, while
        // ordinary names without a category stay neutral.
        assert_eq!(icon(Some("list_files"), None), IconName::Folder);
        assert_eq!(icon(Some("read_pty_session"), None), IconName::Terminal);
        assert_eq!(icon(Some("read_file"), None), IconName::Activity);
        assert_eq!(icon(Some("exec_command"), None), IconName::Activity);
        // Nameless rows (executions, outputs) icon purely by category.
        for (category, expected) in [
            (Some(Category::Read), IconName::BookOpen),
            (Some(Category::Edit), IconName::Pencil),
            (Some(Category::Run), IconName::Terminal),
            (Some(Category::Search), IconName::Search),
            (Some(Category::Tracker), IconName::ListChecks),
            (Some(Category::Other), IconName::Activity),
            (None, IconName::Activity),
        ] {
            assert_eq!(icon(None, category), expected, "{category:?} icons by category");
        }
    }
}
