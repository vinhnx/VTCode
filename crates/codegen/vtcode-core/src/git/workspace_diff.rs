//! Read-only, bounded current Git state, independent of agent attribution.
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use vtcode_memory::explanation::WorkspaceDiffSnapshot;

const MAX_DIFF_BYTES: usize = 8 * 1024;
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(2);

mod baseline;

struct GitOutput {
    text: String,
    truncated: bool,
    success: bool,
    exit_code: Option<i32>,
}

/// Capture tracked changes against HEAD without executing Git extensions.
/// An unborn branch uses its native-format empty tree; invalid Git/HEAD,
/// timeout, and I/O failures remain explicit in the snapshot.
pub async fn capture_workspace_diff(workspace: &Path) -> WorkspaceDiffSnapshot {
    let captured_at = chrono::Utc::now().to_rfc3339();
    let result = tokio::time::timeout(CAPTURE_TIMEOUT, read_diff(workspace)).await;
    let (diff, note) = match result {
        Ok(Ok(diff)) => {
            let note = format!(
                "Tracked changes {}; untracked files excluded. Ownership is not attributed to the agent.",
                diff.against
            );
            (Some(diff), note)
        }
        Ok(Err(error)) => (None, format!("Current Git diff unavailable: {error:#}")),
        Err(_) => (None, "Current Git diff unavailable: capture timed out".to_owned()),
    };
    WorkspaceDiffSnapshot {
        captured_at,
        truncated: diff.as_ref().is_some_and(|diff| diff.truncated),
        text: diff.map(|diff| diff.text),
        note: vtcode_commons::sanitizer::redact_secrets(note)
            .chars()
            .filter(|c| !c.is_control())
            .take(2048)
            .collect(),
    }
}

struct Diff {
    text: String,
    truncated: bool,
    /// Completes the sentence "Tracked changes ...".
    against: &'static str,
}

/// `git diff` of a fixed object id that runs no program from the configuration.
async fn read_diff(workspace: &Path) -> Result<Diff> {
    let workspace = vtcode_commons::canonicalize(workspace).context("resolve workspace for current Git state")?;
    let filter_overrides = filter_overrides(&workspace).await?;
    let baseline = baseline::resolve(&workspace).await?;
    let (_directory, mut command) = super::worktree::git_command_at(&workspace)?;
    configure_read_only(&mut command);
    for setting in &filter_overrides {
        command.args(["-c", setting]);
    }
    command.args([
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--color=never",
        &baseline.revision,
        "--",
        ".",
    ]);
    // Carry beyond the visible boundary before redacting split secrets.
    let output = read_output(command, MAX_DIFF_BYTES + 1024).await?;
    if !output.truncated && !output.success {
        bail!("Git or HEAD is unavailable for this workspace");
    }
    let mut truncated = output.truncated || output.text.len() > MAX_DIFF_BYTES;
    let mut text = vtcode_commons::sanitizer::redact_secrets(output.text);
    if text.len() > MAX_DIFF_BYTES {
        truncated = true;
        text.truncate(text.floor_char_boundary(MAX_DIFF_BYTES));
        // Half a line could read as another path or edit.
        if let Some(end) = text.rfind('\n') {
            text.truncate(end + 1);
        }
    }
    text.retain(|c| !c.is_control() || c == '\n' || c == '\t');
    Ok(Diff {
        text,
        truncated,
        against: if baseline.unborn {
            "against empty tree (unborn branch; no commits yet)"
        } else {
            "against HEAD"
        },
    })
}

/// Settings that turn off every configured clean/process filter. Git diff can
/// run them even with --no-textconv, so fail closed when inspection fails.
async fn filter_overrides(workspace: &Path) -> Result<Vec<String>> {
    let (_directory, mut config) = super::worktree::git_command_at(workspace)?;
    configure_read_only(&mut config);
    config.args(LIST_FILTERS);
    let filters = read_output(config, MAX_DIFF_BYTES).await?;
    if filters.truncated || !filters.success && !(filters.exit_code == Some(1) && filters.text.is_empty()) {
        bail!("Git filter configuration could not be safely inspected");
    }
    parse_filter_overrides(&filters.text)
}

/// `git` arguments that list the settings [`parse_filter_overrides`] reads. Git
/// exits with 1 when there are none.
pub(super) const LIST_FILTERS: [&str; 4] = [
    "config",
    "--null",
    "--get-regexp",
    r"^filter\..*\.(clean|process|required)$",
];

/// The `-c` values that turn off every filter `git` listed for [`LIST_FILTERS`].
pub(super) fn parse_filter_overrides(filters: &str) -> Result<Vec<String>> {
    filters
        .split('\0')
        .filter(|record| !record.is_empty())
        .map(|record| {
            let (key, _) = record.split_once('\n').context("invalid Git filter configuration")?;
            if key.len() > 256 || !key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
                bail!("Git filter name cannot be safely overridden");
            }
            Ok(format!("{key}={}", if key.ends_with(".required") { "false" } else { "" }))
        })
        .collect()
}

fn configure_read_only(command: &mut std::process::Command) {
    command.env_clear();
    for key in ["PATH", "SystemRoot"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        // Read-only review must not refresh and rewrite the index stat cache.
        .env("GIT_OPTIONAL_LOCKS", "0")
        // A partial clone must not fetch: that runs configured transports.
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "diff.autoRefreshIndex=false",
            // Show file names as they are.
            "-c",
            "core.quotePath=false",
            "--no-pager",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null());
}

async fn read_output(command: std::process::Command, limit: usize) -> Result<GitOutput> {
    let mut command = tokio::process::Command::from(command);
    command.kill_on_drop(true);
    let mut child = command.spawn().context("launch read-only Git diff")?;
    let stdout = child.stdout.take().context("Git diff stdout unavailable")?;
    let mut bytes = Vec::with_capacity(limit + 1);
    stdout
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .context("read Git diff")?;
    let truncated = bytes.len() > limit;
    if truncated {
        child.kill().await.context("stop bounded Git diff")?;
    }
    let status = child.wait().await.context("wait for Git diff")?;
    Ok(GitOutput {
        text: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
        success: status.success(),
        exit_code: status.code(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(workspace: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .current_dir(workspace)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "Git setup failed: {}", String::from_utf8_lossy(&output.stderr));
    }

    fn commit_all(workspace: &Path, message: &str) {
        git(workspace, &["add", "."]);
        git(
            workspace,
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

    fn repository() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        git(temp.path(), &["init", "--quiet"]);
        std::fs::write(temp.path().join("tracked.txt"), "original\n").unwrap();
        std::fs::write(temp.path().join(".gitattributes"), "tracked.txt filter=probe diff=probe\n").unwrap();
        commit_all(temp.path(), "fixture");
        temp
    }

    #[tokio::test]
    async fn workspace_snapshot_is_separate_bounded_redacted_and_disables_extensions() {
        let temp = repository();
        for (key, value) in [
            ("filter.probe.clean", "touch filter-ran; cat"),
            ("filter.probe.process", "touch process-ran; cat"),
            ("filter.probe.required", "true"),
            ("diff.probe.textconv", "touch textconv-ran; cat"),
            ("diff.external", "touch external-ran"),
            ("core.fsmonitor", "touch fsmonitor-ran"),
        ] {
            git(temp.path(), &["config", key, value]);
        }
        let secret = concat!("sk-", "test1234567890abcdefghijklmnop");
        std::fs::write(temp.path().join("tracked.txt"), format!("human edit {secret}\n{}", "界\n".repeat(10000)))
            .unwrap();
        std::fs::write(temp.path().join("untracked.txt"), "untracked human edit").unwrap();
        let snapshot = capture_workspace_diff(temp.path()).await;
        let text = snapshot
            .text
            .as_ref()
            .unwrap_or_else(|| panic!("snapshot unavailable: {}", snapshot.note));
        assert!(text.contains("human edit"));
        assert!(!text.contains(secret));
        assert!(text.len() <= MAX_DIFF_BYTES);
        assert!(snapshot.truncated);
        assert!(!text.contains("untracked.txt"));
        assert!(snapshot.note.contains("Ownership is not attributed"));
        for name in [
            "filter-ran",
            "process-ran",
            "textconv-ran",
            "external-ran",
            "fsmonitor-ran",
        ] {
            assert!(!temp.path().join(name).exists(), "Git extension executed: {name}");
        }
    }

    #[tokio::test]
    async fn snapshot_includes_staged_and_unstaged_changes_of_its_folder() {
        let temp = repository();
        std::fs::write(temp.path().join("staged-only.txt"), "indexed addition\n").unwrap();
        git(temp.path(), &["add", "staged-only.txt"]);
        std::fs::write(temp.path().join("tracked.txt"), "staged change\n").unwrap();
        git(temp.path(), &["add", "tracked.txt"]);
        std::fs::write(temp.path().join("tracked.txt"), "staged plus unstaged\n").unwrap();
        std::fs::write(temp.path().join("untracked.txt"), "excluded").unwrap();
        let review = capture_workspace_diff(temp.path()).await;
        assert!(!review.truncated, "{}", review.note);
        let text = review.text.unwrap();
        assert!(text.contains("+staged plus unstaged"));
        assert!(text.contains("+++ b/staged-only.txt"));
        assert!(text.contains("+indexed addition"));
        assert!(!text.contains("untracked.txt"));
        let folder = temp.path().join("scope");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("scoped.txt"), "inside scope\n").unwrap();
        git(temp.path(), &["add", "scope/scoped.txt"]);
        let scoped = capture_workspace_diff(&folder).await.text.unwrap();
        assert!(scoped.contains("+inside scope"));
        assert!(!scoped.contains("tracked.txt"));
        assert!(!scoped.contains("staged-only.txt"));
    }

    #[tokio::test]
    async fn read_only_review_does_not_refresh_index_stat_cache() {
        let temp = repository();
        let tracked = std::fs::OpenOptions::new()
            .write(true)
            .open(temp.path().join("tracked.txt"))
            .unwrap();
        tracked
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(946_684_800)),
            )
            .unwrap();
        let index = temp.path().join(".git/index");
        let before = std::fs::read(&index).unwrap();
        let review = capture_workspace_diff(temp.path()).await;
        assert_eq!(review.text.as_deref(), Some(""), "{}", review.note);
        assert_eq!(std::fs::read(&index).unwrap(), before, "read-only capture rewrote index metadata");
    }

    #[tokio::test]
    async fn unborn_review_uses_native_empty_tree_without_writing_repository_state() {
        for format in ["sha1", "sha256"] {
            let temp = tempfile::tempdir().unwrap();
            git(temp.path(), &["init", "--quiet", &format!("--object-format={format}")]);
            let empty = capture_workspace_diff(temp.path()).await;
            assert_eq!(empty.text.as_deref(), Some(""), "{}", empty.note);
            assert!(empty.note.contains("unborn branch"));
            assert!(!temp.path().join(".git/index").exists());
            std::fs::write(temp.path().join("new.txt"), "staged version\n").unwrap();
            git(temp.path(), &["add", "new.txt"]);
            std::fs::write(temp.path().join("new.txt"), "latest working version\n").unwrap();
            std::fs::write(temp.path().join("untracked.txt"), "optional addition\n").unwrap();
            let index = std::fs::read(temp.path().join(".git/index")).unwrap();
            let head = std::fs::read(temp.path().join(".git/HEAD")).unwrap();
            let object_files = || {
                let mut files = Vec::new();
                for directory in std::fs::read_dir(temp.path().join(".git/objects")).unwrap() {
                    for file in std::fs::read_dir(directory.unwrap().path()).unwrap() {
                        let path = file.unwrap().path();
                        files.push((path.clone(), std::fs::read(path).unwrap()));
                    }
                }
                files.sort();
                files
            };
            let objects = object_files();
            let tracked = capture_workspace_diff(temp.path()).await;
            let patch = tracked.text.unwrap();
            assert!(patch.contains("+latest working version"));
            assert!(!patch.contains("staged version"));
            assert!(!patch.contains("untracked.txt"));
            assert_eq!(std::fs::read(temp.path().join(".git/index")).unwrap(), index);
            assert_eq!(std::fs::read(temp.path().join(".git/HEAD")).unwrap(), head);
            assert_eq!(object_files(), objects, "review wrote Git objects");
        }
    }

    #[tokio::test]
    async fn broken_head_is_not_treated_as_an_unborn_branch() {
        let temp = repository();
        git(temp.path(), &["checkout", "--detach", "--quiet", "HEAD"]);
        let detached = capture_workspace_diff(temp.path()).await;
        assert_eq!(detached.text.as_deref(), Some(""), "{}", detached.note);
        assert!(!detached.note.contains("unborn"));
        std::fs::write(temp.path().join(".git/HEAD"), format!("{}\n", "a".repeat(40))).unwrap();
        assert!(capture_workspace_diff(temp.path()).await.text.is_none());
        std::fs::write(temp.path().join(".git/HEAD"), "ref: refs/heads/broken\n").unwrap();
        std::fs::write(temp.path().join(".git/refs/heads/broken"), format!("{}\n", "a".repeat(40))).unwrap();
        assert!(capture_workspace_diff(temp.path()).await.text.is_none());
    }

    #[tokio::test]
    async fn clean_and_unavailable_workspaces_remain_distinguishable() {
        let temp = repository();
        let clean = capture_workspace_diff(temp.path()).await;
        assert_eq!(clean.text.as_deref(), Some(""), "{}", clean.note);
        assert!(!clean.truncated);
        let other = tempfile::tempdir().unwrap();
        let unavailable = capture_workspace_diff(other.path()).await;
        assert!(unavailable.text.is_none());
        assert!(unavailable.note.contains("unavailable"));
    }
}
