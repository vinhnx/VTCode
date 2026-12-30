use vtcode_commons::activity_summary::TESTS_FAILED;

use super::transcript_changes_card::{change_counts_link, nonzero_change_counts};
use super::*;
use crate::desktop::transcript::RecordedScope;
use std::rc::Rc;
use vtcode_exec_events::tracker::{TrackerItemState, TrackerItemStatus};

/// Content of one summary row, for a tool group or a finished turn.
struct ActivityCallout<'a> {
    /// Prefix of every element id in the row.
    kind: &'static str,
    id: &'a str,
    sentence: String,
    /// Fixed text after the sentence, such as the duration.
    note: Option<String>,
    live: bool,
    tests_failed: bool,
    /// Line counts and the edits they open.
    changes: Option<((u64, u64), RecordedScope)>,
    /// The row stands for a command that could move to the background.
    foreground_command: bool,
    expanded: bool,
}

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
    /// Finished turn: what it did, how long it took, and its line counts.
    /// The words come from `vtcode-commons` and stay English, like all new copy.
    pub(super) fn render_turn_work_header(
        &self,
        turn_id: &str,
        expanded: bool,
        work: Option<&TurnWorkSummary>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let elapsed = work.and_then(|work| work.elapsed.as_deref());
        let sentence = work.and_then(|work| work.facts.sentence());
        let (sentence, note) = match (work, sentence, elapsed) {
            (None, ..) => ("Activity".to_owned(), None),
            (_, Some(sentence), elapsed) => (sentence, elapsed.map(|elapsed| format!("· {elapsed}"))),
            (_, None, Some(elapsed)) => (format!("Completed in {elapsed}"), None),
            (_, None, None) => ("Completed".to_owned(), None),
        };
        let toggle_turn = turn_id.to_owned();
        self.render_activity_callout(
            ActivityCallout {
                kind: "turn-work",
                id: turn_id,
                sentence,
                note,
                live: work.is_some_and(|work| work.facts.live.is_working()),
                tests_failed: work.is_some_and(|work| work.facts.tests_failed),
                changes: work.and_then(|work| {
                    let answer = work.answer_id.as_ref()?;
                    Some((work.change_totals?, RecordedScope::Turn(answer.to_string())))
                }),
                foreground_command: false,
                expanded,
            },
            move |view| view.transcript.set_turn_group_expanded(&toggle_turn, !expanded),
            cx,
        )
    }

    pub(super) fn render_activity_group(
        &self,
        head: &TranscriptItem,
        digest: &ActivityDigest,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let toggle_id = head.id.clone();
        self.render_activity_callout(
            ActivityCallout {
                kind: "activity-group",
                id: &head.id,
                sentence: digest.facts.sentence().unwrap_or_else(|| "Activity".to_owned()),
                note: None,
                live: digest.facts.live.is_working(),
                tests_failed: digest.facts.tests_failed,
                changes: digest
                    .change_totals
                    .map(|totals| (totals, RecordedScope::Group(head.id.clone()))),
                // An opened group shows the row of the command itself.
                foreground_command: digest.foreground_command && !head.activity_expanded,
                expanded: head.activity_expanded,
            },
            move |view| view.transcript.toggle_activity_group(&toggle_id),
            cx,
        )
    }

    /// The one row that sums up activity: sentence, failed tests, line counts
    /// and chevron. Only the sentence truncates. The counts open their edits, so
    /// they stand between two toggles, and the rest of the row toggles.
    fn render_activity_callout(
        &self,
        callout: ActivityCallout<'_>,
        on_toggle: impl Fn(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let ActivityCallout { kind, id, expanded, .. } = callout;
        let mut label = format!(
            "{} {}",
            if expanded {
                rust_i18n::t!("app.transcript.collapse")
            } else {
                rust_i18n::t!("app.transcript.expand")
            },
            callout.sentence
        );
        if let Some(note) = callout.note.as_deref() {
            label.push(' ');
            label.push_str(note);
        }
        if callout.tests_failed {
            label.push_str(", ");
            label.push_str(TESTS_FAILED);
        }
        if let Some(((added, deleted), _)) = callout.changes {
            for (sign, count) in [('+', added), ('\u{2212}', deleted)] {
                if count > 0 {
                    label.push_str(&format!(" {sign}{count}"));
                }
            }
        }
        // The lane beside the toggle stays empty unless work is running, so
        // the text never moves when it ends.
        let lane = transcript_icon_slot(div().children(callout.live.then(|| {
            div()
                .id(format!("{kind}-running-indicator-{id}"))
                .test_support()
                .child(Spinner::new().xsmall().color(Self::transcript_tool_icon_color(colors)))
        })));
        let on_toggle = Rc::new(on_toggle);
        let chevron = transcript_chevron_lane(expanded)
            .id(format!("{kind}-chevron-{id}"))
            .test_support();
        let counts = callout.changes.and_then(|(totals, scope)| {
            let counts = nonzero_change_counts(totals.0, totals.1, &colors)?
                .id(format!("{kind}-change-counts-{id}"))
                .test_support();
            Some(change_counts_link(format!("{kind}-view-changes-{id}"), totals, counts, scope, self, cx))
        });
        let (chevron, trailing) = match counts {
            None => (Some(chevron), None),
            Some(counts) => {
                let on_toggle = Rc::clone(&on_toggle);
                let toggle = desktop_ghost_button(format!("{kind}-toggle-{id}"))
                    .accessibility_label(label.clone())
                    .aria_expanded(expanded)
                    .small()
                    .flex_1()
                    .justify_start()
                    .px(themes::layout::gap::COMPACT)
                    .text_color(themes::muted_text(&colors))
                    .child(div().w_full().flex().child(chevron))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        on_toggle(view);
                        cx.notify();
                    }));
                (None, Some((counts, toggle)))
            }
        };
        let has_counts = trailing.is_some();
        let background = callout.foreground_command && self.foreground_command_running();
        let row = div()
            .w_full()
            .flex()
            .items_center()
            .child(lane.mr(themes::layout::gap::TITLE))
            .child(
                desktop_ghost_button(format!("{kind}-{id}"))
                    .accessibility_label(label)
                    .toggled(expanded)
                    .small()
                    .min_w_0()
                    .map(|button| {
                        if has_counts {
                            button.pr(themes::layout::gap::COMPACT)
                        } else if background {
                            // The action follows the chevron.
                            button
                        } else {
                            button.flex_1()
                        }
                    })
                    .justify_start()
                    .text_color(themes::muted_text(&colors))
                    .child(
                        div()
                            .id(format!("{kind}-label-{id}"))
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(themes::layout::gap::TITLE)
                            .child(
                                div()
                                    .id(format!("{kind}-summary-label-{id}"))
                                    .test_support()
                                    .min_w_0()
                                    .truncate()
                                    .child(callout.sentence),
                            )
                            .when_some(callout.note, |row, note| row.child(div().flex_none().child(note)))
                            .when(callout.tests_failed, |row| {
                                row.child(
                                    div()
                                        .id(format!("{kind}-tests-failed-{id}"))
                                        .test_support()
                                        .flex_none()
                                        .text_color(colors.danger)
                                        .child(TESTS_FAILED),
                                )
                            })
                            .children(chevron),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        on_toggle(view);
                        cx.notify();
                    })),
            );
        let row = match trailing {
            Some((counts, toggle)) => row.child(counts).child(toggle),
            None => row,
        };
        if background {
            let group: gpui_kit::SharedString = format!("{kind}-row-{id}").into();
            let action = self.background_row_action(format!("{kind}-background-{id}"), group.clone());
            return row.group(group).child(action).into_any_element();
        }
        row.into_any_element()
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

    /// Leading lane of a tool row: a spinner while the call runs, else empty.
    pub(in super::super) fn transcript_tool_lane(
        row_id: &str,
        working: bool,
        colors: gpui_kit::component::theme::ThemeColor,
    ) -> impl IntoElement {
        transcript_icon_slot(
            div().when(working, |lane| lane.child(render_activity_spinner("tool-indicator", row_id, colors.primary))),
        )
        .id(format!("tool-lane-{row_id}"))
        .test_support()
    }

    /// Status text a tool row shows. A finished call needs none, and a live
    /// one says it with its verb and spinner.
    pub(in super::super) fn transcript_tool_status(
        item: &TranscriptItem,
        state: ActivityState,
        status: &str,
    ) -> Option<gpui_kit::SharedString> {
        match state {
            ActivityState::Completed => None,
            ActivityState::Running if item.awaiting_approval => Some("waiting for approval".into()),
            ActivityState::Running if title_in_state(&item.title, state, false) != item.title.as_str() => None,
            _ if item.is_empty_search() => Some("no matches".into()),
            _ => Some(status.to_owned().into()),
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
    task_text(item, is_current, colors).truncate().into_any_element()
}

/// The same description without the one-line limit, for a surface with room
/// to wrap it.
pub(super) fn task_text(
    item: &TrackerItemState,
    is_current: bool,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> gpui_kit::Div {
    div()
        .min_w_0()
        .flex_1()
        .text_sm()
        .text_color(task_row_color(item.status, colors))
        .when(item.status == TrackerItemStatus::Completed, |line| line.italic().line_through())
        .when(is_current, |line| line.font_semibold())
        .child(item.description.clone())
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
pub(super) fn task_row_color(
    status: TrackerItemStatus,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> gpui_kit::Hsla {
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
}
