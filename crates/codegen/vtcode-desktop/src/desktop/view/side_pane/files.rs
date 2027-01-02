//! Files: the workspace tree with a filter in the Files tab, and each open file
//! in a tab of its own. Reads, scans, and mutations run in the background and confine every
//! path to the workspace in `desktop::files`.

use super::super::file_tree::rebased_path;
use super::super::files_pane_state::{FileRename, OpenFile, OpenFileContent, ScanGuard};
use super::*;
use crate::desktop::diff_preferences::new_diff_state;
use crate::desktop::files::{self, FilePreview, file_name};
use crate::desktop::markdown::OpenFileLink;
use crate::desktop::notifications;
use crate::desktop::preferences::{ExternalEditor, FileOpenDestination};
use gpui_kit::SharedString;
use gpui_kit::component::diff::{DiffFile, DiffMode, DiffSide, DiffState};
use std::sync::atomic::{AtomicBool, Ordering};

mod render;
mod viewer;

impl DesktopView {
    /// Reread what an agent turn or a workspace change may have moved: the
    /// branch now, and the listing the next time the Files tab is on screen.
    pub(in crate::desktop::view) fn workspace_disk_changed(&mut self, cx: &mut Context<Self>) {
        self.files_pane.stale = true;
        self.mention_files_changed(cx);
        if let Some(review) = self.review_screen.workspace_review.as_mut() {
            // A commit never changes, whatever happens on disk.
            let live = !matches!(review.compare, protocol::WorkspaceReviewComparison::Commit { .. });
            review.stale = live && review.snapshot.is_some();
            review.changed_during_capture = live && review.pending;
        }
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        self.git_branch_task = Some(cx.spawn(async move |view, cx| {
            let root = workspace.clone();
            let branch = cx
                .background_spawn(async move { vtcode_commons::git_branch::git_branch(&root) })
                .await;
            let _updated = view.update(cx, |view, cx| {
                if view.workspace.as_ref() == Some(&workspace) && view.git_branch != branch {
                    view.git_branch = branch;
                    cx.notify();
                }
            });
        }));
    }

    pub(in crate::desktop::view) fn refresh_files(&mut self, select: Option<String>, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        self.files_pane.stale = false;
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker = cancelled.clone();
        let show_hidden = self.files_pane.show_hidden;
        let root = workspace.clone();
        let task = cx.spawn(async move |view, cx| {
            let root = workspace.clone();
            let snapshot = cx
                .background_spawn(
                    async move { files::scan_snapshot(&root, show_hidden, || worker.load(Ordering::Relaxed)) },
                )
                .await;
            // Dropping the previous scan drops this task too, so only the
            // newest one gets here.
            let _updated = view.update(cx, |view, cx| {
                view.files_pane.scan = None;
                if let Some(snapshot) = snapshot
                    && view.workspace.as_ref() == Some(&workspace)
                {
                    let first = !view.files_pane.scanned;
                    view.files_pane.apply(snapshot, select, cx);
                    if first {
                        // A file opened before there were rows to mark.
                        view.follow_active_file(cx);
                    }
                }
                cx.notify();
            });
        });
        self.files_pane.scan = Some((task, ScanGuard(cancelled)));
        let open: Vec<_> = self.files_pane.open_files.keys().cloned().collect();
        for path in open {
            let task = self.read_open_file(root.clone(), path.clone(), cx);
            if let Some(open) = self.files_pane.open_files.get_mut(&path) {
                open._task = task;
            }
        }
        cx.notify();
    }

    pub(super) fn focus_files_pane(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rename) = &self.files_pane.rename {
            rename.input.update(cx, |input, cx| input.focus(window, cx));
        } else if matches!(self.side_pane.active, Some(SidePaneTab::File(_))) {
            self.files_pane.preview_focus.focus(window, cx);
        } else {
            // Also before the first scan: the pane carries this handle until
            // the tree is on screen, so focus is already there when it lands.
            self.files_pane.tree.update(cx, |tree, cx| tree.focus(window, cx));
        }
    }

    /// Open a file in the preview tab, or bring its own tab forward.
    pub(in crate::desktop::view) fn open_file(
        &mut self,
        rel_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file_at(rel_path, None, window, cx);
    }

    fn open_file_at(&mut self, rel_path: String, line: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.is_none() || self.modal_open() {
            return;
        }
        let path: Rc<str> = rel_path.into();
        let tab = SidePaneTab::File(path.clone());
        if !self.side_pane.tabs.contains(&tab)
            && let Some(previous) = self.files_pane.preview.replace(path.clone())
        {
            let _closed = self.files_pane.open_files.remove(&previous);
            self.side_pane.replace(&SidePaneTab::File(previous), &tab);
        }
        self.files_pane.error = None;
        self.load_file(&path, cx);
        if line.is_some()
            && let Some(open) = self.files_pane.open_files.get_mut(&path)
        {
            open.view_source = true;
            open.reveal = line;
            open.reveal_line(cx);
        }
        self.open_side_pane_tab(tab, window, cx);
    }

    /// Mark the file on screen in the tree. Called when a tab comes forward
    /// and not on every frame, so the arrow keys can still walk the tree.
    pub(in crate::desktop::view) fn follow_active_file(&mut self, cx: &mut Context<Self>) {
        if let Some(SidePaneTab::File(path)) = self.side_pane.active.clone() {
            self.files_pane.reveal_in_tree(&path, cx);
        }
    }

    /// Follow a file link from the conversation, a plan, or another file.
    pub(in crate::desktop::view) fn open_file_link(
        &mut self,
        link: &OpenFileLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = Path::new(&link.path);
        let inside = if path.is_absolute() {
            self.workspace.as_ref().and_then(|workspace| path.strip_prefix(workspace).ok())
        } else {
            Some(path)
        };
        match inside.and_then(Path::to_str).filter(|path| !path.is_empty()) {
            Some(path) => self.open_file_at(path.to_owned(), link.line, window, cx),
            None => notifications::file_outside_workspace(window, cx),
        }
    }

    /// Start reading `path` unless its tab already holds it.
    fn load_file(&mut self, path: &Rc<str>, cx: &mut Context<Self>) {
        let Some(workspace) = self
            .workspace
            .clone()
            .filter(|_| !self.files_pane.open_files.contains_key(path))
        else {
            return;
        };
        let task = self.read_open_file(workspace, path.clone(), cx);
        let _new = self.files_pane.open_files.insert(
            path.clone(),
            OpenFile {
                content: OpenFileContent::Loading,
                view_source: false,
                reveal: None,
                _task: task,
            },
        );
    }

    /// Give the preview tab to the file it shows.
    pub(in crate::desktop::view) fn keep_file_open(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.files_pane.preview.take_if(|preview| &**preview == path).is_some() {
            cx.notify();
        }
    }

    pub(in crate::desktop::view) fn show_in_file_tree(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files_pane.reveal_in_tree(path, cx);
        self.open_side_pane_tab(SidePaneTab::Files, window, cx);
    }

    /// Drop the tabs of a workspace the window has left.
    pub(in crate::desktop::view) fn close_all_files(&mut self) {
        let open: Vec<_> = self.side_pane.file_paths().cloned().collect();
        for path in open {
            let _closed = self.side_pane.close(&SidePaneTab::File(path));
        }
    }

    /// Read `path` for the open file. Dropping the task drops the result, so
    /// replacing or closing the file needs no other check.
    fn read_open_file(&self, workspace: PathBuf, path: Rc<str>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |view, cx| {
            let read_path = path.to_string();
            let preview = cx
                .background_spawn(async move {
                    files::read_preview(&workspace, &read_path).map(|preview| match preview {
                        // Splitting the lines is part of the work too.
                        FilePreview::Text { text, truncated } => {
                            let file = DiffFile::unchanged(read_path, &text);
                            (Some((file, SharedString::from(text))), None, truncated)
                        }
                        FilePreview::Image(image) => (None, Some(image), false),
                    })
                })
                .await;
            let _updated = view.update(cx, |view, cx| {
                let content = match preview {
                    Some((Some((file, new_text)), _, truncated)) => {
                        if let Some(OpenFile {
                            content: OpenFileContent::Text { viewer, text, truncated: shown },
                            ..
                        }) = view.files_pane.open_files.get_mut(&path)
                        {
                            *shown = truncated;
                            *text = new_text;
                            viewer.update(cx, |viewer, cx| replace_text(viewer, file, cx));
                            cx.notify();
                            return;
                        }
                        let preferences = view.preferences.diff.clone();
                        let viewer = cx.new(|cx| new_diff_state(vec![file], DiffMode::Unified, &preferences, cx));
                        OpenFileContent::Text { viewer, text: new_text, truncated }
                    }
                    Some((None, Some(image), _)) => OpenFileContent::Image(image),
                    _ => OpenFileContent::Unavailable,
                };
                if let Some(open) = view.files_pane.open_files.get_mut(&path) {
                    open.content = content;
                    open.reveal_line(cx);
                    cx.notify();
                }
            });
        })
    }

    fn open_selected_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.files_pane.selected_path(cx) else {
            return;
        };
        if !self.files_pane.directories.contains(&path) {
            self.open_file(path, window, cx);
        } else if self.files_pane.hits.is_none() {
            // Kit's tree expands with the arrows only.
            if !self.files_pane.expanded.remove(&path) {
                let _inserted = self.files_pane.expanded.insert(path);
            }
            self.files_pane.rebuild_tree(None, cx);
            cx.notify();
        }
    }

    pub(in crate::desktop::view) fn absolute_file_path(&self, rel_path: &str) -> Option<PathBuf> {
        self.workspace.as_ref().map(|workspace| workspace.join(rel_path))
    }

    pub(in crate::desktop::view) fn mention_file(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mention) = vtcode_commons::at_pattern::file_mention_token(rel_path) else {
            return;
        };
        let draft = self.composer_panel.composer.read(cx).value().to_string();
        let gap = if draft.is_empty() || draft.ends_with(char::is_whitespace) {
            ""
        } else {
            " "
        };
        self.uncover_conversation(window, cx);
        self.replace_composer_text(format!("{draft}{gap}{} ", mention.trim_end()), window, cx);
        self.focus_composer(window, cx);
    }

    pub(in crate::desktop::view) fn open_file_externally(&mut self, rel_path: String, cx: &mut Context<Self>) {
        let app = self.preferences.file_open_destination().external_editor();
        self.open_file_in(rel_path, app, cx);
    }

    /// Where a file can be opened on this Mac.
    pub(in crate::desktop::view) fn file_destinations(&self) -> Vec<FileOpenDestination> {
        FileOpenDestination::offered(self.preferences.file_open_destination(), &self.files_pane.installed_apps)
    }

    pub(in crate::desktop::view) fn open_file_in(
        &mut self,
        rel_path: String,
        app: ExternalEditor,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        self.files_pane.error = None;
        self.files_pane.launch = Some(cx.spawn(async move |view, cx| {
            let result = cx
                .background_spawn(async move { files::open_file(&workspace, &rel_path, app) })
                .await;
            let _updated = view.update(cx, |view, cx| {
                match view.side_pane.active {
                    Some(SidePaneTab::Files | SidePaneTab::File(_)) if view.side_pane_shown() => {
                        view.files_pane.error = result.err();
                    }
                    // Asked for from the conversation or a diff.
                    _ => view.error = result.err().or(view.error.take()),
                }
                cx.notify();
            });
        }));
    }

    fn start_file_rename(&mut self, rel_path: String, window: &mut Window, cx: &mut Context<Self>) {
        // The running one reports its result through this form.
        if self.files_pane.rename.as_ref().is_some_and(|rename| rename.pending) {
            return;
        }
        let name = file_name(&rel_path).to_owned();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => view.commit_file_rename(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.files_pane.rename = Some(FileRename {
            rel_path,
            input,
            error: None,
            pending: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn cancel_file_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files_pane.rename.take_if(|rename| !rename.pending).is_some() {
            self.focus_files_pane(window, cx);
            cx.notify();
        }
    }

    fn commit_file_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(workspace), Some(rename)) = (self.workspace.clone(), self.files_pane.rename.as_mut()) else {
            return;
        };
        if rename.pending {
            return;
        }
        let name = rename.input.read(cx).value().to_string();
        if name == file_name(&rename.rel_path) {
            self.cancel_file_rename(window, cx);
            return;
        }
        if let Err(error) = files::validated_file_name(&name) {
            rename.error = Some(error);
            cx.notify();
            return;
        }
        rename.pending = true;
        rename.error = None;
        let rel_path = rename.rel_path.clone();
        cx.notify();
        // Detached: the write cannot be taken back, so its result has to land
        // even after the user moves on.
        cx.spawn_in(window, async move |view, cx| {
            let (root, path) = (workspace.clone(), rel_path.clone());
            let outcome = cx
                .background_spawn(async move { files::rename_entry(&root, &path, &name) })
                .await;
            let _updated = view.update_in(cx, |view, window, cx| {
                if view.workspace.as_ref() == Some(&workspace) {
                    view.finish_file_rename(&rel_path, outcome, window, cx);
                }
            });
        })
        .detach();
    }

    pub(in crate::desktop::view) fn finish_file_rename(
        &mut self,
        old: &str,
        outcome: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            Ok(new) => {
                self.files_pane.rename = None;
                self.files_pane.expanded = std::mem::take(&mut self.files_pane.expanded)
                    .into_iter()
                    .map(|path| rebased_path(old, &new, &path).unwrap_or(path))
                    .collect();
                self.rebase_open_files(old, &new);
                self.rebase_attachments(old, &new);
                // The user may have moved on while the disk was busy.
                if self.side_pane_contains_focus(window, cx) {
                    self.focus_files_pane(window, cx);
                }
                self.refresh_files(Some(new), cx);
            }
            Err(error) => {
                if let Some(rename) = self.files_pane.rename.as_mut() {
                    rename.pending = false;
                    rename.error = Some(error);
                } else {
                    self.files_pane.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    /// Move the tabs of a renamed file, or of everything in a renamed folder.
    fn rebase_open_files(&mut self, old: &str, new: &str) {
        let open: Vec<_> = self.side_pane.file_paths().cloned().collect();
        for path in open {
            let Some(moved) = rebased_path(old, new, &path).map(Rc::<str>::from) else {
                continue;
            };
            self.side_pane
                .replace(&SidePaneTab::File(path.clone()), &SidePaneTab::File(moved.clone()));
            if self.files_pane.preview.as_ref() == Some(&path) {
                self.files_pane.preview = Some(moved.clone());
            }
            if let Some(content) = self.files_pane.open_files.remove(&path) {
                let _none = self.files_pane.open_files.insert(moved, content);
            }
        }
        self.save_preferences();
    }

    /// Keep attachments pointing at a renamed file: composer chips, drafts
    /// waiting to send, and their thumbnails all key on the path.
    fn rebase_attachments(&mut self, old: &str, new: &str) {
        let drafts = [
            &mut self.submissions.pending_submission,
            &mut self.submissions.accepted_submission,
            &mut self.submissions.first_submission,
            &mut self.submissions.retained_submission,
        ]
        .into_iter()
        .flatten()
        .flat_map(|draft| draft.attachments.iter_mut());
        for attachment in self.attachment_panel.attachments.iter_mut().chain(drafts) {
            if let Some(path) = rebased_path(old, new, &attachment.path) {
                attachment.path = path;
            }
        }
        let thumbnails = &mut self.attachment_panel.attachment_thumbnails;
        *thumbnails = std::mem::take(thumbnails)
            .into_iter()
            .map(|(path, image)| (rebased_path(old, new, &path).unwrap_or(path), image))
            .collect();
    }

    fn confirm_delete_file(&self, rel_path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        prompt_confirm::spawn_destructive_confirm(
            rust_i18n::t!("app.side_pane.delete_title", name = file_name(&rel_path)).to_string(),
            rust_i18n::t!("app.side_pane.delete_detail").to_string(),
            rust_i18n::t!("app.side_pane.delete_action").to_string(),
            rust_i18n::t!("app.side_pane.rename_cancel").to_string(),
            window,
            cx,
            move |view, window, cx| view.delete_file_after_confirm(workspace, rel_path, window, cx),
        );
    }

    /// Split from the native prompt, which a headless test cannot answer.
    pub(in crate::desktop::view) fn delete_file_after_confirm(
        &mut self,
        workspace: PathBuf,
        rel_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The prompt may outlive a workspace switch.
        if self.workspace.as_ref() != Some(&workspace) {
            return;
        }
        #[cfg(test)]
        let trash = self.files_pane.test_trash.clone();
        cx.spawn_in(window, async move |view, cx| {
            let (root, path) = (workspace.clone(), rel_path.clone());
            let outcome = cx
                .background_spawn(async move {
                    #[cfg(test)]
                    if let Some(trash) = trash {
                        return files::trash_entry_into(&root, &path, &trash);
                    }
                    files::trash_entry(&root, &path)
                })
                .await;
            let _updated = view.update_in(cx, |view, window, cx| {
                if view.workspace.as_ref() != Some(&workspace) {
                    return;
                }
                match outcome {
                    Ok(()) => {
                        let had_focus = view.side_pane_contains_focus(window, cx);
                        let gone: Vec<_> = view
                            .side_pane
                            .file_paths()
                            .filter(|path| rebased_path(&rel_path, "", path).is_some())
                            .cloned()
                            .collect();
                        for path in &gone {
                            view.release_side_pane_tab(&SidePaneTab::File(path.clone()));
                        }
                        if !gone.is_empty() {
                            view.save_preferences();
                            // The user may have moved on while the disk was busy.
                            if had_focus {
                                view.focus_side_pane_content(window, cx);
                            }
                        }
                        view.refresh_files(None, cx);
                    }
                    Err(error) => {
                        view.files_pane.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Leave the innermost view inside the pane: a rename, a file opened from
    /// the tree, a full output, or an agent's transcript. Only while the pane
    /// has focus, because it is not modal and Escape elsewhere belongs to the
    /// conversation.
    pub(in crate::desktop::view) fn side_pane_go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.current_route() != Route::Workspace || !self.side_pane_contains_focus(window, cx) {
            return false;
        }
        match &self.side_pane.active {
            Some(SidePaneTab::Files | SidePaneTab::File(_)) if self.files_pane.rename.is_some() => {
                self.cancel_file_rename(window, cx);
            }
            // The file keeps its tab. Without the tree there is nothing to go
            // back to, and Escape keeps its usual meaning.
            Some(SidePaneTab::File(_)) if self.side_pane.tabs.contains(&SidePaneTab::Files) => {
                self.open_side_pane_tab(SidePaneTab::Files, window, cx);
            }
            Some(SidePaneTab::Activity) if self.output_viewer.is_some() => self.close_output_viewer(window, cx),
            Some(SidePaneTab::Activity) if self.activity.agent.is_some() => self.close_agent_view(window, cx),
            _ => return false,
        }
        true
    }
}

/// Show newer text in an open file, keeping the reader's place. Most rereads
/// find nothing new and leave the selection alone.
fn replace_text(viewer: &mut DiffState, file: DiffFile, cx: &mut Context<DiffState>) {
    let unchanged = viewer.files().first().is_some_and(|shown| {
        shown.path() == file.path()
            && shown
                .source_lines()
                .map(|(_, text)| text)
                .eq(file.source_lines().map(|(_, text)| text))
    });
    if unchanged {
        return;
    }
    let top = viewer.top_visible_line(DiffSide::Modified);
    viewer.set_files([file], cx);
    if let Some(top) = top {
        viewer.scroll_to_line(top, cx);
    }
}
