//! Git worktree management for loop isolation.
//!
//! Provides `WorktreeManager` for creating, listing, and removing git worktrees
//! so that parallel loop runs cannot corrupt each other's working trees.
//! The `WorktreeReconciler` handles the diff → verify → merge cycle after
//! a worktree-isolated subagent completes.

mod commit_files;
pub mod reconciler;
mod refs;
pub mod verify;
mod workspace_diff;
pub mod worktree;

pub(crate) use commit_files::{commit_matching_workspace, write_commit_files};
pub use reconciler::{ReconcileResult, WorktreeReconciler};
pub(crate) use refs::describe_refs;
pub use verify::{DiffVerifier, HeuristicDiffVerifier, VerifyVerdict};
pub use workspace_diff::{
    ReviewBranch, ReviewCommit, ReviewComparison, ReviewFileTotals, ReviewRefs, WorkspaceReview,
    WorkspaceReviewRequest, capture_workspace_diff, capture_workspace_review, list_review_refs,
};
pub use worktree::{WorktreeInfo, WorktreeManager};
