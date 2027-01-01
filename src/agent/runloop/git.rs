use anyhow::{Context, Result};
use hashbrown::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::Path;
use std::path::PathBuf;
use vtcode_commons::canonicalize;
use vtcode_tui_runtime::ui::is_tui_mode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitStatusSummary {
    pub branch: String,
    pub dirty: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FileStat {
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CodeChangeDelta {
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirtyWorktreeStatus {
    Modified,
    Added,
    Deleted,
    TypeChanged,
    Unmerged,
}

impl DirtyWorktreeStatus {
    fn from_worktree_status(value: char) -> Option<Self> {
        match value {
            'M' => Some(Self::Modified),
            'A' => Some(Self::Added),
            'D' => Some(Self::Deleted),
            'T' => Some(Self::TypeChanged),
            'U' => Some(Self::Unmerged),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirtyWorktreeEntry {
    pub path: PathBuf,
    pub status: DirtyWorktreeStatus,
}

fn is_git_repo() -> bool {
    git_repo_check(None)
}

fn is_git_repo_at(workspace: &Path) -> bool {
    git_repo_check(Some(workspace))
}

/// Check whether `workspace` (or the current directory) is inside a git repository.
///
/// # Blocking
///
/// Spawns a `git rev-parse --git-dir` subprocess and blocks until it exits.
/// When called from an `async` context, wrap in
/// [`tokio::task::spawn_blocking`] to avoid stalling the runtime — see
/// `confirm_changes_with_git_diff` and `status_line::update_input_status_if_changed`
/// for the established pattern.
fn git_repo_check(workspace: Option<&Path>) -> bool {
    let mut cmd = std::process::Command::new("git");
    cmd.args(["rev-parse", "--git-dir"]);
    if let Some(workspace) = workspace {
        cmd.current_dir(workspace);
    }
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

pub(crate) fn normalize_workspace_path(workspace: &Path, path: &Path) -> PathBuf {
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        workspace.join(path)
    };
    canonicalize(&candidate).unwrap_or_else(|_| {
        candidate
            .parent()
            .and_then(|parent| canonicalize(parent).ok())
            .and_then(|parent| candidate.file_name().map(|name| parent.join(name)))
            .unwrap_or(candidate)
    })
}

pub(crate) use vtcode_commons::workspace_relative_display;

/// Collect modified/added/deleted worktree entries (excluding staged renames).
///
/// # Blocking
///
/// Spawns up to two `git` subprocesses (`git rev-parse`, `git status --porcelain`)
/// and blocks until they complete. When called from an `async` context, wrap in
/// [`tokio::task::spawn_blocking`] to avoid stalling the runtime.
pub(crate) fn git_dirty_worktree_entries(workspace: &Path) -> Result<Option<Vec<DirtyWorktreeEntry>>> {
    if !is_git_repo_at(workspace) {
        return Ok(None);
    }

    let output = std::process::Command::new("git")
        .args([
            "-c",
            "core.quotepath=off",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=no",
            "--ignore-submodules=all",
        ])
        .current_dir(workspace)
        .output()
        .with_context(|| format!("Failed to read git worktree state for {}", workspace.display()))?;

    if !output.status.success() {
        return Ok(None);
    }

    let mut records = output.stdout.split(|byte| *byte == 0).filter(|record| !record.is_empty());
    let mut entries = Vec::new();

    while let Some(record) = records.next() {
        if record.len() < 4 {
            continue;
        }

        let index_status = record[0] as char;
        let worktree_status = record[1] as char;
        let raw_path = String::from_utf8_lossy(&record[3..]).trim().to_string();
        if raw_path.is_empty() {
            continue;
        }

        if matches!(index_status, 'R' | 'C') {
            let _ = records.next();
            continue;
        }

        let Some(status) = DirtyWorktreeStatus::from_worktree_status(worktree_status) else {
            continue;
        };

        let path = normalize_workspace_path(workspace, Path::new(&raw_path));
        entries.push(DirtyWorktreeEntry { path, status });
    }

    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(Some(entries))
}

/// Snapshot per-file addition/deletion counts against HEAD via `git diff --numstat`.
///
/// # Blocking
///
/// Spawns up to two `git` subprocesses and blocks until they complete.
/// When called from an `async` context, wrap in
/// [`tokio::task::spawn_blocking`] — see `metrics::capture_code_change_snapshot`
/// for the established pattern.
pub(crate) fn git_working_tree_numstat_snapshot(workspace: &Path) -> Result<Option<HashMap<PathBuf, FileStat>>> {
    if !is_git_repo_at(workspace) {
        return Ok(None);
    }

    let output = std::process::Command::new("git")
        .args(["-c", "core.quotepath=off", "diff", "--numstat", "HEAD", "--"])
        .current_dir(workspace)
        .output()
        .with_context(|| format!("Failed to read git working tree numstat for {}", workspace.display()))?;

    if !output.status.success() {
        return Ok(None);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut snapshot = HashMap::new();

    for line in stdout.lines().filter(|line| !line.trim().is_empty()) {
        let mut parts = line.splitn(3, '\t');
        let additions_raw = parts.next().unwrap_or_default();
        let deletions_raw = parts.next().unwrap_or_default();
        let path_raw = parts.next().unwrap_or_default();
        if path_raw.is_empty() {
            continue;
        }

        let additions = additions_raw.parse::<u64>().unwrap_or(0);
        let deletions = deletions_raw.parse::<u64>().unwrap_or(0);
        snapshot.insert(PathBuf::from(path_raw), FileStat { additions, deletions });
    }

    Ok(Some(snapshot))
}

pub(crate) fn compute_session_code_change_delta(
    start: Option<&HashMap<PathBuf, FileStat>>,
    end: Option<&HashMap<PathBuf, FileStat>>,
) -> Option<CodeChangeDelta> {
    let (Some(start), Some(end)) = (start, end) else {
        return None;
    };

    let mut keys = HashSet::new();
    keys.extend(start.keys().cloned());
    keys.extend(end.keys().cloned());

    let mut delta = CodeChangeDelta::default();
    for key in keys {
        let start_stat = start.get(&key).copied().unwrap_or_default();
        let end_stat = end.get(&key).copied().unwrap_or_default();
        delta.additions = delta
            .additions
            .saturating_add(end_stat.additions.saturating_sub(start_stat.additions));
        delta.deletions = delta
            .deletions
            .saturating_add(end_stat.deletions.saturating_sub(start_stat.deletions));
    }

    Some(delta)
}

/// Summarise the current branch name and dirty flag.
///
/// # Blocking
///
/// Spawns **two** `git` subprocesses (`git rev-parse --abbrev-ref HEAD` and
/// `git status --porcelain`) and blocks until both complete. When called from
/// an `async` context, wrap in [`tokio::task::spawn_blocking`] to avoid
/// stalling the runtime — see `status_line::update_input_status_if_changed`
/// for the established pattern.
pub(crate) fn git_status_summary(workspace: &Path) -> Result<Option<GitStatusSummary>> {
    let branch_output = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(workspace)
        .output()
        .with_context(|| format!("Failed to read git branch for {}", workspace.display()))?;

    if !branch_output.status.success() {
        return Ok(None);
    }

    // `rev-parse` prints a bare `HEAD` when detached; the shared reader names
    // the commit, as the desktop does.
    let branch = vtcode_commons::git_branch::git_branch(workspace)
        .unwrap_or_else(|| String::from_utf8_lossy(&branch_output.stdout).trim().to_string());
    if branch.is_empty() {
        return Ok(None);
    }

    let status_output = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(workspace)
        .output()
        .with_context(|| format!("Failed to read git status for {}", workspace.display()))?;

    if !status_output.status.success() {
        return Ok(None);
    }

    let dirty = !String::from_utf8_lossy(&status_output.stdout).trim().is_empty();

    Ok(Some(GitStatusSummary { branch, dirty }))
}

pub(crate) async fn confirm_changes_with_git_diff(modified_files: &[String], skip_confirmations: bool) -> Result<bool> {
    if skip_confirmations {
        return Ok(true);
    }

    // The TUI has its own confirmation mechanisms, and prompting on stdout
    // would corrupt its display, so there is nothing to diff for.
    if is_tui_mode() {
        return Ok(true);
    }

    // Run blocking git repo check in a spawned blocking task
    let is_repo = tokio::task::spawn_blocking(is_git_repo)
        .await
        .context("Failed to spawn blocking git check")?;

    if !is_repo {
        tracing::debug!("Not in a git repository; skipping diff confirmation.");
        return Ok(true);
    }

    for file in modified_files {
        // Wrap blocking git diff command in spawn_blocking to avoid blocking the async runtime
        // See: https://tokio.rs/tokio/tutorial/select#the-select-macro
        let file_clone = file.clone();
        let output = tokio::task::spawn_blocking(move || {
            std::process::Command::new("git")
                .args(["diff", &file_clone])
                // Disable pager and force no-color to avoid encoding issues with external pagers
                .env("GIT_PAGER", "cat")
                .output()
        })
        .await
        .context("Failed to spawn blocking git diff")?
        .with_context(|| format!("Failed to run git diff for {file}"))?;

        let diff = String::from_utf8_lossy(&output.stdout);
        if !diff.is_empty() {
            println!("Changes to {file}:\n{diff}");
            print!("Apply these changes? (y/n): ");
            io::stdout().flush()?;
            let mut input = String::new();
            io::stdin().read_line(&mut input)?;
            if !input.trim().eq_ignore_ascii_case("y") {
                let file_clone = file.clone();
                tokio::task::spawn_blocking(move || {
                    std::process::Command::new("git").args(["checkout", "--", &file_clone]).status()
                })
                .await
                .context("Failed to spawn blocking git checkout")?
                .with_context(|| format!("Failed to revert {file}"))?;
                return Ok(false);
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{
        CodeChangeDelta, DirtyWorktreeStatus, FileStat, compute_session_code_change_delta,
        confirm_changes_with_git_diff, git_dirty_worktree_entries, normalize_workspace_path,
        workspace_relative_display,
    };
    use hashbrown::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use tempfile::TempDir;

    #[tokio::test]
    #[serial_test::serial]
    async fn diff_confirmation_runs_no_git_in_tui_mode() {
        struct RestoreTuiMode(bool);
        impl Drop for RestoreTuiMode {
            fn drop(&mut self) {
                vtcode_tui_runtime::ui::set_tui_mode(self.0);
            }
        }
        let _restore = RestoreTuiMode(vtcode_tui_runtime::ui::is_tui_mode());
        vtcode_tui_runtime::ui::set_tui_mode(true);

        // A NUL byte makes any attempted spawn with this path fail.
        let kept = confirm_changes_with_git_diff(&["bad\0path".to_string()], false).await;

        assert!(kept.expect("no git process may be spawned"));
    }

    #[test]
    fn session_code_change_delta_is_net_positive_only() {
        let mut start = HashMap::new();
        start.insert(PathBuf::from("src/a.rs"), FileStat { additions: 10, deletions: 5 });

        let mut end = HashMap::new();
        end.insert(PathBuf::from("src/a.rs"), FileStat { additions: 12, deletions: 8 });

        let delta = compute_session_code_change_delta(Some(&start), Some(&end));
        assert_eq!(delta, Some(CodeChangeDelta { additions: 2, deletions: 3 }));
    }

    #[test]
    fn session_code_change_delta_handles_new_and_reduced_files() {
        let mut start = HashMap::new();
        start.insert(PathBuf::from("src/preexisting.rs"), FileStat { additions: 20, deletions: 10 });

        let mut end = HashMap::new();
        end.insert(PathBuf::from("src/preexisting.rs"), FileStat { additions: 5, deletions: 2 });
        end.insert(PathBuf::from("src/new.rs"), FileStat { additions: 7, deletions: 1 });

        let delta = compute_session_code_change_delta(Some(&start), Some(&end));
        assert_eq!(delta, Some(CodeChangeDelta { additions: 7, deletions: 1 }));
    }

    #[test]
    fn session_code_change_delta_requires_both_snapshots() {
        assert_eq!(compute_session_code_change_delta(None, None), None);
    }

    fn init_repo() -> TempDir {
        let temp = TempDir::new().expect("temp dir");
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .args(args)
                .current_dir(temp.path())
                .status()
                .expect("git command");
            assert!(status.success(), "git command failed: {args:?}");
        };

        run(&["init"]);
        run(&["config", "user.name", "VT Code"]);
        run(&["config", "user.email", "vtcode@example.com"]);
        temp
    }

    #[test]
    fn workspace_display_prefers_relative_path() {
        let workspace = Path::new("/workspace");
        let path = Path::new("/workspace/docs/project/TODO.md");
        assert_eq!(workspace_relative_display(workspace, path), "docs/project/TODO.md");
    }

    #[test]
    fn normalize_workspace_path_canonicalizes_parent_for_missing_files() {
        let temp = TempDir::new().expect("temp dir");
        let normalized = normalize_workspace_path(temp.path(), Path::new("docs/missing.md"));
        assert_eq!(normalized, temp.path().join("docs/missing.md"));
    }

    #[test]
    fn dirty_worktree_entries_parse_modified_files() {
        let repo = init_repo();
        fs::create_dir_all(repo.path().join("docs/project")).expect("mkdir");
        fs::write(repo.path().join("docs/project/TODO.md"), "before\n").expect("write");

        let run = |args: &[&str]| {
            let status = Command::new("git")
                .args(args)
                .current_dir(repo.path())
                .status()
                .expect("git command");
            assert!(status.success(), "git command failed: {args:?}");
        };

        run(&["add", "."]);
        run(&["commit", "-m", "test: seed repo"]);

        fs::write(repo.path().join("docs/project/TODO.md"), "after\n").expect("write");
        let entries = git_dirty_worktree_entries(repo.path()).expect("entries").expect("git repo");

        assert_eq!(entries.len(), 1);
        assert_eq!(workspace_relative_display(repo.path(), &entries[0].path), "docs/project/TODO.md");
        assert_eq!(entries[0].status, DirtyWorktreeStatus::Modified);
    }
}
