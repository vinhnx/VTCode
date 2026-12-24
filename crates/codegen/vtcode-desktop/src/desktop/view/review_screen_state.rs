//! Review screen state: what the Changes tab shows (the agent's recorded
//! edits or a Git working-tree review), its focus stops, and its scroll
//! position. Extracted from `DesktopView` as an embedded sub-state cluster.

use super::recorded_changes::RecordedChanges;
use super::*;
use crate::desktop::transcript::RecordedScope;
use gpui_kit::component::diff::{DiffFile as PatchFile, DiffState};

/// Retained per-view state owned by `DesktopView` as `review_screen`; field
/// doc comments carry the invariants.
pub(crate) struct ReviewScreenState {
    /// Open workspace review; `None` until the Changes tab shows.
    pub(super) workspace_review: Option<WorkspaceReviewState>,
    /// Recorded edits. While set they are what the tab shows; the review
    /// behind them keeps its snapshot.
    pub(super) recorded: Option<RecordedChanges>,
    /// The recorded edits a control asked for when Git had to answer instead.
    /// Meaningful only while `recorded` is `None`.
    pub(super) stands_in_for: Option<RecordedScope>,
    /// The user, or an edit to show, settled the source.
    pub(super) source_chosen: bool,
    /// Transcript revision last examined for a default source.
    pub(super) default_checked: Option<u64>,
    /// Tab stop for the review screen.
    pub(super) review_focus: FocusHandle,
    /// Tab stop for the source switch.
    pub(super) source_focus: FocusHandle,
    /// Scroll position of the review screen.
    pub(super) review_scroll: ScrollHandle,
}

/// One file in a diff, however many sections the diff gives it.
pub(super) struct ReviewFile<'a> {
    pub(super) path: &'a str,
    pub(super) additions: usize,
    pub(super) deletions: usize,
}

/// Recorded edits repeat a file in adjacent sections, one per edit. Counting
/// and navigation work on files.
pub(super) fn review_files(sections: &[PatchFile]) -> impl DoubleEndedIterator<Item = ReviewFile<'_>> {
    sections
        .chunk_by(|left, right| left.path() == right.path())
        .filter_map(|sections| {
            Some(ReviewFile {
                path: sections.first()?.path().as_str(),
                additions: sections.iter().map(PatchFile::additions).sum(),
                deletions: sections.iter().map(PatchFile::deletions).sum(),
            })
        })
}

impl ReviewScreenState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            workspace_review: None,
            recorded: None,
            stands_in_for: None,
            source_chosen: false,
            default_checked: None,
            review_focus: cx.focus_handle().tab_stop(true),
            source_focus: cx.focus_handle().tab_stop(true),
            review_scroll: ScrollHandle::default(),
        }
    }

    /// Drop both sources, as when the tab closes or the session changes.
    pub(super) fn clear(&mut self) {
        self.workspace_review = None;
        self.recorded = None;
        self.stands_in_for = None;
        self.source_chosen = false;
        self.default_checked = None;
    }

    pub(super) fn shown_viewer(&self) -> Option<&Entity<DiffState>> {
        match &self.recorded {
            Some(recorded) => recorded.viewer.as_ref(),
            None => self.workspace_review.as_ref()?.viewer.as_ref(),
        }
    }

    pub(super) fn shown_patch(&self) -> Option<&gpui_kit::SharedString> {
        match &self.recorded {
            Some(recorded) => recorded.patch_text.as_ref(),
            None => self.workspace_review.as_ref()?.patch_text.as_ref(),
        }
        .filter(|patch| !patch.is_empty())
    }

    pub(super) fn shown_file(&self) -> Option<&str> {
        match &self.recorded {
            Some(recorded) => recorded.selected_file.as_deref(),
            None => self.workspace_review.as_ref()?.selected_file.as_deref(),
        }
    }

    /// Whether the tab answers a control that asked for `scope`.
    pub(super) fn shows_scope(&self, scope: &RecordedScope) -> bool {
        match &self.recorded {
            Some(recorded) => recorded.scope == *scope,
            None => self.stands_in_for.as_ref() == Some(scope),
        }
    }

    pub(super) fn set_shown_file(&mut self, path: String) {
        if let Some(recorded) = self.recorded.as_mut() {
            recorded.selected_file = Some(path);
        } else if let Some(review) = self.workspace_review.as_mut() {
            review.selected_file = Some(path);
        }
    }

    pub(super) fn shown_stale(&self) -> bool {
        match &self.recorded {
            Some(recorded) => recorded.stale,
            None => self.workspace_review.as_ref().is_some_and(|review| review.stale),
        }
    }

    /// The shown edits are only those of one turn or step.
    pub(super) fn shows_excerpt(&self) -> bool {
        self.recorded
            .as_ref()
            .is_some_and(|recorded| recorded.scope != RecordedScope::Conversation)
    }

    /// The reader is filling in what the next capture covers.
    pub(super) fn preparing_capture(&self, window: &Window, cx: &App) -> bool {
        self.workspace_review.as_ref().is_some_and(|review| {
            let input = review.scope_input.read(cx);
            review.include_untracked || !input.value().is_empty() || input.focus_handle(cx).is_focused(window)
        })
    }

    /// Every loaded viewer, shown or not, for settings that apply to all.
    pub(super) fn viewers(&self) -> impl Iterator<Item = &Entity<DiffState>> {
        let recorded = self.recorded.as_ref().and_then(|recorded| recorded.viewer.as_ref());
        let tree = self.workspace_review.as_ref().and_then(|review| review.viewer.as_ref());
        recorded.into_iter().chain(tree)
    }
}
