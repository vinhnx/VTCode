//! Changes tab: the agent's recorded edits, or a read-only Git review of the
//! working tree. State lives in [`recorded_changes`] and [`workspace_review`].

use super::*;
use crate::desktop::transcript::RecordedScope;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::diff::{Diff, DiffMode, DiffState};
use gpui_kit::component::input::Input;
use gpui_kit::{ClipboardItem, SharedString};
use recorded_changes::RecordedChanges;
use review_screen_state::review_files;
use workspace_review::WorkspaceReviewState;

fn review_message(
    id: &'static str,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    icon: IconName,
) -> AnyElement {
    let title = title.into();
    let description = description.into();
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label(title.clone())
        .aria_description(description.clone())
        .flex_1()
        .min_h_0()
        .child(empty_state(title, description, icon))
        .into_any_element()
}

impl DesktopView {
    pub(super) fn render_changes_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let content = match (&self.review_screen.recorded, &self.review_screen.workspace_review) {
            (Some(recorded), _) => self.render_recorded_changes(recorded, cx),
            (None, Some(review)) => self.render_review(review, cx),
            (None, None) => review_message(
                "workspace-review-waiting",
                rust_i18n::t!("app.side_pane.review_waiting").to_string(),
                rust_i18n::t!("app.side_pane.review_waiting_hint").to_string(),
                IconName::GitCompare,
            ),
        };
        div()
            .id("diff-review-panel")
            .test_support()
            .track_focus(&self.review_screen.review_focus)
            .role(gpui_kit::Role::Group)
            .aria_label(if self.review_screen.recorded.is_some() {
                rust_i18n::t!("app.side_pane.source_edits").to_string()
            } else {
                rust_i18n::t!("app.workspace_review.title").to_string()
            })
            .key_context(key_context::DIFF_REVIEW)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|view, _: &NextReviewChange, _, cx| view.navigate_review_change(true, cx)))
            .on_action(cx.listener(|view, _: &PreviousReviewChange, _, cx| view.navigate_review_change(false, cx)))
            .on_action(cx.listener(|view, _: &NextReviewFile, _, cx| view.navigate_workspace_review_file(true, cx)))
            .on_action(
                cx.listener(|view, _: &PreviousReviewFile, _, cx| view.navigate_workspace_review_file(false, cx)),
            )
            .child(self.render_changes_source(cx))
            .child(content)
            .into_any_element()
    }

    /// Which changes the tab shows: what the agent edited, or what Git sees.
    fn render_changes_source(&self, cx: &mut Context<Self>) -> AnyElement {
        let labels = [
            rust_i18n::t!("app.side_pane.source_edits").to_string(),
            rust_i18n::t!("app.side_pane.source_tree").to_string(),
        ];
        let selected = usize::from(self.review_screen.recorded.is_none());
        let label = format!("{}: {}", SidePaneTab::Changes.label(), labels.get(selected).map_or("", String::as_str));
        let key_view = cx.entity().downgrade();
        div()
            .flex()
            .px_4()
            .pt_2()
            .child(segmented_choice_wrapper(
                "changes-source",
                &self.review_screen.source_focus,
                selected,
                labels.len(),
                move |next, _, cx| {
                    let _updated = key_view.update(cx, |view, cx| {
                        if next != selected {
                            view.select_changes_source(next == 0, cx);
                        }
                    });
                },
                cx.theme().colors.ring,
                label.into(),
                desktop_segmented_tab_bar("changes-source-bar", cx)
                    .selected_index(selected)
                    .on_click(cx.listener(|view, index: &usize, _, cx| view.select_changes_source(*index == 0, cx)))
                    .children(labels.map(|label| Tab::new().aria_label(label.clone()).label(label))),
            ))
            .into_any_element()
    }

    fn render_recorded_changes(&self, recorded: &RecordedChanges, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let partial = recorded.partial || self.restored_history.restored_review_history_incomplete;
        let Some(viewer) = &recorded.viewer else {
            let description = if partial {
                rust_i18n::t!("app.side_pane.edits_without_preview").to_string()
            } else {
                rust_i18n::t!("app.side_pane.empty_edits_description").to_string()
            };
            return review_message(
                "recorded-changes-empty",
                rust_i18n::t!("app.side_pane.empty_edits_title").to_string(),
                description,
                IconName::GitCompare,
            );
        };
        let mut note = match recorded.scope {
            RecordedScope::Conversation => rust_i18n::t!("app.side_pane.edits_note_conversation"),
            RecordedScope::Turn(_) => rust_i18n::t!("app.side_pane.edits_note_turn"),
            RecordedScope::Request(_) => rust_i18n::t!("app.side_pane.edits_note_request"),
            RecordedScope::Call(_) => rust_i18n::t!("app.side_pane.edits_note_call"),
        }
        .to_string();
        if partial {
            note = format!("{note} {}", rust_i18n::t!("app.side_pane.edits_partial"));
        }
        div()
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(
                review_controls_row()
                    .when(recorded.stale, |row| {
                        row.child(
                            desktop_secondary_button("refresh-recorded-changes")
                                .label(rust_i18n::t!("app.workspace_review.refresh").to_string())
                                .small()
                                .on_click(cx.listener(|view, _, _, cx| view.refresh_changes(cx))),
                        )
                    })
                    .children(self.render_review_summary(cx))
                    .children(recorded.stale.then(|| render_stale_note(&colors)))
                    .child(div().flex_1())
                    .children(self.render_diff_actions(self.preferences.diff_mode(), cx)),
            )
            .children(self.render_review_files(cx))
            .child(pane_divider("workspace-review-divider", false, &colors))
            .child(
                div()
                    .id("recorded-changes-note")
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(note.clone())
                    .px_4()
                    .py_2()
                    .text_xs()
                    .text_color(themes::muted_text(&colors))
                    .child(note),
            )
            .child(self.render_review_diff(viewer, cx))
            .into_any_element()
    }

    fn render_review(&self, review: &WorkspaceReviewState, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        div()
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(self.render_review_controls(review, cx))
            // Before the first snapshot the options are the task; afterwards
            // the diff is, so they fold away.
            .when(review.snapshot.is_none() || review.options_open, |body| {
                body.child(render_review_options(review, cx))
            })
            .children(self.render_review_files(cx))
            .child(pane_divider("workspace-review-divider", false, &colors))
            .when_some(review.error.as_ref().filter(|_| review.snapshot.is_some()), |body, error| {
                body.child(warning_alert(
                    "workspace-review-refresh-warning",
                    rust_i18n::t!("app.workspace_review.refresh_failed", error = error).to_string(),
                    &colors,
                ))
            })
            .child(self.render_review_body(review, cx))
            .into_any_element()
    }

    fn render_review_controls(&self, review: &WorkspaceReviewState, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let refresh_label = if review.pending {
            rust_i18n::t!("app.workspace_review.refreshing").to_string()
        } else if review.snapshot.is_none() {
            rust_i18n::t!("app.workspace_review.load_changes").to_string()
        } else {
            rust_i18n::t!("app.workspace_review.refresh").to_string()
        };
        let options_label = rust_i18n::t!("app.side_pane.review_options").to_string();
        review_controls_row()
            .child(
                desktop_secondary_button("refresh-workspace-review")
                    .tooltip_with_action(
                        rust_i18n::t!("app.workspace_review.refresh_tooltip").to_string(),
                        &RefreshWorkspace,
                        Some(key_context::DESKTOP),
                    )
                    .label(refresh_label)
                    .small()
                    .desktop_disabled(review.pending)
                    .dispatches_desktop_action(RefreshWorkspace, self.focus_handle.clone()),
            )
            .children(self.render_review_summary(cx))
            .children((review.stale && !review.pending).then(|| render_stale_note(&colors)))
            .child(div().flex_1())
            .children(self.render_diff_actions(review.mode, cx))
            // Always unfolded before the first snapshot, so nothing to toggle.
            .when(review.snapshot.is_some(), |row| {
                row.child(
                    desktop_ghost_button("workspace-review-options")
                        .icon(IconName::SlidersHorizontal)
                        .small()
                        .desktop_selected(review.options_open, &colors)
                        .accessibility_label(options_label.clone())
                        .tooltip(options_label)
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Some(review) = view.review_screen.workspace_review.as_mut() {
                                review.options_open = !review.options_open;
                                cx.notify();
                            }
                        })),
                )
            })
            .into_any_element()
    }

    /// Layout and copy controls for whichever diff is shown.
    fn render_diff_actions(&self, shown: DiffMode, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let colors = cx.theme().colors;
        let has_viewer = self.review_screen.shown_viewer().is_some();
        let has_patch = self.review_screen.shown_patch().is_some();
        let mode_button = |id: &'static str, mode: DiffMode, label: String, icon: IconName| {
            desktop_ghost_button(id)
                .icon(icon)
                .small()
                .desktop_selected(shown == mode, &colors)
                .accessibility_label(label.clone())
                .tooltip(label)
                .desktop_disabled(!has_viewer)
                .on_click(cx.listener(move |view, _, _, cx| view.set_workspace_review_mode(mode, cx)))
        };
        let layout = div()
            .id("workspace-review-layout-options")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.workspace_review.diff_layout").to_string())
            .flex()
            .items_center()
            .gap_1()
            .child(mode_button(
                "workspace-review-unified",
                DiffMode::Unified,
                rust_i18n::t!(i18n::WORKSPACE_REVIEW_UNIFIED).to_string(),
                IconName::Rows2,
            ))
            .child(mode_button(
                "workspace-review-split",
                DiffMode::Split,
                rust_i18n::t!(i18n::WORKSPACE_REVIEW_SPLIT).to_string(),
                IconName::Columns2,
            ))
            .into_any_element();
        let copy = desktop_ghost_button("copy-workspace-review")
            .icon(IconName::Copy)
            .small()
            .accessibility_label(rust_i18n::t!("app.workspace_review.copy_preview").to_string())
            .tooltip(rust_i18n::t!("app.workspace_review.copy_preview").to_string())
            .desktop_disabled(!has_patch)
            .on_click(cx.listener(|view, _, window, cx| {
                let Some(patch) = view.review_screen.shown_patch() else {
                    return;
                };
                cx.write_to_clipboard(ClipboardItem::new_string(patch.to_string()));
                super::super::super::notifications::copied_to_clipboard(window, cx);
            }))
            .into_any_element();
        [layout, copy]
    }

    fn render_review_summary(&self, cx: &App) -> Option<AnyElement> {
        let totals = self.workspace_review_totals(cx)?;
        let files = if totals.files == 1 {
            rust_i18n::t!("app.workspace_review.file").to_string()
        } else {
            rust_i18n::t!("app.workspace_review.files").to_string()
        };
        let summary = rust_i18n::t!(
            "app.workspace_review.changed_files_summary",
            count = totals.files,
            files = files,
            additions = totals.additions,
            deletions = totals.deletions
        )
        .to_string();
        Some(
            div()
                .id("workspace-review-summary")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(summary)
                .aria_description(rust_i18n::t!("app.workspace_review.added_deleted_description").to_string())
                .flex()
                .items_center()
                .gap_1()
                .child(Tag::success().outline().small_floor().child(format!("+{}", totals.additions)))
                .child(Tag::danger().outline().small_floor().child(format!("−{}", totals.deletions)))
                .into_any_element(),
        )
    }

    fn render_review_files(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.review_screen.shown_file();
        let sections = self.review_screen.shown_viewer()?.read(cx).files();
        let total = review_files(sections).count();
        let position = review_files(sections).position(|file| Some(file.path) == shown);
        let label = rust_i18n::t!(
            "app.workspace_review.file_position",
            current = position.map_or(0, |index| index + 1),
            total = total,
            path = shown.unwrap_or("")
        )
        .to_string();
        let previous = rust_i18n::t!("app.workspace_review.previous_file").to_string();
        let next = rust_i18n::t!("app.workspace_review.next_file").to_string();
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_4()
                .pb_2()
                .child(
                    desktop_ghost_button("workspace-review-previous-file")
                        .icon(IconName::ArrowLeft)
                        .accessibility_label(previous.clone())
                        .tooltip_with_action(previous, &PreviousReviewFile, Some(key_context::DIFF_REVIEW))
                        .small()
                        .desktop_disabled(total < 2)
                        .on_click(cx.listener(|view, _, _, cx| view.navigate_workspace_review_file(false, cx))),
                )
                .child(
                    desktop_trigger_pill("workspace-review-current-file")
                        .label(label)
                        .open(self.palette_open_for(&[PaletteKind::ReviewFiles]))
                        .icon(IconName::ChevronDown)
                        .tooltip(rust_i18n::t!("app.workspace_review.choose_changed_file").to_string())
                        .small()
                        .flex_1()
                        .min_w_0()
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.open_workspace_review_file_palette(window, cx);
                        })),
                )
                .child(
                    desktop_ghost_button("workspace-review-next-file")
                        .icon(IconName::ArrowRight)
                        .accessibility_label(next.clone())
                        .tooltip_with_action(next, &NextReviewFile, Some(key_context::DIFF_REVIEW))
                        .small()
                        .desktop_disabled(total < 2)
                        .on_click(cx.listener(|view, _, _, cx| view.navigate_workspace_review_file(true, cx))),
                )
                .into_any_element(),
        )
    }

    fn render_review_body(&self, review: &WorkspaceReviewState, cx: &mut Context<Self>) -> AnyElement {
        let Some(snapshot) = &review.snapshot else {
            return if review.pending {
                render_review_loading(cx)
            } else if let Some(error) = &review.error {
                review_message(
                    "workspace-review-unavailable",
                    rust_i18n::t!("app.workspace_review.git_review_unavailable").to_string(),
                    error.clone(),
                    IconName::GitCompare,
                )
            } else {
                review_message(
                    "workspace-review-ready",
                    rust_i18n::t!("app.workspace_review.choose_what_to_review").to_string(),
                    rust_i18n::t!("app.workspace_review.choose_what_to_review_hint").to_string(),
                    IconName::GitCompare,
                )
            };
        };
        let colors = cx.theme().colors;
        let body = div().flex_1().min_h_0().w_full().flex().flex_col().map(|body| {
            if review.pending {
                let status = rust_i18n::t!("app.workspace_review.refreshing_status").to_string();
                return body.child(
                    div()
                        .id("workspace-review-refreshing")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(rust_i18n::t!("app.workspace_review.refreshing").to_string())
                        .aria_description(status.clone())
                        .px_4()
                        .py_2()
                        .text_xs()
                        .text_color(themes::muted_text(&colors))
                        .child(status),
                );
            }
            // Says what the snapshot covers and leaves out, so it wraps
            // rather than truncating.
            let scope = if snapshot.scope.is_empty() {
                "."
            } else {
                &snapshot.scope
            };
            let folder = snapshot
                .patch
                .is_some()
                .then(|| rust_i18n::t!("app.workspace_review.folder_value", folder = scope).to_string());
            body.child(
                div().px_4().py_2().text_xs().text_color(themes::muted_text(&colors)).child(
                    folder
                        .into_iter()
                        .chain([snapshot.note.clone()])
                        .collect::<Vec<_>>()
                        .join(" · "),
                ),
            )
        });
        let content = match review.patch_text.as_ref() {
            None => review_message(
                "workspace-review-unavailable",
                rust_i18n::t!("app.workspace_review.git_review_unavailable").to_string(),
                rust_i18n::t!("app.workspace_review.repository_unavailable_hint").to_string(),
                IconName::GitCompare,
            ),
            Some(patch) if patch.is_empty() => review_message(
                "workspace-review-clean",
                if snapshot.truncated {
                    rust_i18n::t!("app.workspace_review.no_previewable_changes").to_string()
                } else {
                    rust_i18n::t!("app.workspace_review.no_tracked_changes").to_string()
                },
                if snapshot.include_untracked {
                    rust_i18n::t!("app.workspace_review.no_previewable_changes_hint").to_string()
                } else {
                    rust_i18n::t!("app.workspace_review.tracked_files_clean_hint").to_string()
                },
                IconName::Check,
            ),
            Some(patch) => match &review.viewer {
                Some(viewer) => self.render_review_diff(viewer, cx),
                None => self.render_raw_patch(patch.clone(), snapshot.truncated, snapshot.include_untracked, cx),
            },
        };
        body.child(content).into_any_element()
    }

    fn render_review_diff(&self, viewer: &Entity<DiffState>, cx: &App) -> AnyElement {
        let colors = cx.theme().colors;
        div()
            .id("workspace-review-diff")
            .test_support()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                super::super::super::diff_preferences::apply_diff_appearance(
                    Diff::new(viewer),
                    &self.preferences.diff,
                    self.preferences.diff.soft_wrap(),
                )
                // The pane's own hairlines already frame it.
                .border_0()
                .text_color(themes::diff_text_foreground(
                    colors.background,
                    colors.foreground,
                    colors.success,
                    colors.danger,
                )),
            )
            .into_any_element()
    }

    /// Text fallback for a patch the diff viewer cannot show in full.
    fn render_raw_patch(&self, patch: SharedString, truncated: bool, untracked: bool, cx: &App) -> AnyElement {
        let reason = if truncated && untracked {
            rust_i18n::t!("app.workspace_review.preview_incomplete").to_string()
        } else if truncated {
            rust_i18n::t!("app.workspace_review.preview_truncated").to_string()
        } else {
            rust_i18n::t!("app.workspace_review.structured_preview_unavailable").to_string()
        };
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(div().px_4().py_2().text_sm().child(reason))
            .child(
                div()
                    .id("workspace-review-raw")
                    .lock_scroll_axis()
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(patch.clone())
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.review_screen.review_scroll)
                    .overflow_y_scroll()
                    .vertical_scrollbar(&self.review_screen.review_scroll)
                    .p_4()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(cx.theme().mono_font_size)
                    .child(patch),
            )
            .into_any_element()
    }
}

fn review_controls_row() -> gpui_kit::Div {
    div().flex().flex_wrap().items_center().gap_2().px_4().py_2()
}

fn render_stale_note(colors: &gpui_kit::component::theme::ThemeColor) -> AnyElement {
    let note = rust_i18n::t!("app.side_pane.review_stale").to_string();
    div()
        .id("workspace-review-stale")
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label(note.clone())
        .text_xs()
        .text_color(themes::muted_text(colors))
        .child(note)
        .into_any_element()
}

/// What the next capture covers.
fn render_review_options(review: &WorkspaceReviewState, cx: &mut Context<DesktopView>) -> AnyElement {
    let label = rust_i18n::t!("app.workspace_review.folder_optional").to_string();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .pb_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(div().flex_shrink_0().text_sm().child(label.clone()))
                .child(
                    Input::new(&review.scope_input)
                        .accessibility_id("workspace-review-scope")
                        .aria_label(label)
                        .bg(cx.theme().colors.popover)
                        .disabled(review.pending)
                        .when(review.pending, |input| input.cursor_default())
                        .when(!review.pending, |input| input.cursor_text())
                        .flex_1(),
                ),
        )
        .child(
            Checkbox::new("workspace-review-include-untracked")
                .label(rust_i18n::t!("app.workspace_review.include_untracked").to_string())
                .checked(review.include_untracked)
                .disabled(review.pending)
                .when(review.pending, |checkbox| checkbox.cursor_default())
                .when(!review.pending, |checkbox| checkbox.cursor_pointer())
                .on_change(cx.listener(|view, checked: &bool, _, cx| {
                    if let Some(review) = view.review_screen.workspace_review.as_mut().filter(|review| !review.pending)
                    {
                        review.include_untracked = *checked;
                        cx.notify();
                    }
                })),
        )
        .into_any_element()
}

fn render_review_loading(cx: &mut Context<DesktopView>) -> AnyElement {
    let muted = themes::muted_text(&cx.theme().colors);
    let detail = rust_i18n::t!("app.workspace_review.capturing_snapshot").to_string();
    div()
        .id("workspace-review-loading")
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label(rust_i18n::t!("app.workspace_review.reading_git_changes").to_string())
        .aria_description(detail.clone())
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_4()
        .p_4()
        .child(div().font_medium().child(shimmer_label(
            "workspace-review-loading-label",
            rust_i18n::t!("app.workspace_review.reading_git_changes_progress").to_string(),
            muted,
            cx,
        )))
        .child(div().text_sm().text_color(muted).child(detail))
        .into_any_element()
}
