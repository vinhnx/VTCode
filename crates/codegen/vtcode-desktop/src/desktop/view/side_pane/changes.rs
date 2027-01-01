//! Changes tab: the agent's recorded edits, or a read-only Git review of the
//! working tree. State lives in [`recorded_changes`] and [`workspace_review`].

use super::*;
use crate::desktop::transcript::RecordedScope;
use gpui_kit::SharedString;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::diff::{Diff, DiffMode, DiffState};
use gpui_kit::component::input::Input;
use recorded_changes::RecordedChanges;
use toolbar::{render_stale_note, review_controls_row};
use workspace_review::WorkspaceReviewState;

mod toolbar;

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
            RecordedScope::Group(_) => rust_i18n::t!("app.side_pane.edits_note_group"),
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
            .when_some(review.file_error.as_ref(), |body, error| {
                body.child(warning_alert("workspace-review-file-warning", error.clone(), &colors))
            })
            .when_some(review.file_load.as_ref(), |body, load| {
                let status = format!("Loading {}…", load.path);
                body.child(
                    div()
                        .id("workspace-review-file-loading")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(status.clone())
                        .px_4()
                        .py_2()
                        .text_xs()
                        .text_color(themes::muted_text(&colors))
                        .child(status),
                )
            })
            .child(self.render_review_body(review, cx))
            .into_any_element()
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
            Some(patch) if patch.is_empty() && snapshot.compare != protocol::WorkspaceReviewComparison::Uncommitted => {
                review_message("workspace-review-clean", "No changes to show", snapshot.note.clone(), IconName::Check)
            }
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

    fn render_review_diff(&self, viewer: &Entity<DiffState>, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        div()
            .id("workspace-review-diff")
            .test_support()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                super::super::super::diff_preferences::apply_diff_appearance(
                    Diff::new(viewer).text_color(themes::diff_text_foreground(
                        colors.background,
                        colors.foreground,
                        colors.success,
                        colors.danger,
                    )),
                    &self.preferences.diff,
                    self.preferences.diff.soft_wrap(),
                    cx,
                )
                .render_header_suffix(self.diff_header_actions(cx))
                // The pane's own hairlines already frame it.
                .border_0(),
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
                    .when_some(themes::active_code_surface(cx), |raw, surface| {
                        raw.bg(surface.background).text_color(surface.foreground)
                    })
                    .child(patch),
            )
            .into_any_element()
    }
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
