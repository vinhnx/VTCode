//! The agent's recorded edits, shown by the Changes tab. They come from the
//! transcript, so a commit does not empty them the way it empties the Git
//! working-tree review in [`super::workspace_review`].

use super::*;
use crate::desktop::diff_preferences::new_diff_state;
use crate::desktop::transcript::RecordedScope;
use gpui_kit::component::diff::DiffState;

pub(super) struct RecordedChanges {
    pub(super) scope: RecordedScope,
    pub(super) viewer: Option<Entity<DiffState>>,
    pub(super) patch_text: Option<gpui_kit::SharedString>,
    pub(super) selected_file: Option<String>,
    /// Some edits have no complete preview.
    pub(super) partial: bool,
    /// The conversation gained edits since these were collected.
    pub(super) stale: bool,
}

impl DesktopView {
    /// Show the recorded edits in `scope`, at `file` when one is named. False
    /// when nothing recorded can answer that, so the caller can ask Git.
    pub(super) fn open_recorded_changes(
        &mut self,
        scope: RecordedScope,
        file: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let changes = self.collect_recorded_changes(scope, file, cx);
        let found = changes.viewer.is_some() && (file.is_none() || changes.selected_file.as_deref() == file);
        if found {
            self.show_recorded_changes(changes, cx);
            self.open_side_pane_tab(SidePaneTab::Changes, window, cx);
        }
        found
    }

    /// Show `path` from the recorded edits in `scope`, or from Git when none of
    /// them covers it.
    pub(super) fn open_changed_file(
        &mut self,
        scope: RecordedScope,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open_recorded_changes(scope.clone(), Some(path), window, cx) {
            self.open_working_tree_in_place_of(scope, path.to_owned(), window, cx);
        }
    }

    /// Let Git answer for edits in `scope` that were not recorded.
    pub(super) fn open_working_tree_in_place_of(
        &mut self,
        scope: RecordedScope,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_workspace_review_for_file(path, window, cx);
        self.review_screen.stands_in_for = Some(scope);
    }

    /// Switch between the conversation's edits and the working tree.
    pub(super) fn select_changes_source(&mut self, recorded: bool, cx: &mut Context<Self>) {
        self.review_screen.source_chosen = true;
        self.review_screen.stands_in_for = None;
        if recorded {
            let changes = self.collect_recorded_changes(RecordedScope::Conversation, None, cx);
            self.show_recorded_changes(changes, cx);
        } else {
            self.review_screen.recorded = None;
        }
        cx.notify();
    }

    /// Until the user picks a source, prefer the conversation's edits once it
    /// has any: they need no capture. Checked once per transcript revision, and
    /// never while a capture is being set up, which would take its form away.
    pub(super) fn default_changes_source(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Nothing is being read yet, so the first edit may appear by itself.
        if self
            .review_screen
            .recorded
            .as_ref()
            .is_some_and(|shown| shown.stale && shown.viewer.is_none())
        {
            self.refresh_changes(cx);
        }
        let revision = self.transcript.revision();
        if self.review_screen.source_chosen
            || self.review_screen.default_checked == Some(revision)
            || self.review_screen.preparing_capture(window, cx)
        {
            return;
        }
        self.review_screen.default_checked = Some(revision);
        if self.transcript.has_recorded_edits() {
            let changes = self.collect_recorded_changes(RecordedScope::Conversation, None, cx);
            if changes.viewer.is_some() {
                self.show_recorded_changes(changes, cx);
            }
        }
    }

    /// Refresh whichever source the Changes tab shows.
    pub(super) fn refresh_changes(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = self.review_screen.recorded.as_ref() else {
            self.refresh_workspace_review(cx);
            return;
        };
        let (scope, file) = (shown.scope.clone(), shown.selected_file.clone());
        let changes = self.collect_recorded_changes(scope, file.as_deref(), cx);
        self.show_recorded_changes(changes, cx);
        cx.notify();
    }

    /// A new edit was recorded. The list is not rebuilt under the reader; it
    /// says that it is old, as a Git snapshot does.
    pub(super) fn mark_recorded_changes_stale(&mut self) {
        if let Some(recorded) = self.review_screen.recorded.as_mut() {
            // A live group can gain edits too.
            recorded.stale |= matches!(recorded.scope, RecordedScope::Conversation | RecordedScope::Group(_));
        }
    }

    fn show_recorded_changes(&mut self, changes: RecordedChanges, cx: &mut Context<Self>) {
        self.review_screen.source_chosen = true;
        if let (Some(viewer), Some(path)) = (&changes.viewer, &changes.selected_file) {
            viewer.update(cx, |viewer, cx| viewer.scroll_to_file(path, cx));
        }
        self.review_screen.recorded = Some(changes);
    }

    fn collect_recorded_changes(
        &self,
        scope: RecordedScope,
        file: Option<&str>,
        cx: &mut Context<Self>,
    ) -> RecordedChanges {
        let edits = self.transcript.recorded_edits(&scope);
        let selected_file = edits
            .files
            .iter()
            .find(|entry| Some(entry.path().as_str()) == file)
            .or_else(|| edits.files.first())
            .map(|entry| entry.path().to_string());
        let (viewer, patch_text) = if edits.files.is_empty() {
            (None, None)
        } else {
            let mode = self.preferences.diff_mode();
            let viewer = cx.new(|cx| new_diff_state(edits.files, mode, &self.preferences.diff, cx));
            (Some(viewer), Some(edits.patch.into()))
        };
        RecordedChanges {
            scope,
            viewer,
            patch_text,
            selected_file,
            partial: edits.partial,
            stale: false,
        }
    }
}
