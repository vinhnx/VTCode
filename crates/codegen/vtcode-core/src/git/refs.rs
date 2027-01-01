//! Name the branches and the commit that a repository has.

use anyhow::Result;
use std::path::Path;

use super::commit_files::{git_output, git_stdout};
use super::worktree::git_command_at;

const MAX_BRANCHES: usize = 40;

/// One line with the current branch, the current commit, and the branches, local
/// ones first. An error means that `root` is not in a readable repository.
pub(crate) fn describe_refs(root: &Path) -> Result<String> {
    let (_handle, mut command) = git_command_at(root)?;
    git_stdout(command.args(["rev-parse", "--git-dir"]))?;

    let (_handle, mut command) = git_command_at(root)?;
    let head = git_output(command.args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]))?;
    // A new or orphan branch has no commit, but other branches may.
    let commit = if head.status.success() {
        format!(" at commit {}", String::from_utf8_lossy(&head.stdout).trim())
    } else {
        ", which has no commits".to_owned()
    };

    // This one fails when no branch is checked out.
    let (_handle, mut command) = git_command_at(root)?;
    let branch = git_output(command.args(["symbolic-ref", "--quiet", "--short", "HEAD"]))?;
    let current = if branch.status.success() {
        format!("branch {}", String::from_utf8_lossy(&branch.stdout).trim())
    } else {
        "no branch".to_owned()
    };

    let limit = format!("--count={}", MAX_BRANCHES + 1);
    let (_handle, mut command) = git_command_at(root)?;
    // The short form keeps `heads/` where a tag has the same name.
    let listed = git_stdout(command.args([
        "for-each-ref",
        &limit,
        "--format=%(refname:short)",
        "refs/heads",
        "refs/remotes",
    ]))?;
    let listed = String::from_utf8_lossy(&listed);
    let names: Vec<&str> = listed.lines().take(MAX_BRANCHES).collect();
    let branches = if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    };
    let more = if listed.lines().count() > MAX_BRANCHES {
        " (more branches not listed)"
    } else {
        ""
    };
    Ok(format!("on {current}{commit}. Branches: {branches}{more}"))
}
