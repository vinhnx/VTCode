//! Read-only Git review; snapshots never enter the agent transcript.

use gpui_kit::component::diff::{DiffMode, DiffState};
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window};
use serde_json::json;
use std::collections::HashSet;
use vtcode_desktop_protocol::{
    self as protocol, WorkspaceReviewComparison, WorkspaceReviewParams, WorkspaceReviewResult,
};

use super::review_comparison::ReviewRefs;
use super::review_file_load::{ReviewFileLoad, parse_review};
use super::{DesktopView, PaletteAction, PaletteKind, SidePaneTab, command, uuid_like_id};
use crate::desktop::strings::i18n;

pub(super) struct WorkspaceReviewState {
    pub(super) request_id: String,
    pub(super) scope_input: Entity<InputState>,
    pub(super) workspace: String,
    pub(super) pending: bool,
    pub(super) snapshot: Option<WorkspaceReviewResult>,
    /// `snapshot.patch` converted once when the response lands. The fallback
    /// render clones this shared handle instead of copying a possibly large
    /// patch twice on every frame.
    pub(super) patch_text: Option<gpui_kit::SharedString>,
    pub(super) viewer: Option<Entity<DiffState>>,
    /// Path in the diff of the file being shown.
    pub(super) selected_file: Option<String>,
    /// Workspace path of the file to select once a capture holds it. The diff
    /// names files from the top of the repository, so the two never mix.
    pub(super) wanted_file: Option<String>,
    pub(super) include_untracked: bool,
    /// Capture options stay folded once a snapshot is loaded.
    pub(super) options_open: bool,
    pub(super) error: Option<String>,
    /// A turn has ended since the snapshot, so files may differ from it.
    pub(super) stale: bool,
    /// A turn ended while a capture was running, so its result is stale too.
    pub(super) changed_during_capture: bool,
    pub(super) mode: DiffMode,
    /// What the next capture compares.
    pub(super) compare: WorkspaceReviewComparison,
    pub(super) refs: ReviewRefs,
    /// The file being loaded that the size limit had cut off.
    pub(super) file_load: Option<ReviewFileLoad>,
    /// Files loaded one by one since the snapshot.
    pub(super) loaded_files: HashSet<String>,
    pub(super) file_error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct WorkspaceReviewTotals {
    pub(super) files: usize,
    pub(super) additions: usize,
    pub(super) deletions: usize,
}

impl DesktopView {
    /// Toggle the Changes tab: open it, or hide the pane when it already shows.
    pub(super) fn open_workspace_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side_pane_shows(&SidePaneTab::Changes) {
            self.toggle_side_pane(window, cx);
        } else {
            self.open_side_pane_tab(SidePaneTab::Changes, window, cx);
        }
    }

    /// Create the review the Changes tab shows. Nothing is captured until the
    /// user asks: a snapshot reads the whole working tree.
    pub(super) fn ensure_workspace_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_screen.workspace_review.is_some() {
            return;
        }
        let Some(info) = self.service_info.as_ref().filter(|_| self.backend.is_some()) else {
            return;
        };
        self.review_screen.workspace_review = Some(WorkspaceReviewState {
            request_id: String::new(),
            scope_input: cx.new(|cx| InputState::new(window, cx)),
            workspace: info.workspace.clone(),
            pending: false,
            snapshot: None,
            patch_text: None,
            viewer: None,
            selected_file: None,
            wanted_file: None,
            include_untracked: false,
            options_open: false,
            error: None,
            stale: false,
            changed_during_capture: false,
            mode: self.preferences.diff_mode(),
            compare: WorkspaceReviewComparison::Uncommitted,
            refs: ReviewRefs::default(),
            file_load: None,
            loaded_files: HashSet::new(),
            file_error: None,
        });
    }

    /// Totals of the shown diff, or `None` before one is available. Callers
    /// outside the tab use [`Self::current_review_totals`].
    pub(super) fn workspace_review_totals(&self, cx: &App) -> Option<WorkspaceReviewTotals> {
        let _viewer = self.review_screen.shown_viewer()?;
        let files = self.review_screen.shown_files(cx);
        Some(
            files
                .iter()
                .fold(WorkspaceReviewTotals::default(), |totals, file| WorkspaceReviewTotals {
                    files: totals.files + 1,
                    additions: totals.additions.saturating_add(file.additions),
                    deletions: totals.deletions.saturating_add(file.deletions),
                }),
        )
    }

    /// Totals to quote away from the diff, where nothing says that they are old
    /// or cover only one turn or step.
    pub(super) fn current_review_totals(&self, cx: &App) -> Option<WorkspaceReviewTotals> {
        (!self.review_screen.shown_stale() && !self.review_screen.shows_excerpt())
            .then(|| self.workspace_review_totals(cx))
            .flatten()
    }

    /// Open the working-tree review from a transcript file action, selecting
    /// that file once the snapshot arrives. Unlike the toggle, this must keep
    /// an already-open review visible.
    pub(super) fn open_workspace_review_for_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let running = self.running;
        self.review_screen.source_chosen = true;
        self.review_screen.recorded = None;
        self.review_screen.stands_in_for = None;
        self.open_side_pane_tab(SidePaneTab::Changes, window, cx);
        let Some(review) = self.review_screen.workspace_review.as_mut() else {
            return;
        };
        // The edit is in the working tree, not in a commit shown before.
        let other_comparison = std::mem::take(&mut review.compare) != WorkspaceReviewComparison::Uncommitted;
        let current = !other_comparison && !review.stale && !running;
        review.selected_file = None;
        review.wanted_file = Some(path.clone());
        if other_comparison {
            // Its answer no longer matters.
            review.pending = false;
        }
        let shown = self.review_screen.path_in_diff(&path, cx).filter(|_| !other_comparison);
        let found = shown.is_some();
        if let Some(shown) = shown {
            self.select_workspace_review_file(shown, cx);
        }
        // The card reports an edit the snapshot may predate.
        if !(found && current) {
            self.refresh_workspace_review(cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_workspace_review(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self.review_screen.workspace_review.as_mut().filter(|review| !review.pending) else {
            return;
        };
        // Every capture is asked for, so the reader chose the working tree.
        self.review_screen.source_chosen = true;
        let request_id = uuid_like_id();
        let params = WorkspaceReviewParams {
            include_untracked: review.include_untracked,
            request_id: request_id.clone(),
            scope: Some(review.scope_input.read(cx).value().to_string()),
            compare: review.compare.clone(),
            ignore_whitespace: self.preferences.diff.hide_whitespace(),
            path: None,
        };
        if let Some(viewer) = &review.viewer {
            review.mode = viewer.read(cx).mode();
        }
        review.request_id = request_id;
        review.pending = true;
        review.changed_during_capture = false;
        review.error = None;
        review.file_load = None;
        review.file_error = None;
        if !self.request(protocol::method::WORKSPACE_REVIEW, json!(params)) {
            self.fail_workspace_review(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
        }
        cx.notify();
    }

    pub(super) fn fail_workspace_review(&mut self, error: String) {
        if let Some(review) = self.review_screen.workspace_review.as_mut().filter(|review| review.pending) {
            review.pending = false;
            review.error = Some(error);
        }
    }

    /// The service is gone: end everything the Changes tab waits for.
    pub(super) fn interrupt_review_requests(&mut self, error: &str) {
        self.fail_workspace_review(error.to_owned());
        self.fail_review_file(error.to_owned());
        self.fail_review_refs();
    }

    pub(super) fn accept_workspace_review(&mut self, result: WorkspaceReviewResult, cx: &mut Context<Self>) {
        let Some(review) = self.review_screen.workspace_review.as_mut().filter(|review| {
            review.pending && review.request_id == result.request_id && review.workspace == result.workspace
        }) else {
            return;
        };
        review.pending = false;
        review.stale = std::mem::take(&mut review.changed_during_capture);
        review.file_load = None;
        review.file_error = None;
        review.loaded_files.clear();
        review.viewer = result
            .patch
            .as_deref()
            .and_then(|patch| parse_review(patch, result.truncated))
            .map(|files| {
                cx.new(|cx| {
                    super::super::diff_preferences::new_diff_state(files, review.mode, &self.preferences.diff, cx)
                })
            });
        review.patch_text = result.patch.as_ref().map(|patch| gpui_kit::SharedString::from(patch.as_str()));
        review.snapshot = Some(result);
        review.error = None;
        let (wanted, selected) = (review.wanted_file.take(), review.selected_file.take());
        let found = match wanted {
            Some(file) => self.review_screen.path_in_diff(&file, cx),
            None => selected.filter(|path| self.review_screen.shown_files(cx).iter().any(|file| file.path == path)),
        };
        if let Some(path) = found {
            self.select_workspace_review_file(path, cx);
        } else if let Some(path) = self.review_screen.shown_files(cx).first().map(|file| file.path.to_owned())
            && let Some(review) = self.review_screen.workspace_review.as_mut()
        {
            // Not asked for, so a file past the size limit stays unloaded.
            review.selected_file = Some(path);
        }
    }

    pub(super) fn navigate_workspace_review_file(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = {
            let files = self.review_screen.shown_files(cx);
            if files.len() < 2 {
                return;
            }
            let shown = self.review_screen.shown_file();
            let current = files.iter().position(|file| Some(file.path) == shown).unwrap_or(0);
            let step = if forward { 1 } else { files.len() - 1 };
            files.get((current + step) % files.len()).map(|file| file.path.to_owned())
        };
        if let Some(path) = next {
            self.select_workspace_review_file(path, cx);
        }
    }

    pub(super) fn open_workspace_review_file_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries: Vec<_> = self
            .review_screen
            .shown_files(cx)
            .into_iter()
            .map(|file| {
                let path = file.path.to_owned();
                let mut entry = command(path.clone(), PaletteAction::SelectWorkspaceReviewFile(path));
                let stats =
                    rust_i18n::t!("app.workspace_review.file_stats", add = file.additions, del = file.deletions);
                entry.description = Some(
                    if file.complete {
                        stats.to_string()
                    } else {
                        format!("{stats} · Loads when selected")
                    }
                    .into(),
                );
                entry.keywords = vec!["working tree".into(), "changed file".into()];
                entry
            })
            .collect();
        if entries.is_empty() {
            return;
        }
        self.show_palette(
            PaletteKind::ReviewFiles,
            vec![(rust_i18n::t!("app.workspace_review.changed_files").to_string(), entries)],
            window,
            cx,
        );
    }

    pub(super) fn select_workspace_review_file(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(complete) = self
            .review_screen
            .shown_files(cx)
            .iter()
            .find(|file| file.path == path)
            .map(|file| file.complete)
        else {
            return;
        };
        if let Some(viewer) = self.review_screen.shown_viewer().cloned() {
            viewer.update(cx, |viewer, cx| viewer.scroll_to_file(&path, cx));
        }
        self.review_screen.set_shown_file(path.clone());
        if !complete {
            self.load_review_file(path, cx);
        }
        cx.notify();
    }

    pub(super) fn set_workspace_review_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        if let Some(review) = self.review_screen.workspace_review.as_mut() {
            review.mode = mode;
        }
        for viewer in self.review_screen.viewers() {
            viewer.update(cx, |viewer, cx| viewer.set_mode(mode, cx));
        }
        self.preferences.set_diff_mode(mode);
        self.preferences.save();
        cx.notify();
    }

    pub(super) fn navigate_review_change(&self, next: bool, cx: &mut Context<Self>) {
        if let Some(viewer) = self.review_screen.shown_viewer() {
            viewer.update(cx, |viewer, cx| {
                if next {
                    viewer.next_change(cx);
                } else {
                    viewer.previous_change(cx);
                }
            });
        }
    }
}
