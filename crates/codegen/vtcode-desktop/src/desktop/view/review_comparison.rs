//! What a Git review compares, and the searchable list that picks it.

use super::*;
use vtcode_desktop_protocol::{WorkspaceReviewComparison, WorkspaceReviewRefsParams, WorkspaceReviewRefsResult};

/// Branches and commits read when the picker last opened.
#[derive(Default)]
pub(super) struct ReviewRefs {
    /// The list being read.
    pending: Option<String>,
    list: Option<WorkspaceReviewRefsResult>,
    failed: bool,
}

fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

impl ReviewRefs {
    /// A comparison in the reader's words.
    pub(super) fn label(&self, comparison: &WorkspaceReviewComparison) -> String {
        match comparison {
            WorkspaceReviewComparison::Uncommitted => "Uncommitted changes".to_owned(),
            WorkspaceReviewComparison::Branch { name } => format!("Since {name}"),
            WorkspaceReviewComparison::Commit { id } => {
                let commits = self.list.iter().flat_map(|list| &list.commits);
                match commits.into_iter().find(|commit| commit.id == *id) {
                    Some(commit) => format!("{} {}", short_id(id), commit.subject),
                    None => format!("Commit {}", short_id(id)),
                }
            }
        }
    }

    fn palette_groups(&self) -> Vec<(String, Vec<PaletteCommand>)> {
        let select = |label: String, comparison| command(label, PaletteAction::SelectReviewComparison(comparison));
        let mut uncommitted =
            select(self.label(&WorkspaceReviewComparison::Uncommitted), WorkspaceReviewComparison::Uncommitted);
        uncommitted.description = Some(
            if self.pending.is_some() && self.list.is_none() {
                "Reading branches and commits…"
            } else if self.failed {
                "Branches and commits could not be read"
            } else {
                "The working tree against the last commit"
            }
            .into(),
        );
        let mut groups = vec![("Working tree".to_owned(), vec![uncommitted])];
        let Some(list) = &self.list else {
            return groups;
        };
        let heading = |name: &str, count: usize, cut: bool| {
            if cut {
                format!("{name} (newest {count})")
            } else {
                name.to_owned()
            }
        };
        groups.push((
            heading("Changes since a branch", list.branches.len(), list.branches_truncated),
            list.branches
                .iter()
                // Nothing diverges from the current branch.
                .filter(|branch| !branch.current)
                .map(|branch| {
                    select(branch.name.clone(), WorkspaceReviewComparison::Branch { name: branch.name.clone() })
                })
                .collect(),
        ));
        groups.push((
            heading("Changes in a commit", list.commits.len(), list.commits_truncated),
            list.commits
                .iter()
                .map(|commit| {
                    let mut entry = select(
                        if commit.subject.is_empty() {
                            short_id(&commit.id).to_owned()
                        } else {
                            commit.subject.clone()
                        },
                        WorkspaceReviewComparison::Commit { id: commit.id.clone() },
                    );
                    entry.description = Some(short_id(&commit.id).to_owned().into());
                    entry.keywords = vec![commit.id.clone()];
                    entry
                })
                .collect(),
        ));
        groups
    }
}

impl DesktopView {
    /// Offer what the review can compare. The list is read again each time;
    /// what the last one showed stays until it arrives.
    pub(super) fn open_review_comparison_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.toggle_palette_kind(PaletteKind::ReviewComparison, window, cx) {
            return;
        }
        let Some(review) = self.review_screen.workspace_review.as_mut() else {
            return;
        };
        let request_id = uuid_like_id();
        review.refs.failed = false;
        review.refs.pending = Some(request_id.clone());
        let params = json!(WorkspaceReviewRefsParams { request_id });
        if !self.request(protocol::method::WORKSPACE_REVIEW_REFS, params) {
            self.fail_review_refs();
        }
        let groups = self.review_comparison_groups();
        self.show_palette(PaletteKind::ReviewComparison, groups, window, cx);
    }

    fn review_comparison_groups(&self) -> Vec<(String, Vec<PaletteCommand>)> {
        self.review_screen
            .workspace_review
            .as_ref()
            .map(|review| review.refs.palette_groups())
            .unwrap_or_default()
    }

    fn refresh_review_comparison_palette(&mut self) {
        if self.palette_open_for(&[PaletteKind::ReviewComparison]) {
            self.palette_panel.palette_groups = share_palette_commands(self.review_comparison_groups());
        }
    }

    pub(super) fn accept_review_refs(&mut self, result: WorkspaceReviewRefsResult) {
        let Some(review) = self.review_screen.workspace_review.as_mut().filter(|review| {
            review.refs.pending.as_ref() == Some(&result.request_id) && review.workspace == result.workspace
        }) else {
            return;
        };
        review.refs.pending = None;
        review.refs.list = Some(result);
        self.refresh_review_comparison_palette();
    }

    /// Whether the branch list still waits for the answer to `request_id`. The
    /// picker asks again each time it opens, so an older answer can come late.
    pub(super) fn is_review_refs_request(&self, request_id: &str) -> bool {
        self.review_screen
            .workspace_review
            .as_ref()
            .is_some_and(|review| review.refs.pending.as_deref() == Some(request_id))
    }

    /// End the pending branch list, if there is one, without an answer.
    pub(super) fn fail_review_refs(&mut self) {
        if let Some(review) = self.review_screen.workspace_review.as_mut()
            && review.refs.pending.take().is_some()
        {
            review.refs.failed = true;
            self.refresh_review_comparison_palette();
        }
    }

    /// Capture `comparison`. Choosing one is asking for it.
    pub(super) fn select_review_comparison(&mut self, comparison: WorkspaceReviewComparison, cx: &mut Context<Self>) {
        let Some(review) = self.review_screen.workspace_review.as_mut().filter(|review| !review.pending) else {
            return;
        };
        review.compare = comparison;
        self.review_screen.stands_in_for = None;
        self.refresh_workspace_review(cx);
    }

    /// Leave whitespace-only changes out of Git reviews, or show them.
    pub(super) fn set_review_hide_whitespace(&mut self, hide: bool, cx: &mut Context<Self>) {
        self.preferences.diff.set_hide_whitespace(hide);
        self.preferences.save();
        if self
            .review_screen
            .workspace_review
            .as_ref()
            .is_some_and(|review| review.snapshot.is_some())
        {
            self.refresh_workspace_review(cx);
        }
        cx.notify();
    }
}
