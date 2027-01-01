//! Controls above the diff in the Changes tab: which changes it shows, what
//! Git compares, how the diff reads, and which file it is at.

use super::*;
use crate::desktop::view::file_menu::{file_copy_items, file_open_items, file_reveal_item};
use gpui_kit::component::diff::{DiffFile as PatchFile, DiffFileStatus, DiffInlineUnit};
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::{Anchor, ClipboardItem};
use std::collections::HashSet;

impl DesktopView {
    /// Which changes the tab shows: what the agent edited, or what Git sees.
    pub(super) fn render_changes_source(&self, cx: &mut Context<Self>) -> AnyElement {
        let labels = [
            rust_i18n::t!("app.side_pane.source_edits").to_string(),
            rust_i18n::t!("app.side_pane.source_tree").to_string(),
        ];
        let selected = usize::from(self.review_screen.recorded.is_none());
        let label = format!("{}: {}", SidePaneTab::Changes.label(), labels.get(selected).map_or("", String::as_str));
        let key_view = cx.entity().downgrade();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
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
            .children(self.render_comparison(cx))
            .into_any_element()
    }

    /// What Git compares, as a button that picks something else.
    fn render_comparison(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let review = self
            .review_screen
            .workspace_review
            .as_ref()
            .filter(|_| self.review_screen.recorded.is_none())?;
        let label = review.refs.label(&review.compare);
        Some(
            desktop_trigger_pill("changes-comparison")
                .accessibility_label(format!("Compare: {label}"))
                .label(label)
                .icon(IconName::GitBranch)
                .small()
                .min_w_0()
                .open(self.palette_open_for(&[PaletteKind::ReviewComparison]))
                .tooltip("Compare with a branch or show one commit")
                .desktop_disabled(review.pending)
                .on_click(cx.listener(|view, _, window, cx| view.open_review_comparison_palette(window, cx)))
                .into_any_element(),
        )
    }

    pub(super) fn render_review_controls(&self, review: &WorkspaceReviewState, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let refresh_label = if review.pending {
            rust_i18n::t!("app.workspace_review.refreshing").to_string()
        } else if review.snapshot.is_none() {
            rust_i18n::t!("app.workspace_review.load_changes").to_string()
        } else {
            rust_i18n::t!("app.workspace_review.refresh").to_string()
        };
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
            .children(self.render_large_diff(cx))
            .children((review.stale && !review.pending).then(|| render_stale_note(&colors)))
            .child(div().flex_1())
            .children(self.render_diff_actions(review.mode, cx))
            .into_any_element()
    }

    /// Layout and copy controls for whichever diff is shown.
    pub(super) fn render_diff_actions(&self, shown: DiffMode, cx: &mut Context<Self>) -> [AnyElement; 3] {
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
                crate::desktop::notifications::copied_to_clipboard(window, cx);
            }))
            .into_any_element();
        [layout, copy, self.render_view_options(cx)]
    }

    pub(super) fn render_review_summary(&self, cx: &App) -> Option<AnyElement> {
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

    /// Says that the size limit cut files off, and leads to them.
    fn render_large_diff(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let snapshot = self.review_screen.workspace_review.as_ref()?.snapshot.as_ref()?;
        let left_out = self.review_screen.shown_files(cx).iter().filter(|file| !file.complete).count();
        if snapshot.files.is_empty() || left_out == 0 {
            return None;
        }
        let files = if left_out == 1 {
            "1 file is".to_owned()
        } else {
            format!("{left_out} files are")
        };
        let explanation = format!("Too large to show at once: {files} not fully shown. Select a file to load it.");
        Some(
            desktop_ghost_button("changes-large-diff")
                .label("Large diff")
                .icon(IconName::TriangleAlert)
                .small()
                .accessibility_label(format!("Large diff. {explanation}"))
                .tooltip(explanation)
                .on_click(cx.listener(|view, _, window, cx| view.open_workspace_review_file_palette(window, cx)))
                .into_any_element(),
        )
    }

    /// How the diff reads, and what Git leaves out of it.
    fn render_view_options(&self, cx: &mut Context<Self>) -> AnyElement {
        type Choice = fn(&mut DesktopView, &mut Context<DesktopView>);
        let label = "Diff options";
        let prefs = &self.preferences.diff;
        let (wrap, words) = (prefs.soft_wrap(), prefs.inline_unit().is_some());
        let has_viewer = self.review_screen.shown_viewer().is_some();
        let git = self
            .review_screen
            .workspace_review
            .as_ref()
            .filter(|_| self.review_screen.recorded.is_none());
        let git =
            git.map(|review| (prefs.hide_whitespace(), review.options_open, review.snapshot.is_some(), review.pending));
        let view = cx.entity().downgrade();
        desktop_ghost_button("changes-view-options")
            .icon(IconName::SlidersHorizontal)
            .small()
            .accessibility_label(label)
            .tooltip(label)
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, choice: Choice| {
                    let view = view.clone();
                    PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        let _updated = view.update(cx, choice);
                    })
                };
                menu.item(
                    item("Word wrap", |view, cx| {
                        let wrap = view.preferences.diff.soft_wrap();
                        view.set_diff_soft_wrap(!wrap, cx);
                    })
                    .checked(wrap),
                )
                .item(
                    item("Highlight changed words", |view, cx| {
                        let words = view.preferences.diff.inline_unit().is_none();
                        view.set_diff_inline_unit(words.then_some(DiffInlineUnit::Word), cx);
                    })
                    .checked(words),
                )
                .when_some(git, |menu, (hide_whitespace, options_open, captured, pending)| {
                    menu.item(
                        item("Hide whitespace changes", |view, cx| {
                            let hide = view.preferences.diff.hide_whitespace();
                            view.set_review_hide_whitespace(!hide, cx);
                        })
                        .checked(hide_whitespace)
                        .disabled(pending),
                    )
                    .item(
                        // Always unfolded before the first snapshot.
                        item("Folder and untracked files", |view, cx| {
                            if let Some(review) = view.review_screen.workspace_review.as_mut() {
                                review.options_open = !review.options_open;
                                cx.notify();
                            }
                        })
                        .checked(options_open || !captured)
                        .disabled(!captured),
                    )
                })
                .separator()
                .item(item("Collapse all files", |view, cx| view.collapse_review_files(true, cx)).disabled(!has_viewer))
                .item(item("Expand all files", |view, cx| view.collapse_review_files(false, cx)).disabled(!has_viewer))
                .separator()
                .item(
                    item("Reload", |view, cx| view.refresh_changes(cx))
                        .disabled(git.is_some_and(|(_, _, _, pending)| pending)),
                )
            })
            .anchor(Anchor::TopRight)
            .into_any_element()
    }

    fn collapse_review_files(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if let Some(viewer) = self.review_screen.shown_viewer().cloned() {
            viewer.update(cx, |viewer, cx| viewer.set_all_files_collapsed(collapsed, cx));
        }
    }

    /// Actions at the end of a file's header in the diff.
    pub(super) fn diff_header_actions(
        &self,
        cx: &mut Context<Self>,
    ) -> impl Fn(&PatchFile, &mut Window, &mut App) -> AnyElement + 'static {
        let review = self
            .review_screen
            .workspace_review
            .as_ref()
            .filter(|_| self.review_screen.recorded.is_none());
        let prefix = review
            .and_then(|review| Some(review.snapshot.as_ref()?.path_prefix.clone()))
            .unwrap_or_default();
        let incomplete: Rc<HashSet<String>> = Rc::new(
            self.review_screen
                .shown_files(cx)
                .into_iter()
                .filter(|file| !file.complete)
                .map(|file| file.path.to_owned())
                .collect(),
        );
        let view = cx.entity().downgrade();
        move |file, _, _| {
            let shown = file.path().to_string();
            let cut = incomplete.contains(&shown);
            // A file above the workspace, or deleted, has nothing to open.
            let inside = shown.strip_prefix(prefix.as_str()).map(str::to_owned);
            let deleted = file.status() == DiffFileStatus::Deleted;
            let (load_view, menu_view, load_path) = (view.clone(), view.clone(), shown.clone());
            let label = format!("Actions for {shown}");
            div()
                .flex()
                .items_center()
                .gap_1()
                .when(cut, |actions| {
                    actions.child(
                        desktop_ghost_button(format!("diff-file-load-{shown}"))
                            .label("Load all")
                            .xsmall()
                            .accessibility_label(format!("Load all of {shown}"))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _updated = load_view
                                    .update(cx, |view, cx| view.select_workspace_review_file(load_path.clone(), cx));
                            }),
                    )
                })
                .when_some(inside, |actions, path| {
                    actions.child(
                        desktop_ghost_button(format!("diff-file-actions-{shown}"))
                            .icon(IconName::Ellipsis)
                            .xsmall()
                            .accessibility_label(label.clone())
                            .tooltip(label)
                            .dropdown_menu(move |menu, window, cx| {
                                if deleted {
                                    return file_copy_items(menu, &path, &menu_view);
                                }
                                let menu = file_open_items(menu, &path, &menu_view, window, cx)
                                    .item(file_reveal_item(&path, &menu_view));
                                file_copy_items(menu, &path, &menu_view)
                            })
                            .anchor(Anchor::TopRight),
                    )
                })
                .into_any_element()
        }
    }

    pub(super) fn render_review_files(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _viewer = self.review_screen.shown_viewer()?;
        let shown = self.review_screen.shown_file();
        let (total, position) = {
            let files = self.review_screen.shown_files(cx);
            (files.len(), files.iter().position(|file| Some(file.path) == shown))
        };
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
}

pub(super) fn review_controls_row() -> gpui_kit::Div {
    div().flex().flex_wrap().items_center().gap_2().px_4().py_2()
}

pub(super) fn render_stale_note(colors: &gpui_kit::component::theme::ThemeColor) -> AnyElement {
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
