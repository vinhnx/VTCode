//! Workspace review snapshots and MCP app-resource preview DTOs.

use serde::{Deserialize, Serialize};

/// Request one bounded MCP app-resource body for static preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAppReadParams {
    /// `ui://` URI to read.
    pub uri: String,
    /// Opaque client identity used to reject superseded reads.
    pub request_id: String,
}

/// One bounded MCP app-resource body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAppReadResult {
    /// URI that was read.
    pub uri: String,
    /// Echoed request identity.
    pub request_id: String,
    /// MIME type of the first text block, when the server provides one.
    pub mime_type: Option<String>,
    /// Bounded body bytes; empty when the resource has no text block.
    pub body: String,
    /// Total body bytes available across text blocks.
    pub total_bytes: u64,
    /// Whether the body was truncated to [`MAX_MCP_APP_BODY_BYTES`].
    pub truncated: bool,
}

/// What a workspace review compares.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WorkspaceReviewComparison {
    /// The working tree with HEAD.
    #[default]
    Uncommitted,
    /// The working tree with its merge base with a local branch.
    Branch {
        /// Exact branch name, without `refs/heads/`.
        name: String,
    },
    /// One commit with its first parent.
    Commit {
        /// Full object id.
        id: String,
    },
}

/// Request identity for one bounded read-only Git snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceReviewParams {
    /// Include bounded previews of non-ignored untracked regular text files.
    #[serde(default)]
    pub include_untracked: bool,
    /// Opaque client identity used to reject superseded captures.
    pub request_id: String,
    /// Optional directory within the selected workspace; empty means the root.
    #[serde(default)]
    pub scope: Option<String>,
    /// What to compare; the working tree with HEAD by default.
    #[serde(default)]
    pub compare: WorkspaceReviewComparison,
    /// Leave out changes that are only whitespace.
    #[serde(default)]
    pub ignore_whitespace: bool,
    /// Capture only this file, named as the patch and `files` name it.
    #[serde(default)]
    pub path: Option<String>,
}

/// Line counts of one changed file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceReviewFile {
    /// Repository path.
    pub path: String,
    /// Added lines; absent for a binary file.
    #[serde(default)]
    pub additions: Option<u64>,
    /// Deleted lines; absent for a binary file.
    #[serde(default)]
    pub deletions: Option<u64>,
}

/// Current Git preview; separate from historical agent-attributed changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceReviewResult {
    /// Whether untracked previews were requested for this capture.
    #[serde(default)]
    pub include_untracked: bool,
    /// Canonical workspace-relative directory captured by this snapshot.
    #[serde(default)]
    pub scope: String,
    /// Echoed request identity.
    pub request_id: String,
    /// Canonical service workspace.
    pub workspace: String,
    /// Capture timestamp.
    pub captured_at: String,
    /// Echoed comparison.
    #[serde(default)]
    pub compare: WorkspaceReviewComparison,
    /// Whether whitespace-only changes were left out.
    #[serde(default)]
    pub ignore_whitespace: bool,
    /// Echoed file, when only one was captured.
    #[serde(default)]
    pub path: Option<String>,
    /// Every changed tracked file, listed only when `truncated` is set for a
    /// capture of the whole scope. Load one that the patch lacks through
    /// [`WorkspaceReviewParams::path`].
    #[serde(default)]
    pub files: Vec<WorkspaceReviewFile>,
    /// Repository path of the workspace with a trailing slash; empty when they
    /// are the same folder. Paths in `patch` and `files` start with it.
    #[serde(default)]
    pub path_prefix: String,
    /// Redacted diff for the comparison.
    pub patch: Option<String>,
    /// Whether the preview omits content.
    pub truncated: bool,
    /// Scope or availability explanation.
    pub note: String,
}

/// Request the branches and commits a review can compare with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceReviewRefsParams {
    /// Opaque client identity used to reject superseded lists.
    pub request_id: String,
}

/// Local branches and recent commits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceReviewRefsResult {
    /// Echoed request identity.
    pub request_id: String,
    /// Canonical service workspace.
    pub workspace: String,
    /// Local branches, most recently committed first.
    pub branches: Vec<WorkspaceReviewBranch>,
    /// More local branches exist than are listed.
    #[serde(default)]
    pub branches_truncated: bool,
    /// Commits reachable from HEAD, newest first.
    pub commits: Vec<WorkspaceReviewCommit>,
    /// Older commits exist than are listed.
    #[serde(default)]
    pub commits_truncated: bool,
}

/// One local branch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceReviewBranch {
    /// Name without `refs/heads/`.
    pub name: String,
    /// Whether HEAD points at it.
    #[serde(default)]
    pub current: bool,
}

/// One commit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceReviewCommit {
    /// Full object id.
    pub id: String,
    /// Redacted first line of the message.
    pub subject: String,
    /// Committer time in Unix seconds.
    pub committed_at: i64,
}

/// Maximum MCP app-resource body returned by one `mcp/app/read` call.
pub const MAX_MCP_APP_BODY_BYTES: usize = 64 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_comparisons_name_their_kind() {
        for (comparison, wire) in [
            (WorkspaceReviewComparison::Uncommitted, serde_json::json!({"kind": "uncommitted"})),
            (
                WorkspaceReviewComparison::Branch { name: "main".into() },
                serde_json::json!({"kind": "branch", "name": "main"}),
            ),
            (
                WorkspaceReviewComparison::Commit { id: "ab12".into() },
                serde_json::json!({"kind": "commit", "id": "ab12"}),
            ),
        ] {
            assert_eq!(serde_json::to_value(&comparison).unwrap(), wire);
            assert_eq!(serde_json::from_value::<WorkspaceReviewComparison>(wire).unwrap(), comparison);
        }
        assert!(serde_json::from_value::<WorkspaceReviewComparison>(serde_json::json!({"kind": "range"})).is_err());
    }
}
