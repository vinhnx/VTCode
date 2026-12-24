//! The checked-out branch, read from the git directory.

use std::fs;
use std::path::Path;

/// Parent directories searched for a repository. Git itself has no limit; this
/// only stops a pathological mount.
const MAX_REPOSITORY_DEPTH: usize = 32;

/// The branch checked out in `workspace`, or a short commit hash when HEAD is
/// detached. Reads the git directory directly, so it launches no process.
#[must_use]
pub fn git_branch(workspace: &Path) -> Option<String> {
    let current = workspace
        .ancestors()
        .take(MAX_REPOSITORY_DEPTH)
        .find(|dir| dir.join(".git").exists())?;
    let dot_git = current.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        // Worktrees and submodules store a pointer: `gitdir: <path>`.
        let pointer = fs::read_to_string(&dot_git).ok()?;
        current.join(pointer.strip_prefix("gitdir:")?.trim())
    };
    let head = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    if let Some(branch) = head.strip_prefix("ref: refs/heads/") {
        // A reftable repository keeps the real branch outside HEAD.
        return (branch != ".invalid").then(|| branch.to_owned());
    }
    (head.len() >= 7 && head.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| head.chars().take(7).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_follows_subfolders_worktrees_and_detached_heads() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        assert_eq!(git_branch(&root), None);
        fs::create_dir_all(root.join(".git/worktrees/side")).unwrap();
        fs::create_dir_all(root.join("crates/app")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/feat/side-pane\n").unwrap();
        assert_eq!(git_branch(&root.join("crates/app")).as_deref(), Some("feat/side-pane"));

        fs::write(root.join(".git/HEAD"), "ref: refs/heads/.invalid\n").unwrap();
        assert_eq!(git_branch(&root), None, "reftable keeps the branch elsewhere");

        fs::write(root.join(".git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
        assert_eq!(git_branch(&root).as_deref(), Some("0123456"));

        let side = root.join("side");
        fs::create_dir(&side).unwrap();
        fs::write(side.join(".git"), "gitdir: ../.git/worktrees/side\n").unwrap();
        fs::write(root.join(".git/worktrees/side/HEAD"), "ref: refs/heads/side\n").unwrap();
        assert_eq!(git_branch(&side).as_deref(), Some("side"));
    }
}
