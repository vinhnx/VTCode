//! Worktree reconciliation: diff, verify, merge.
//!
//! After a worktree-isolated subagent finishes, the `WorktreeReconciler`
//! captures the branch diff, asks a [`DiffVerifier`]
//! to approve or reject it, and merges approved changes back into the main
//! branch.

use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};

use super::worktree::git_command_at;
use super::{DiffVerifier, WorktreeManager};

/// A branch or revision that is safe to pass as one Git argv value.
///
/// Refs flow verbatim into `git diff/log/merge` argv, where a leading `-`
/// parses as a flag (`--output=` is a file-write primitive). Parsing once at
/// the boundary keeps every internal Git helper within that invariant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GitRef<'a>(&'a str);

impl<'a> GitRef<'a> {
    fn parse(value: &'a str, role: &str) -> Result<Self> {
        let bad = value.is_empty()
            || value == "."
            || value.starts_with('-')
            || value.starts_with('/')
            || value.starts_with("./")
            || value.contains("..")
            || value.ends_with('/')
            || value.ends_with(".lock")
            || value.chars().any(|c| c.is_whitespace() || c.is_control())
            || value.chars().any(|c| matches!(c, ':' | '?' | '*' | '[' | '~' | '^' | '\\'));
        if bad {
            return Err(anyhow!("invalid git {role}: {value:?}"));
        }
        Ok(Self(value))
    }

    fn as_str(&self) -> &'a str {
        self.0
    }
}

// ─── ReconcileResult ────────────────────────────────────────────────────────

/// Outcome of a reconcile cycle.
#[derive(Debug, Clone)]
pub struct ReconcileResult {
    /// Whether the verifier approved the change.
    pub approved: bool,
    /// Whether the branch was successfully merged into main.
    pub merged: bool,
    /// Concrete issues identified by the verifier (empty if approved).
    pub issues: Vec<String>,
    /// Free-text reasoning from the verifier or error description.
    pub reasoning: String,
}

// ─── WorktreeReconciler ─────────────────────────────────────────────────────

/// Orchestrates the diff → verify → merge cycle for a completed worktree.
///
/// The reconciler is internal infrastructure: git runs through the shared
/// handle-bound `git_command_at` helper (same as `WorktreeManager`), and
/// every ref input is validated before reaching argv.
pub struct WorktreeReconciler {
    workspace_root: PathBuf,
    main_branch: String,
}

impl WorktreeReconciler {
    /// Create a reconciler for the given workspace.
    ///
    /// `main_branch` defaults to `"main"` if empty.
    pub fn new(workspace_root: impl Into<PathBuf>, main_branch: &str) -> Self {
        Self {
            workspace_root: workspace_root.into(),
            main_branch: if main_branch.is_empty() {
                "main".to_string()
            } else {
                main_branch.to_string()
            },
        }
    }

    /// The branch name for a given worktree name (convention: `loop/{name}`).
    pub fn branch_name(worktree_name: &str) -> String {
        format!("loop/{worktree_name}")
    }

    // ── Git helpers ──────────────────────────────────────────────────────

    /// Run a `git diff` variant with extra args and return stdout.
    fn run_git_diff(&self, base: &GitRef<'_>, head: &GitRef<'_>, extra_args: &[&str]) -> Result<String> {
        let range = format!("{}...{}", base.as_str(), head.as_str());
        let mut args = vec!["diff"];
        args.extend_from_slice(extra_args);
        args.push(&range);

        let (_dir_handle, mut command) = git_command_at(&self.workspace_root)?;
        let output = command.args(&args).output().context("Failed to run git diff")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(anyhow!("git diff failed: {}", stderr.trim()));
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Run `git diff {base}...{head}` and return the unified diff text.
    pub fn git_diff(&self, base: &str, head: &str) -> Result<String> {
        let base = GitRef::parse(base, "base")?;
        let head = GitRef::parse(head, "head")?;
        self.run_git_diff(&base, &head, &[])
    }

    /// Run `git diff --name-only {base}...{head}` and return changed file paths.
    pub fn git_diff_name_only(&self, base: &str, head: &str) -> Result<Vec<PathBuf>> {
        let base = GitRef::parse(base, "base")?;
        let head = GitRef::parse(head, "head")?;
        self.git_diff_name_only_refs(&base, &head)
    }

    fn git_diff_name_only_refs(&self, base: &GitRef<'_>, head: &GitRef<'_>) -> Result<Vec<PathBuf>> {
        let stdout = self.run_git_diff(base, head, &["--name-only"])?;
        Ok(stdout
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| PathBuf::from(l.trim()))
            .collect())
    }

    /// Run `git diff --stat {base}...{head}` and return the summary text.
    pub fn git_diff_stat(&self, base: &str, head: &str) -> Result<String> {
        let base = GitRef::parse(base, "base")?;
        let head = GitRef::parse(head, "head")?;
        self.run_git_diff(&base, &head, &["--stat"])
    }

    fn branch_has_commits_refs(&self, base: &GitRef<'_>, head: &GitRef<'_>) -> Result<bool> {
        let range = format!("{}..{}", base.as_str(), head.as_str());
        let (_dir_handle, mut command) = git_command_at(&self.workspace_root)?;
        let output = command
            .args(["log", "--oneline", &range])
            .output()
            .context("Failed to run git log")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(anyhow!("git log failed: {}", stderr.trim()));
        }

        Ok(!output.stdout.is_empty())
    }

    /// Check whether a branch has any commits ahead of the base.
    pub fn branch_has_commits(&self, base: &str, head: &str) -> Result<bool> {
        let base = GitRef::parse(base, "base")?;
        let head = GitRef::parse(head, "head")?;
        self.branch_has_commits_refs(&base, &head)
    }

    fn git_merge_ref(&self, branch: &GitRef<'_>) -> Result<()> {
        // Try fast-forward first.
        let (_dir_handle, mut command) = git_command_at(&self.workspace_root)?;
        let ff_output = command
            .args(["merge", "--ff-only", branch.as_str()])
            .output()
            .context("Failed to run git merge --ff-only")?;

        if ff_output.status.success() {
            return Ok(());
        }

        // Fall back to standard merge.
        let (_dir_handle, mut command) = git_command_at(&self.workspace_root)?;
        let output = command
            .args(["merge", branch.as_str()])
            .output()
            .context("Failed to run git merge")?;

        if !output.status.success() {
            // Abort the failed merge to leave the repo clean.
            let (_dir_handle, mut command) = git_command_at(&self.workspace_root)?;
            let abort_output = command.args(["merge", "--abort"]).output();
            match abort_output {
                Ok(o) if !o.status.success() => {
                    tracing::warn!(
                        stderr = %String::from_utf8_lossy(&o.stderr),
                        "git merge --abort failed; repo may be in a dirty state"
                    );
                }
                Err(e) => {
                    tracing::warn!(error = %e, "Failed to spawn git merge --abort");
                }
                _ => {}
            }
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(anyhow!("git merge failed: {}", stderr.trim()));
        }

        Ok(())
    }

    /// Merge a branch into the workspace. Prefers `--ff-only`; falls back
    /// to a standard merge if fast-forward is not possible.
    pub fn git_merge(&self, branch: &str) -> Result<()> {
        let branch = GitRef::parse(branch, "branch")?;
        self.git_merge_ref(&branch)
    }

    fn git_branch_delete_ref(&self, branch: &GitRef<'_>) -> Result<()> {
        let (_dir_handle, mut command) = git_command_at(&self.workspace_root)?;
        let output = command
            .args(["branch", "-d", branch.as_str()])
            .output()
            .context("Failed to run git branch -d")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(anyhow!("git branch -d failed: {}", stderr.trim()));
        }

        Ok(())
    }

    /// Delete a local branch (must be fully merged).
    pub fn git_branch_delete(&self, branch: &str) -> Result<()> {
        let branch = GitRef::parse(branch, "branch")?;
        self.git_branch_delete_ref(&branch)
    }

    /// Check whether a worktree working directory is clean (no uncommitted changes).
    pub fn is_worktree_clean(&self, worktree_path: &Path) -> Result<bool> {
        let (_dir_handle, mut command) = git_command_at(worktree_path)?;
        let output = command
            .args(["status", "--porcelain"])
            .output()
            .context("Failed to run git status")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(anyhow!("git status failed: {}", stderr.trim()));
        }

        Ok(output.stdout.is_empty())
    }

    // ── Core reconcile ───────────────────────────────────────────────────

    /// Reconcile a completed worktree: diff → verify → merge → cleanup.
    ///
    /// 1. Verify the worktree is clean.
    /// 2. Check the branch has commits ahead of main.
    /// 3. Capture the diff and changed files.
    /// 4. Ask `verifier` to approve or reject the diff.
    /// 5. If approved, merge the branch and clean up the worktree.
    /// 6. If rejected, return the result without merging.
    ///
    /// `verifier` receives `(diff_text, changed_files)` and returns a verdict.
    /// This decouples the reconciler from `SubagentController` to keep the git
    /// module free of subagent dependencies.
    pub fn reconcile(
        &self,
        worktree_name: &str,
        worktree_path: &Path,
        verifier: &(dyn DiffVerifier + Send + Sync),
    ) -> Result<ReconcileResult> {
        let branch_name = Self::branch_name(worktree_name);
        let branch = GitRef::parse(&branch_name, "branch")?;
        let main_branch = GitRef::parse(&self.main_branch, "base")?;

        // 1. Pre-flight: worktree must be clean.
        if !self.is_worktree_clean(worktree_path)? {
            return Ok(ReconcileResult {
                approved: false,
                merged: false,
                issues: vec!["Worktree has uncommitted changes".to_string()],
                reasoning: "Subagent did not commit all changes before completing.".to_string(),
            });
        }

        // 2. Check for commits.
        if !self.branch_has_commits_refs(&main_branch, &branch)? {
            return Ok(ReconcileResult {
                approved: true,
                merged: false,
                issues: Vec::new(),
                reasoning: "No commits on branch; nothing to merge.".to_string(),
            });
        }

        // 3. Capture diff.
        let diff_text = self.run_git_diff(&main_branch, &branch, &[])?;
        let changed_files = self.git_diff_name_only_refs(&main_branch, &branch)?;

        if diff_text.trim().is_empty() {
            return Ok(ReconcileResult {
                approved: true,
                merged: false,
                issues: Vec::new(),
                reasoning: "Empty diff; nothing to merge.".to_string(),
            });
        }

        // 4. Verify.
        let verdict = verifier.verify(&diff_text, &changed_files)?;
        let approved = verdict.approved;
        let issues = verdict.issues;
        let reasoning = verdict.reasoning;

        if !approved {
            return Ok(ReconcileResult { approved: false, merged: false, issues, reasoning });
        }

        // 5. Merge.
        self.git_merge_ref(&branch).context("Failed to merge approved branch")?;

        // 6. Cleanup: delete branch and remove worktree.
        if let Err(e) = self.git_branch_delete_ref(&branch) {
            tracing::warn!(error = %e, branch = %branch.as_str(), "Failed to delete branch after merge");
        }
        let wm = WorktreeManager::new(&self.workspace_root);
        if let Err(e) = wm.remove_disposable(worktree_name) {
            tracing::warn!(error = %e, worktree = %worktree_name, "Failed to remove worktree after merge");
        }

        Ok(ReconcileResult { approved: true, merged: true, issues, reasoning })
    }
}

// ─── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_name_format() {
        assert_eq!(WorktreeReconciler::branch_name("my-loop"), "loop/my-loop");
        assert_eq!(WorktreeReconciler::branch_name("test_1"), "loop/test_1");
    }

    #[test]
    fn reconciler_defaults_main_branch() {
        let r = WorktreeReconciler::new("/tmp/ws", "");
        assert_eq!(r.main_branch, "main");
    }

    #[test]
    fn reconciler_custom_main_branch() {
        let r = WorktreeReconciler::new("/tmp/ws", "develop");
        assert_eq!(r.main_branch, "develop");
    }

    #[test]
    fn git_ref_validation_accepts_branches_tags_and_shas() {
        for valid in ["main", "loop/worker-1", "feature/x", "v1.2.3", "abc123def456"] {
            assert_eq!(GitRef::parse(valid, "test").expect("valid ref accepted").as_str(), valid);
        }
    }

    #[test]
    fn git_ref_validation_rejects_flag_injection_and_traversal() {
        for invalid in [
            "",
            ".",
            "./x",
            "--output=x",
            "-h",
            "../escape",
            "a b",
            "a\tb",
            "a:b",
            "a?b",
            "a*b",
            "a~b",
            "a^b",
            "a.lock",
            "trail/",
        ] {
            assert!(GitRef::parse(invalid, "test").is_err(), "{invalid:?} must be rejected");
        }
    }

    #[test]
    fn reconcile_rejects_invalid_main_ref_before_running_git() {
        let reconciler = WorktreeReconciler::new("/path/that/does/not/exist", "--output=escape");
        let error = reconciler
            .reconcile("worker", Path::new("/path/that/does/not/exist"), &crate::git::HeuristicDiffVerifier)
            .expect_err("invalid main ref must fail before Git runs");

        assert!(error.to_string().contains("invalid git base"), "unexpected error: {error}");
    }

    #[cfg(unix)]
    mod integration {
        use super::super::WorktreeReconciler;
        use crate::git::{HeuristicDiffVerifier, WorktreeManager};
        use std::process::Command as ProcCommand;
        use tempfile::TempDir;
        use vtcode_commons::canonicalize;

        fn git(dir: &std::path::Path, args: &[&str]) {
            let output = ProcCommand::new("git").args(args).current_dir(dir).output().expect("spawn git");
            assert!(output.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&output.stderr));
        }

        fn commit_all(dir: &std::path::Path, message: &str) {
            git(dir, &["add", "."]);
            git(
                dir,
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "--quiet",
                    "-m",
                    message,
                ],
            );
        }

        fn init_repo() -> TempDir {
            let dir = TempDir::new().expect("temp dir");
            git(dir.path(), &["init", "--quiet", "-b", "main"]);
            std::fs::write(dir.path().join("README.md"), "seed\n").expect("write seed");
            commit_all(dir.path(), "seed");
            dir
        }

        #[test]
        fn reconcile_merges_benign_worktree_change() {
            let repo = init_repo();
            let root = canonicalize(repo.path()).expect("canonicalize repo");
            let manager = WorktreeManager::new(&root);
            let worktree_path = manager.create("loop-ok").expect("create");

            std::fs::write(worktree_path.join("feature.txt"), "benign\n").expect("write feature");
            commit_all(&worktree_path, "add feature");

            let reconciler = WorktreeReconciler::new(&root, "main");
            let result = reconciler
                .reconcile("loop-ok", &worktree_path, &HeuristicDiffVerifier)
                .expect("reconcile");

            assert!(result.approved, "benign diff must be approved: {:?}", result.issues);
            assert!(result.merged);
            assert_eq!(std::fs::read_to_string(root.join("feature.txt")).expect("read merged"), "benign\n");
        }

        #[test]
        fn reconcile_rejects_dangerous_worktree_change_without_merging() {
            let repo = init_repo();
            let root = canonicalize(repo.path()).expect("canonicalize repo");
            let manager = WorktreeManager::new(&root);
            let worktree_path = manager.create("loop-bad").expect("create");

            std::fs::write(worktree_path.join("cleanup.sh"), "rm -rf /tmp/build\n").expect("write script");
            commit_all(&worktree_path, "add cleanup");

            let reconciler = WorktreeReconciler::new(&root, "main");
            let result = reconciler
                .reconcile("loop-bad", &worktree_path, &HeuristicDiffVerifier)
                .expect("reconcile");

            assert!(!result.approved, "dangerous diff must be rejected");
            assert!(!result.merged);
            assert!(!result.issues.is_empty());
            assert!(!root.join("cleanup.sh").exists(), "rejected change must not reach main");
        }
    }
}
