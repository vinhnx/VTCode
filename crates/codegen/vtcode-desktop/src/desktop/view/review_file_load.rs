//! Loading one file of a Git review that the size limit cut off. The rest of
//! the snapshot stays on screen; the file joins it when it arrives.

use super::*;
use crate::desktop::strings::i18n;
use gpui_kit::component::diff::{DiffFile as PatchFile, DiffParseOptions, DiffSide};
use std::collections::HashMap;
use vtcode_desktop_protocol::{WorkspaceReviewParams, WorkspaceReviewResult};

pub(super) struct ReviewFileLoad {
    pub(super) request_id: String,
    pub(super) path: String,
}

/// The files of a review patch, or `None` when there is nothing to show as a
/// diff. A patch past the size limit ends within a file. Git writes a type
/// change as two sections of one path, which show as one file.
pub(super) fn parse_review(patch: &str, truncated: bool) -> Option<Vec<PatchFile>> {
    let options = DiffParseOptions::new().truncated_hunks(truncated);
    let sections = PatchFile::parse_with(patch, options).ok()?;
    Some(PatchFile::join_sections(sections)).filter(|files| !files.is_empty())
}

impl DesktopView {
    /// Ask for the whole diff of `path`, compared as the snapshot was.
    pub(super) fn load_review_file(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(review) = self.review_screen.workspace_review.as_mut().filter(|review| !review.pending) else {
            return;
        };
        let Some(snapshot) = &review.snapshot else {
            return;
        };
        if review.file_load.as_ref().is_some_and(|load| load.path == path) {
            return;
        }
        let request_id = uuid_like_id();
        let params = WorkspaceReviewParams {
            include_untracked: snapshot.include_untracked,
            request_id: request_id.clone(),
            scope: Some(snapshot.scope.clone()),
            compare: snapshot.compare.clone(),
            ignore_whitespace: snapshot.ignore_whitespace,
            path: Some(path.clone()),
        };
        review.file_error = None;
        review.file_load = Some(ReviewFileLoad { request_id, path });
        if !self.request(protocol::method::WORKSPACE_REVIEW, json!(params)) {
            self.fail_review_file(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
        }
        cx.notify();
    }

    /// Whether `request_id` asked for one file rather than a snapshot.
    pub(super) fn is_review_file_load(&self, request_id: &str) -> bool {
        self.review_screen
            .workspace_review
            .as_ref()
            .and_then(|review| review.file_load.as_ref())
            .is_some_and(|load| load.request_id == request_id)
    }

    pub(super) fn fail_review_file(&mut self, error: String) {
        if let Some(review) = self.review_screen.workspace_review.as_mut()
            && let Some(load) = review.file_load.take()
        {
            review.file_error = Some(format!("{} could not be loaded. {error}", load.path));
        }
    }

    pub(super) fn accept_review_file(&mut self, result: WorkspaceReviewResult, cx: &mut Context<Self>) {
        let Some(review) = self.review_screen.workspace_review.as_mut().filter(|review| {
            review.workspace == result.workspace
                && review
                    .file_load
                    .as_ref()
                    .is_some_and(|load| load.request_id == result.request_id)
        }) else {
            return;
        };
        let (Some(viewer), Some(snapshot)) = (review.viewer.clone(), &review.snapshot) else {
            return;
        };
        let Some(patch) = &result.patch else {
            self.fail_review_file(result.note);
            return;
        };
        let Some(loaded) = parse_review(patch, result.truncated) else {
            self.fail_review_file("It no longer has changes to show; refresh the review.".to_owned());
            return;
        };
        let Some(ReviewFileLoad { path, .. }) = review.file_load.take() else {
            return;
        };
        let order: HashMap<&str, usize> = snapshot
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| (file.path.as_str(), index))
            .collect();
        let mut files: Vec<_> = viewer
            .read(cx)
            .files()
            .iter()
            .filter(|file| file.path().as_str() != path)
            .cloned()
            .collect();
        files.extend(loaded);
        // Files that Git does not track come last, as in the snapshot.
        files.sort_by_key(|file| order.get(file.path().as_str()).copied().unwrap_or(usize::MAX));
        let _new = review.loaded_files.insert(path.clone());
        review.file_error = result.truncated.then(|| format!("{path} is too large to show in full."));
        let still_shown = review.selected_file.as_ref() == Some(&path);
        viewer.update(cx, |viewer, cx| {
            let position = viewer
                .top_visible_line(DiffSide::Modified)
                .or_else(|| viewer.top_visible_line(DiffSide::Original));
            viewer.set_files(files, cx);
            if still_shown {
                viewer.scroll_to_file(&path, cx);
            } else if let Some(position) = position {
                viewer.scroll_to_line(position, cx);
            }
        });
        cx.notify();
    }
}
