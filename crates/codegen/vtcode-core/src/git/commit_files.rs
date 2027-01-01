//! Copy the files of a commit without a checkout.
//!
//! The blobs are read with `git cat-file`, so no hook or smudge filter from the
//! repository's configuration runs, and `.git` keeps no worktree record.

use anyhow::{Context, Result, bail, ensure};
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};

use super::workspace_diff::{LIST_FILTERS, parse_filter_overrides};
use super::worktree::git_command_at;

const MAX_FILES: usize = 50_000;
const MAX_BYTES: u64 = 512 * 1024 * 1024;

struct TreeFile {
    mode: String,
    object: String,
    path: PathBuf,
}

pub(super) fn git_output(command: &mut Command) -> Result<Output> {
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .stdin(Stdio::null())
        .output()
        .context("run git")
}

pub(super) fn git_stdout(command: &mut Command) -> Result<Vec<u8>> {
    let output = git_output(command)?;
    ensure!(output.status.success(), "git failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    Ok(output.stdout)
}

/// Settings that turn off every configured filter: `git status` runs them to
/// compare a changed file. An error means that one cannot be turned off.
fn filter_overrides(root: &Path) -> Result<Vec<String>> {
    let (_handle, mut command) = git_command_at(root)?;
    let output = git_output(command.args(LIST_FILTERS))?;
    let none_configured = output.status.code() == Some(1) && output.stdout.is_empty();
    ensure!(output.status.success() || none_configured, "Git filters could not be listed");
    parse_filter_overrides(std::str::from_utf8(&output.stdout).context("Git filter configuration is not UTF-8")?)
}

/// The current commit, when it holds every file under `root` as it is now.
///
/// Returns `None` when a file is changed or untracked: the commit then does not
/// describe the workspace. VT Code's own `.vtcode` folder and ignored files do
/// not count, and neither do changes inside a submodule: looking for them would
/// run the filters that the submodule configures.
pub(crate) fn commit_matching_workspace(root: &Path) -> Result<Option<String>> {
    let filters = filter_overrides(root)?;
    let (_handle, mut command) = git_command_at(root)?;
    for setting in &filters {
        command.args(["-c", setting]);
    }
    let status = git_stdout(command.args([
        "-c",
        "core.fsmonitor=false",
        "status",
        "--porcelain",
        "-z",
        "--untracked-files=normal",
        "--ignore-submodules=dirty",
        "--",
        ".",
        ":(exclude).vtcode",
    ]))?;
    if !status.is_empty() {
        return Ok(None);
    }
    let (_handle, mut command) = git_command_at(root)?;
    let head = git_stdout(command.args(["rev-parse", "--verify", "HEAD^{commit}"]))?;
    Ok(Some(String::from_utf8(head).context("commit id")?.trim().to_owned()))
}

/// Write the files `commit` holds under `root` into the empty folder `destination`.
/// Submodules are left out.
pub(crate) fn write_commit_files(root: &Path, commit: &str, destination: &Path) -> Result<()> {
    ensure!(
        !commit.is_empty() && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "invalid commit id: {commit:?}"
    );
    let files = list_files(root, commit)?;
    let (_handle, mut command) = git_command_at(root)?;
    let mut child = command
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("run git cat-file")?;
    let written = match (child.stdin.take(), child.stdout.take()) {
        (Some(requests), Some(replies)) => write_files(&files, requests, BufReader::new(replies), destination),
        _ => Err(anyhow::anyhow!("git cat-file has no pipes")),
    };
    if written.is_err() {
        child.kill().context("stop git cat-file")?;
    }
    let status = child.wait().context("wait for git cat-file")?;
    written?;
    ensure!(status.success(), "git cat-file failed");
    Ok(())
}

fn list_files(root: &Path, commit: &str) -> Result<Vec<TreeFile>> {
    let (_handle, mut command) = git_command_at(root)?;
    let listing = git_stdout(command.args(["ls-tree", "-r", "-l", "-z", commit]))?;
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    for entry in listing.split(|byte| *byte == 0).filter(|entry| !entry.is_empty()) {
        let entry = std::str::from_utf8(entry).context("file name is not UTF-8")?;
        let (details, path) = entry.split_once('\t').context("unexpected git ls-tree line")?;
        let mut details = details.split_whitespace();
        let (Some(mode), Some(kind), Some(object), Some(size)) =
            (details.next(), details.next(), details.next(), details.next())
        else {
            bail!("unexpected git ls-tree line");
        };
        if kind != "blob" {
            continue;
        }
        let path = PathBuf::from(path);
        ensure!(
            path.components().all(|component| matches!(component, Component::Normal(_))),
            "unsafe path in commit: {}",
            path.display()
        );
        total_bytes = total_bytes.saturating_add(size.parse().context("blob size")?);
        files.push(TreeFile {
            mode: mode.to_owned(),
            object: object.to_owned(),
            path,
        });
        ensure!(files.len() <= MAX_FILES && total_bytes <= MAX_BYTES, "the commit is too large to copy");
    }
    // Links go last, so that no file is ever written through one.
    files.sort_by_key(|file| file.mode == "120000");
    Ok(files)
}

fn write_files(
    files: &[TreeFile],
    mut requests: impl Write,
    mut replies: impl BufRead,
    destination: &Path,
) -> Result<()> {
    for file in files {
        writeln!(requests, "{}", file.object).context("ask git for a blob")?;
        requests.flush().context("ask git for a blob")?;
        let mut header = String::new();
        replies.read_line(&mut header).context("read blob header")?;
        let size: usize = header
            .trim_end()
            .rsplit_once(" blob ")
            .and_then(|(_, size)| size.parse().ok())
            .with_context(|| format!("git has no blob for {}", file.path.display()))?;
        let mut content = vec![0; size];
        replies.read_exact(&mut content).context("read blob")?;
        replies.read_exact(&mut [0]).context("read blob end")?;
        write_file(file, &content, &destination.join(&file.path))
            .with_context(|| format!("write {}", file.path.display()))?;
    }
    Ok(())
}

fn write_file(file: &TreeFile, content: &[u8], target: &Path) -> Result<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::PermissionsExt;
        if file.mode == "120000" {
            return Ok(std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(content), target)?);
        }
        std::fs::write(target, content)?;
        if file.mode == "100755" {
            std::fs::set_permissions(target, std::fs::Permissions::from_mode(0o755))?;
        }
    }
    #[cfg(not(unix))]
    std::fs::write(target, content)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn git(root: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }

    /// `repo/project` is the workspace; `repo/outside.txt` belongs to the same repository.
    fn repository() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let repo = vtcode_commons::canonicalize(temp.path()).unwrap();
        let project = repo.join("project");
        fs::create_dir_all(project.join("pkg")).unwrap();
        fs::write(repo.join("outside.txt"), "outside").unwrap();
        fs::write(project.join("pkg/mod.py"), "old\n").unwrap();
        fs::write(project.join("run.sh"), "#!/bin/sh\n").unwrap();
        fs::set_permissions(project.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink("pkg/mod.py", project.join("link.py")).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "start"]);
        (temp, project)
    }

    #[test]
    fn a_changed_or_untracked_file_means_no_matching_commit() {
        let (_temp, project) = repository();
        assert!(commit_matching_workspace(&project).unwrap().is_some());

        fs::create_dir_all(project.join(".vtcode")).unwrap();
        fs::write(project.join(".vtcode/state"), "runtime").unwrap();
        assert!(commit_matching_workspace(&project).unwrap().is_some(), "VT Code's own files do not count");

        fs::write(project.join("new.py"), "untracked").unwrap();
        assert_eq!(commit_matching_workspace(&project).unwrap(), None);
        fs::remove_file(project.join("new.py")).unwrap();
        fs::write(project.join("pkg/mod.py"), "edited\n").unwrap();
        assert_eq!(commit_matching_workspace(&project).unwrap(), None);
    }

    #[test]
    fn copies_the_old_files_of_the_workspace_only_and_runs_no_filter() {
        let (temp, project) = repository();
        let commit = commit_matching_workspace(&project).unwrap().unwrap();
        fs::write(project.join("pkg/mod.py"), "new\n").unwrap();
        fs::write(project.join(".gitattributes"), "* filter=evil\n").unwrap();
        fs::write(project.join("../.git/info/attributes"), "* filter=evil\n").unwrap();
        let ran = temp.path().join("filter-ran");
        git(&project, &["config", "filter.evil.smudge", &format!("touch {}; cat", ran.display())]);

        let copy = tempfile::tempdir().unwrap();
        write_commit_files(&project, &commit, copy.path()).unwrap();

        assert_eq!(fs::read_to_string(copy.path().join("pkg/mod.py")).unwrap(), "old\n");
        assert_eq!(fs::read_link(copy.path().join("link.py")).unwrap(), Path::new("pkg/mod.py"));
        assert_eq!(fs::metadata(copy.path().join("run.sh")).unwrap().permissions().mode() & 0o111, 0o111);
        assert!(!copy.path().join("outside.txt").exists() && !copy.path().join("project").exists());
        assert!(!ran.exists(), "a filter from the repository configuration must not run");
    }

    #[test]
    fn checking_the_workspace_runs_no_filter() {
        let (temp, project) = repository();
        fs::write(project.join("../.git/info/attributes"), "* filter=evil\n").unwrap();
        let ran = temp.path().join("filter-ran");
        let command = format!("touch {}; cat", ran.display());
        for kind in ["clean", "process"] {
            git(&project, &["config", &format!("filter.evil.{kind}"), &command]);
            // The same size as before, so Git has to hash the content to compare it.
            fs::write(project.join("pkg/mod.py"), "new\n").unwrap();
            assert_eq!(commit_matching_workspace(&project).unwrap(), None);
            assert!(!ran.exists(), "the {kind} filter ran");
            git(&project, &["config", "--unset", &format!("filter.evil.{kind}")]);
        }

        git(&project, &["config", "filter.a=b.clean", &command]);
        assert!(commit_matching_workspace(&project).is_err(), "a filter that cannot be turned off");
        assert!(!ran.exists());
    }

    #[test]
    fn a_commit_id_cannot_carry_an_option() {
        let (_temp, project) = repository();
        let copy = tempfile::tempdir().unwrap();
        assert!(write_commit_files(&project, "--output=x", copy.path()).is_err());
    }
}
