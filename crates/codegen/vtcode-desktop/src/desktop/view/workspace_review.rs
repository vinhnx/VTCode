//! Read-only Git review; snapshots never enter the agent transcript.

use gpui_kit::component::diff::{DiffFile, DiffMode, DiffState};
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window};
use serde_json::json;
use vtcode_desktop_protocol::{self as protocol, WorkspaceReviewResult};

use super::{DesktopView, PaletteAction, PaletteKind, SidePaneTab, command, uuid_like_id};
use crate::desktop::strings::{i18n, keys};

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
    pub(super) selected_file: Option<String>,
    pub(super) include_untracked: bool,
    /// Capture options stay folded once a snapshot is loaded.
    pub(super) options_open: bool,
    pub(super) error: Option<String>,
    /// A turn has ended since the snapshot, so files may differ from it.
    pub(super) stale: bool,
    /// A turn ended while a capture was running, so its result is stale too.
    pub(super) changed_during_capture: bool,
    pub(super) mode: DiffMode,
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
        if self.side_pane_shows(SidePaneTab::Changes) {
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
            include_untracked: false,
            options_open: false,
            error: None,
            stale: false,
            changed_during_capture: false,
            mode: self.preferences.diff_mode(),
        });
    }

    /// Totals of the loaded diff, or `None` before one is available. Callers
    /// outside the tab use [`Self::current_review_totals`].
    pub(super) fn workspace_review_totals(&self, cx: &App) -> Option<WorkspaceReviewTotals> {
        let viewer = self.review_screen.workspace_review.as_ref()?.viewer.as_ref()?;
        let files = viewer.read(cx).files();
        Some(
            files
                .iter()
                .fold(WorkspaceReviewTotals { files: files.len(), ..Default::default() }, |totals, file| {
                    WorkspaceReviewTotals {
                        additions: totals.additions.saturating_add(file.additions()),
                        deletions: totals.deletions.saturating_add(file.deletions()),
                        ..totals
                    }
                }),
        )
    }

    /// Totals to quote away from the diff, where nothing says they are old.
    pub(super) fn current_review_totals(&self, cx: &App) -> Option<WorkspaceReviewTotals> {
        let current = self.review_screen.workspace_review.as_ref().is_some_and(|review| !review.stale);
        current.then(|| self.workspace_review_totals(cx)).flatten()
    }

    /// Open the working-tree review from a transcript file action, selecting
    /// that file once the snapshot arrives. Unlike the toggle, this must keep
    /// an already-open review visible.
    pub(super) fn open_workspace_review_for_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let running = self.running;
        self.open_side_pane_tab(SidePaneTab::Changes, window, cx);
        let should_refresh = {
            let Some(review) = self.review_screen.workspace_review.as_mut() else {
                return;
            };
            review.selected_file = Some(path.clone());
            let mut should_refresh = review.snapshot.is_none() || review.viewer.is_none();
            if let Some(viewer) = &review.viewer {
                if viewer.read(cx).files().iter().any(|file| file.path().as_str() == path.as_str()) {
                    viewer.update(cx, |viewer, cx| viewer.scroll_to_file(&path, cx));
                    // The card reports an edit the snapshot may predate.
                    should_refresh = review.stale || running;
                } else {
                    should_refresh = true;
                }
            }
            should_refresh && !review.pending
        };
        if should_refresh {
            self.refresh_workspace_review(cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_workspace_review(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self.review_screen.workspace_review.as_mut().filter(|review| !review.pending) else {
            return;
        };
        let request_id = uuid_like_id();
        let scope = review.scope_input.read(cx).value().to_string();
        let include_untracked = review.include_untracked;
        if let Some(viewer) = &review.viewer {
            review.mode = viewer.read(cx).mode();
        }
        review.request_id = request_id.clone();
        review.pending = true;
        review.changed_during_capture = false;
        review.error = None;
        if !self.request(
            protocol::method::WORKSPACE_REVIEW,
            json!({ keys::REQUEST_ID: request_id, keys::SCOPE: scope, keys::INCLUDE_UNTRACKED: include_untracked }),
        ) {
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

    pub(super) fn accept_workspace_review(&mut self, result: WorkspaceReviewResult, cx: &mut Context<Self>) {
        let Some(review) = self.review_screen.workspace_review.as_mut().filter(|review| {
            review.pending && review.request_id == result.request_id && review.workspace == result.workspace
        }) else {
            return;
        };
        review.pending = false;
        review.stale = std::mem::take(&mut review.changed_during_capture);
        review.viewer = if result.truncated {
            None
        } else {
            result
                .patch
                .as_deref()
                .filter(|patch| !patch.is_empty())
                .and_then(|patch| DiffFile::parse(patch).ok())
                .filter(|files| !files.is_empty())
                .map(|files| {
                    cx.new(|cx| {
                        super::super::diff_preferences::new_diff_state(files, review.mode, &self.preferences.diff, cx)
                    })
                })
        };
        if let Some(viewer) = &review.viewer {
            let files = viewer.read(cx).files();
            let selected = review
                .selected_file
                .as_deref()
                .and_then(|path| files.iter().find(|file| file.path().as_str() == path))
                .or_else(|| files.first())
                .map(|file| file.path().to_string());
            if let Some(path) = &selected {
                viewer.update(cx, |viewer, cx| viewer.scroll_to_file(path, cx));
            }
            review.selected_file = selected;
        } else {
            review.selected_file = None;
        }
        review.patch_text = result.patch.as_ref().map(|patch| gpui_kit::SharedString::from(patch.as_str()));
        review.snapshot = Some(result);
        review.error = None;
    }

    pub(super) fn navigate_workspace_review_file(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(review) = self.review_screen.workspace_review.as_mut() else {
            return;
        };
        let Some(viewer) = &review.viewer else {
            return;
        };
        let files = viewer.read(cx).files();
        if files.len() < 2 {
            return;
        }
        let current = files
            .iter()
            .position(|file| Some(file.path().as_str()) == review.selected_file.as_deref())
            .unwrap_or(0);
        let next = if forward {
            (current + 1) % files.len()
        } else if current == 0 {
            files.len() - 1
        } else {
            current - 1
        };
        let Some(file) = files.get(next) else {
            return;
        };
        let path = file.path().to_string();
        viewer.update(cx, |viewer, cx| viewer.scroll_to_file(&path, cx));
        review.selected_file = Some(path);
        cx.notify();
    }

    pub(super) fn open_workspace_review_file_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entries) = self
            .review_screen
            .workspace_review
            .as_ref()
            .and_then(|review| review.viewer.as_ref())
            .map(|viewer| {
                viewer
                    .read(cx)
                    .files()
                    .iter()
                    .map(|file| {
                        let path = file.path().to_string();
                        let mut entry = command(path.clone(), PaletteAction::SelectWorkspaceReviewFile(path));
                        entry.description = Some(
                            rust_i18n::t!(
                                "app.workspace_review.file_stats",
                                add = file.additions(),
                                del = file.deletions()
                            )
                            .to_string()
                            .into(),
                        );
                        entry.keywords = vec!["working tree".into(), "changed file".into()];
                        entry
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|entries| !entries.is_empty())
        else {
            return;
        };
        self.show_palette(
            PaletteKind::ReviewFiles,
            vec![(rust_i18n::t!("app.workspace_review.changed_files").to_string(), entries)],
            window,
            cx,
        );
    }

    pub(super) fn select_workspace_review_file(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(viewer) = self
            .review_screen
            .workspace_review
            .as_ref()
            .and_then(|review| review.viewer.as_ref())
            .cloned()
        else {
            return;
        };
        if !viewer.read(cx).files().iter().any(|file| file.path().as_str() == path) {
            return;
        }
        viewer.update(cx, |viewer, cx| viewer.scroll_to_file(&path, cx));
        if let Some(review) = self.review_screen.workspace_review.as_mut() {
            review.selected_file = Some(path);
        }
        cx.notify();
    }

    pub(super) fn set_workspace_review_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        if let Some(review) = self.review_screen.workspace_review.as_mut() {
            review.mode = mode;
            if let Some(viewer) = &review.viewer {
                viewer.update(cx, |viewer, cx| viewer.set_mode(mode, cx));
            }
        }
        self.preferences.set_diff_mode(mode);
        self.preferences.save();
        cx.notify();
    }

    pub(super) fn navigate_review_change(&self, next: bool, cx: &mut Context<Self>) {
        if let Some(viewer) = self
            .review_screen
            .workspace_review
            .as_ref()
            .and_then(|review| review.viewer.as_ref())
        {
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
