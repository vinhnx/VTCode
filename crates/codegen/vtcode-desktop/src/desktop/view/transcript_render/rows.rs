//! Tool-row rendering extracted from the transcript renderer.

use super::super::transcript_changes_card::change_counts_link;
use super::*;
use crate::desktop::transcript::RecordedScope;

impl DesktopView {
    pub(super) fn render_tool_item(
        &self,
        item: &TranscriptItem,
        tool_tail: Option<gpui_kit::SharedString>,
        command_scroll: Option<(ScrollHandle, FocusHandle)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let id = item.id.clone();
        let tail_id = item.id.clone();
        let status = if item.has_activity_status {
            item.text.lines().next().unwrap_or_default().to_string()
        } else {
            rust_i18n::t!("app.transcript.archived_output").to_string()
        };
        let state = ActivityState::from_status(&status);
        let title = title_in_state(&item.title, state, item.awaiting_approval).into_owned();
        let working = state == ActivityState::Running && !item.awaiting_approval;
        let status_text = Self::transcript_tool_status(item, state, &status);
        // Assistive text names the state that the row shows.
        let status = status_text.as_ref().map_or(status, ToString::to_string);
        // An empty search is an answer, not an error.
        let status_color = if item.is_empty_search() {
            themes::muted_text(&colors)
        } else {
            Self::activity_status_color(state, colors)
        };
        let status_label = status_text.map(|text| {
            div()
                .id(format!("tool-status-{}", item.id))
                .test_support()
                .flex_shrink_0()
                // Bound so backend strings ellipsize instead of pushing the
                // title and chevron out of the row.
                .max_w(px(320.))
                .truncate()
                .text_size(themes::layout::typography::ROW)
                .text_color(status_color)
                .child(text)
        });
        let edit_path = item.edit_path.as_ref().map(ToString::to_string);
        let details_label = || {
            rust_i18n::t!(
                "app.transcript.details_label",
                toggle = if item.expanded {
                    rust_i18n::t!("app.transcript.hide_details").to_string()
                } else {
                    rust_i18n::t!("app.transcript.show_details").to_string()
                },
                title = title.as_str(),
                status = status.as_str()
            )
            .to_string()
        };
        // A shell command keeps its output viewer; an edit leads to its diff.
        let recorded_change = item.command.is_none() && self.transcript.recorded_change(&item.id).is_some();
        let counts = item
            .edit_totals
            .filter(|_| recorded_change)
            .map(|totals| self.tool_change_counts(item, totals, cx));
        let header = if let Some(path) = edit_path {
            let name = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string();
            let toggle_id = item.id.clone();
            let chevron_id = item.id.clone();
            let item_id = item.id.clone();
            let scope = RecordedScope::Call(item.id.clone());
            div()
                .w_full()
                .flex()
                .items_center()
                .min_w_0()
                .child(
                    // The verb and the filename are separate targets. Each
                    // gives half of `gap::TITLE` as padding, so the pair reads
                    // with the same gap as a single-button tool title.
                    desktop_ghost_button(format!("tool-{}", item.id))
                        .accessibility_label(details_label())
                        .aria_expanded(item.expanded)
                        .small()
                        .pr(themes::layout::gap::COMPACT)
                        .text_color(themes::muted_text(&colors))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(themes::layout::gap::TITLE)
                                .child(Self::transcript_tool_lane(&item.id, working, colors))
                                .child(
                                    div()
                                        .id(format!("tool-title-verb-{}", item.id))
                                        .test_support()
                                        .child(split_tool_title_verb(&title).0.to_owned()),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.transcript.toggle_tool(&toggle_id);
                            cx.notify();
                        })),
                )
                .child(pane_link(
                    desktop_ghost_button(format!("tool-file-{item_id}"))
                        .accessibility_label(format!("{}: {path}", rust_i18n::t!("app.transcript.turn_view_changes")))
                        .small()
                        .text_color(themes::muted_text(&colors))
                        .min_w_0()
                        .px(themes::layout::gap::COMPACT)
                        .child(
                            div()
                                .id(format!("tool-title-rest-{}", item.id))
                                .test_support()
                                .relative()
                                .min_w_0()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(name)
                                .child(Self::filename_dotted_underline(themes::muted_text(&colors))),
                        ),
                    PaneTarget::Changes { scope, file: Some(path) },
                    self,
                    cx,
                ))
                .children(counts)
                .child(div().flex_1())
                .children(status_label)
                .child(
                    desktop_ghost_button(format!("tool-chevron-{item_id}"))
                        .accessibility_label(details_label())
                        .aria_expanded(item.expanded)
                        .small()
                        .text_color(themes::muted_text(&colors))
                        .child(
                            transcript_chevron_lane_with_glyph_id(
                                format!("tool-chevron-glyph-{item_id}"),
                                item.expanded,
                            )
                            .id(format!("tool-chevron-slot-{item_id}"))
                            .test_support(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.transcript.toggle_tool(&chevron_id);
                            cx.notify();
                        })),
                )
                .into_any_element()
        } else if let Some((counts, totals)) = counts.zip(item.edit_totals) {
            let suffix = Transcript::title_with_edit_stats("", totals.additions, totals.deletions);
            let toggle_id = item.id.clone();
            div()
                .w_full()
                .flex()
                .items_center()
                .min_w_0()
                .child(
                    desktop_ghost_button(format!("tool-{}", item.id))
                        .accessibility_label(details_label())
                        .tooltip(format!("{title} · {status}"))
                        .aria_expanded(item.expanded)
                        .small()
                        .min_w_0()
                        .pr(themes::layout::gap::COMPACT)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(themes::layout::gap::TITLE)
                                .min_w_0()
                                .child(Self::transcript_tool_lane(&item.id, working, colors))
                                .child(Self::transcript_tool_title(
                                    &item.id,
                                    title.strip_suffix(suffix.as_str()).unwrap_or(&title),
                                    Self::tool_row_title_color(state, colors),
                                    cx.theme().mono_font_family.clone(),
                                )),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.transcript.toggle_tool(&toggle_id);
                            cx.notify();
                        })),
                )
                .child(counts)
                .child(
                    // Takes the rest of the row, so all of it still toggles.
                    desktop_ghost_button(format!("tool-chevron-{}", item.id))
                        .accessibility_label(details_label())
                        .aria_expanded(item.expanded)
                        .small()
                        .flex_1()
                        .justify_end()
                        .text_color(themes::muted_text(&colors))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(themes::layout::gap::TITLE)
                                .children(status_label)
                                .child(
                                    transcript_chevron_lane_with_glyph_id(
                                        format!("tool-chevron-glyph-{}", item.id),
                                        item.expanded,
                                    )
                                    .id(format!("tool-chevron-slot-{}", item.id))
                                    .test_support(),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.transcript.toggle_tool(&id);
                            cx.notify();
                        })),
                )
                .into_any_element()
        } else {
            desktop_ghost_button(format!("tool-{}", item.id))
                .accessibility_label(details_label())
                .tooltip(format!("{title} · {status}"))
                .aria_expanded(item.expanded)
                // Small keeps the shared title spine: every transcript
                // disclosure row (tool, activity, notice, turn header) starts
                // its title at the same inset + icon slot + gap.
                .small()
                .w_full()
                .justify_start()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(themes::layout::gap::TITLE)
                        .min_w_0()
                        .w_full()
                        .child(Self::transcript_tool_lane(&item.id, working, colors))
                        .child(Self::transcript_tool_title(
                            &item.id,
                            &title,
                            Self::tool_row_title_color(state, colors),
                            cx.theme().mono_font_family.clone(),
                        ))
                        .children(status_label)
                        .child(
                            transcript_chevron_lane_with_glyph_id(
                                format!("tool-chevron-glyph-{}", item.id),
                                item.expanded,
                            )
                            .id(format!("tool-chevron-slot-{}", item.id))
                            .test_support()
                            .text_color(themes::muted_text(&colors)),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.transcript.toggle_tool(&id);
                    // The fetch notifies when it queues; this covers the
                    // tier-off and already-loaded paths too.
                    cx.notify();
                }))
                .into_any_element()
        };
        let header = if item.runs_in_foreground() && self.foreground_command_running() {
            let group: gpui_kit::SharedString = format!("tool-row-{}", item.id).into();
            div()
                .w_full()
                .flex()
                .items_center()
                .group(group.clone())
                .child(div().flex_1().min_w_0().child(header))
                .child(self.background_row_action(format!("tool-background-{}", item.id), group))
                .into_any_element()
        } else {
            header
        };
        let mut panel = div()
            .w_full()
            .max_w(px(self.content_width()))
            .flex()
            .flex_col()
            .gap(themes::layout::gap::COMPACT)
            .child(header);
        // Grouped rows nest under their shared header; single tool rows stay flush.
        panel = panel.when(item.activity_grouped, |panel| panel.pl_6());
        // Standalone tracker rows show the current snapshot inline. Grouped
        // tracker calls stay as compact chronology rows; the Tasks panel owns
        // the full snapshot for that activity group.
        if item.activity_category == Some(ToolCategory::Tracker)
            && !item.activity_grouped
            && let Some(block) = self.render_tracker_inline_block(item.id.as_str(), item.expanded, &colors)
        {
            panel = panel.child(div().id(format!("tracker-inline-{}", item.id)).test_support().child(block));
        }
        if item.expanded {
            let output = item.output.as_ref().cloned().unwrap_or_else(|| item.text.clone().into());
            let copy_output = output.clone();
            let copy_truncated = item.output_truncated;
            let has_command = item.command.is_some();
            let actions = div()
                .flex()
                .justify_end()
                .gap(themes::layout::gap::COMPACT)
                .when(item.shows_inline_tail() && !has_command, |row| {
                    let label = rust_i18n::t!(if item.output_expanded {
                        "app.transcript.hide_details"
                    } else {
                        "app.transcript.show_details"
                    })
                    .to_string();
                    row.child(
                        desktop_ghost_button(format!("tool-output-expand-{}", item.id))
                            .accessibility_label(label.clone())
                            .tooltip(label.clone())
                            .aria_expanded(item.output_expanded)
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.transcript.toggle_tool_output(&tail_id);
                                cx.notify();
                            }))
                            .child(label)
                            .child(transcript_chevron_lane(item.output_expanded)),
                    )
                })
                .child(
                    desktop_ghost_button(format!("copy-tool-output-{}", item.id))
                        .icon(IconName::Copy)
                        .accessibility_label(
                            rust_i18n::t!("app.transcript.copy_output_for", title = item.title.to_string()).to_string(),
                        )
                        .tooltip(if item.output_truncated {
                            rust_i18n::t!("app.inspector.copy_loaded_notice").to_string()
                        } else {
                            rust_i18n::t!("app.transcript.copy_full_output").to_string()
                        })
                        .xsmall()
                        .on_click(move |_, window, app| {
                            let full_output = crate::desktop::output_tail::output_with_truncation_notice(
                                &copy_output,
                                copy_truncated,
                            );
                            app.write_to_clipboard(gpui_kit::ClipboardItem::new_string(full_output.to_string()));
                            crate::desktop::notifications::copied_to_clipboard(window, app);
                        }),
                )
                .when_some(item.read_path.as_ref(), |row, path| {
                    row.child(pane_link(
                        desktop_ghost_button(format!("tool-open-file-{}", item.id))
                            .label("Open file")
                            .accessibility_label(format!("Open file: {path}"))
                            .xsmall(),
                        PaneTarget::File { path: path.to_string() },
                        self,
                        cx,
                    ))
                })
                .children(self.agent_links(item, cx))
                .map(|row| {
                    if recorded_change {
                        row.child(self.tool_changes_cta(item, cx))
                    } else if item.has_output() || item.has_archived_output() {
                        row.child(self.tool_output_cta(item, cx))
                    } else {
                        row
                    }
                })
                .when(has_command, |row| {
                    let id = item.id.clone();
                    let key = format!("row:{id}");
                    let mut handles = self.output_viewer_trigger_focus.borrow_mut();
                    if !handles.contains_key(&key)
                        && handles.len() >= super::super::super::transcript::MAX_TRANSCRIPT_ITEMS
                    {
                        let live_ids: HashSet<_> = self.transcript.items().map(|item| item.id.as_str()).collect();
                        handles.retain(|key, _| {
                            key == "inspector" || key.strip_prefix("row:").is_some_and(|id| live_ids.contains(id))
                        });
                    }
                    let focus = handles.entry(key).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone();
                    row.child(pane_link(
                        desktop_ghost_button(format!("tool-open-output-viewer-{id}"))
                            .label("Open output viewer")
                            .xsmall()
                            .track_focus(&focus),
                        PaneTarget::Output { row_id: id },
                        self,
                        cx,
                    ))
                });
            let mut actions = Some(actions);
            let details = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(themes::layout::gap::COMPACT)
                .when_some(item.command.as_ref(), |details, command| {
                    details.child(self.render_tool_command(item, command, cx))
                })
                .when(!has_command, |details| details.children(actions.take()))
                .when(item.shows_inline_tail() && has_command, |details| {
                    if let (Some(output), Some(scroll)) = (tool_tail.as_ref(), command_scroll.as_ref()) {
                        details.child(
                            div()
                                .border_t_1()
                                .border_color(themes::soft_edge_color(&colors))
                                .pt_1()
                                .child(self.render_command_output(item, output.clone(), scroll, cx)),
                        )
                    } else {
                        details
                    }
                })
                .when(item.shows_inline_tail() && !has_command, |details| {
                    let output_excerpt = crate::desktop::output_tail::output_with_truncation_notice(
                        &tool_tail.unwrap_or_else(|| crate::desktop::output_tail::compact_output_tail(&output)),
                        item.output_truncated,
                    );
                    details.child(
                        div()
                            .id(format!("tool-output-{}", item.id))
                            .role(gpui_kit::Role::Label)
                            .aria_label(output_excerpt.clone())
                            .test_support()
                            .when(!has_command, |tail| {
                                // Without a command there is no card: keep the
                                // standalone output text on the shared title
                                // spine (BODY_INSET + ROW_INSET = TITLE_SPINE).
                                tail.ml(themes::layout::padding::BODY_INSET)
                                    .px(themes::layout::padding::ROW_INSET)
                                    .py_2()
                                    .rounded_md()
                                    .bg(colors.secondary)
                            })
                            // Inside the card, match the command's inset so
                            // prompt, disclosure, and output share one spine.
                            .when(has_command, |tail| tail.pl_1())
                            .mt_1()
                            .when(item.output_expanded, |tail| {
                                // Wrapped code view with the shared height cap
                                // and vertical scrollbar for long output.
                                tail.child(div().id(format!("tool-output-expanded-{}", item.id)).test_support().child(
                                    render_code_preview(
                                        format!("tool-output-expanded-view-{}", item.id),
                                        "output.txt",
                                        output_excerpt.clone(),
                                        cx,
                                    ),
                                ))
                            })
                            .when(!item.output_expanded, |tail| {
                                tail.overflow_hidden()
                                    .overflow_x_scroll()
                                    .whitespace_nowrap()
                                    // Captured output recedes one step behind the
                                    // invoked command above it: the command
                                    // paints at full foreground through bash
                                    // highlighting, while this tail keeps the
                                    // muted tone so input and result do not
                                    // wash together on one quiet card.
                                    .text_color(themes::muted_text(&colors))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(cx.theme().mono_font_size)
                                    .child(render_output_text(&output_excerpt))
                            }),
                    )
                })
                .children(actions);
            // A shell invocation and its output share one quiet card: the
            // prompt, disclosure, and captured text read as a single object.
            if has_command {
                let card = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .rounded_lg()
                    .border_1()
                    .border_color(themes::soft_edge_color(&colors))
                    .bg(colors.popover)
                    .p_3()
                    .child(details);
                // The card starts on the title spine, like prose and the
                // cardless output below other tool titles.
                panel = panel.child(
                    div()
                        .w_full()
                        .pl(themes::layout::padding::TITLE_SPINE)
                        .child(div().id(format!("tool-command-card-{}", item.id)).test_support().child(card)),
                );
            } else {
                panel = panel.child(details);
            }
        }
        panel.into_any_element()
    }

    /// An edit's line counts, which open the edit in the Changes tab.
    fn tool_change_counts(&self, item: &TranscriptItem, totals: EditTotals, cx: &mut Context<Self>) -> Button {
        let muted = themes::muted_text(&cx.theme().colors);
        let text = Transcript::title_with_edit_stats("", totals.additions, totals.deletions);
        let counts = div()
            .relative()
            .text_size(themes::layout::typography::ROW)
            .text_color(muted)
            .font_family(cx.theme().mono_font_family.clone())
            .child(text.trim_start().to_owned())
            .child(Self::filename_dotted_underline(muted));
        change_counts_link(
            format!("tool-change-counts-{}", item.id),
            (totals.additions, totals.deletions),
            counts,
            RecordedScope::Call(item.id.clone()),
            self,
            cx,
        )
    }

    /// Opens an edit's diff, in the place where other tools offer their output.
    fn tool_changes_cta(&self, item: &TranscriptItem, cx: &mut Context<Self>) -> Button {
        let label = rust_i18n::t!("app.transcript.turn_view_changes").to_string();
        pane_link(
            desktop_ghost_button(format!("tool-view-changes-{}", item.id))
                .label(label.clone())
                .accessibility_label(format!("{label}: {}", item.title))
                .xsmall(),
            PaneTarget::Changes {
                scope: RecordedScope::Call(item.id.clone()),
                file: None,
            },
            self,
            cx,
        )
    }
}
