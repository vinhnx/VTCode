//! What a review compares: the working tree with HEAD, the working tree with
//! where a branch diverged, or one commit with its parent.
//!
//! Client text never reaches `git diff` as a revision. A branch must exactly
//! name an existing `refs/heads/` entry and a commit must be a full object id;
//! both resolve to object ids first.

use super::baseline::{self, object_id, query};
use super::{GitOutput, configure_read_only, read_output};
use anyhow::{Context, Result, bail};
use std::path::{Component, Path};

const MAX_BRANCHES: usize = 200;
const MAX_COMMITS: usize = 100;
const MAX_SUBJECT_CHARS: usize = 200;
const MAX_REF_LIST_BYTES: usize = 64 * 1024;
const MAX_PATH_BYTES: usize = 4096;

/// What an interactive review compares.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ReviewComparison {
    /// The working tree with HEAD.
    #[default]
    Uncommitted,
    /// The working tree with its merge base with a local branch.
    Branch(String),
    /// One commit, by full object id, with its first parent.
    Commit(String),
}

/// Local branches and recent commits a review can compare with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewRefs {
    /// Local branches, most recently committed first.
    pub branches: Vec<ReviewBranch>,
    /// More local branches exist than are listed.
    pub branches_truncated: bool,
    /// Commits reachable from HEAD, newest first.
    pub commits: Vec<ReviewCommit>,
    /// Older commits exist than are listed.
    pub commits_truncated: bool,
}

/// One local branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewBranch {
    /// Name without `refs/heads/`.
    pub name: String,
    /// Whether HEAD points at it.
    pub current: bool,
}

/// One commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewCommit {
    /// Full object id.
    pub id: String,
    /// Redacted first line of the message.
    pub subject: String,
    /// Committer time in Unix seconds.
    pub committed_at: i64,
}

/// Object ids to diff, and how to describe them.
pub(super) struct Revisions {
    pub(super) base: String,
    /// `None` compares `base` with the working tree.
    pub(super) target: Option<String>,
    /// Completes the sentence "Tracked changes ...".
    pub(super) label: String,
}

pub(super) async fn resolve(workspace: &Path, comparison: &ReviewComparison) -> Result<Revisions> {
    match comparison {
        ReviewComparison::Uncommitted => {
            let baseline = baseline::resolve(workspace).await?;
            let label = if baseline.unborn {
                "against empty tree (unborn branch; no commits yet)"
            } else {
                "against HEAD"
            };
            Ok(Revisions {
                base: baseline.revision,
                target: None,
                label: label.to_owned(),
            })
        }
        ReviewComparison::Branch(name) => resolve_branch(workspace, name).await,
        ReviewComparison::Commit(id) => resolve_commit(workspace, id).await,
    }
}

async fn resolve_branch(workspace: &Path, name: &str) -> Result<Revisions> {
    if name.is_empty() || name.len() > MAX_PATH_BYTES || name.chars().any(char::is_control) {
        bail!("The branch name is not valid");
    }
    // `--verify` accepts one exact, well-formed ref name and no revision syntax.
    let branch = query(workspace, &["show-ref", "--verify", "--hash", &format!("refs/heads/{name}")]).await?;
    let branch = object_id(branch).context("The branch does not exist in this repository")?;
    let output = query(workspace, &["merge-base", &branch, "HEAD"]).await?;
    if output.exit_code == Some(1) {
        bail!("The branch shares no history with the current branch");
    }
    let base = object_id(output).context("The branch cannot be compared with the current branch")?;
    let label = format!("since the current branch diverged from {name} at {}, committed or not", short(&base));
    Ok(Revisions { base, target: None, label })
}

async fn resolve_commit(workspace: &Path, id: &str) -> Result<Revisions> {
    if !baseline::is_object_id(id) {
        bail!("A commit must be named by its full object id");
    }
    let commit = query(workspace, &["rev-parse", "--verify", "--quiet", &format!("{id}^{{commit}}")]).await?;
    let commit = object_id(commit).context("The commit does not exist in this repository")?;
    let listed = query(workspace, &["rev-list", "--parents", "--max-count=1", &commit]).await?;
    if !listed.success || listed.truncated {
        bail!("The parent of the commit is unavailable");
    }
    let (base, against) = match listed.text.split_whitespace().nth(1) {
        Some(parent) if baseline::is_object_id(parent) => (parent.to_owned(), format!("its parent {}", short(parent))),
        Some(_) => bail!("The parent of the commit is unavailable"),
        None => {
            // A shallow clone hides the parent, which would show every file as new.
            let shallow = query(workspace, &["rev-parse", "--is-shallow-repository"]).await?;
            if shallow.text.trim() != "false" {
                bail!("The parent of the commit is missing from this shallow clone");
            }
            (baseline::empty_tree(workspace).await?, "an empty tree (first commit)".to_owned())
        }
    };
    let label = format!("in commit {} against {against}", short(&commit));
    Ok(Revisions { base, target: Some(commit), label })
}

fn short(id: &str) -> &str {
    id.get(..10).unwrap_or(id)
}

/// The repository path of `workspace` with a trailing slash; empty at the top.
pub(super) async fn folder(workspace: &Path) -> Result<String> {
    let mut folder = query(workspace, &["rev-parse", "--show-prefix"]).await?;
    if !folder.success || folder.truncated {
        bail!("The folder of the review is unavailable");
    }
    folder.text.truncate(folder.text.trim_suffix('\n').len());
    Ok(folder.text)
}

/// The pathspec for one file named by its repository path, as patches and
/// totals name it. The file must be inside `folder`.
pub(super) fn pathspec(folder: &str, path: &str) -> Result<String> {
    if path.is_empty()
        || path.len() > MAX_PATH_BYTES
        || path.chars().any(char::is_control)
        || !Path::new(path).components().all(|part| matches!(part, Component::Normal(_)))
    {
        bail!("The file path is not valid");
    }
    match path.strip_prefix(folder) {
        Some(relative) if !relative.is_empty() => Ok(format!(":(literal){relative}")),
        _ => bail!("The file is outside the folder of the review"),
    }
}

/// List what a review can compare with.
pub(super) async fn list_refs(workspace: &Path) -> Result<ReviewRefs> {
    let unborn = baseline::resolve(workspace).await?.unborn;
    let branches = list(
        workspace,
        &[
            "for-each-ref",
            &format!("--count={}", MAX_BRANCHES + 1),
            "--sort=-committerdate",
            "--format=%(HEAD)%(refname)",
            "refs/heads/",
        ],
    )
    .await?;
    let mut refs = ReviewRefs {
        branches_truncated: branches.truncated,
        ..ReviewRefs::default()
    };
    refs.branches = complete_lines(&branches)
        .filter_map(|line| {
            let (marker, name) = line.split_once("refs/heads/")?;
            Some(ReviewBranch { name: name.to_owned(), current: marker == "*" })
        })
        .collect();
    refs.branches_truncated |= refs.branches.len() > MAX_BRANCHES;
    refs.branches.truncate(MAX_BRANCHES);
    if unborn {
        return Ok(refs);
    }
    // Plumbing, so no signature program or pager from the configuration runs.
    let commits = list(
        workspace,
        &[
            "rev-list",
            &format!("--max-count={}", MAX_COMMITS + 1),
            "--format=%ct %s",
            "HEAD",
            "--",
        ],
    )
    .await?;
    refs.commits_truncated = commits.truncated;
    let mut lines = complete_lines(&commits);
    while let (Some(id), Some(detail)) = (lines.next(), lines.next()) {
        let id = id.strip_prefix("commit ").filter(|id| baseline::is_object_id(id));
        let detail = detail
            .split_once(' ')
            .and_then(|(time, subject)| Some((time.parse().ok()?, subject)));
        let (Some(id), Some((committed_at, subject))) = (id, detail) else {
            bail!("The commit list could not be read");
        };
        refs.commits.push(ReviewCommit {
            id: id.to_owned(),
            subject: vtcode_commons::sanitizer::redact_secrets(subject.to_owned())
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_SUBJECT_CHARS)
                .collect(),
            committed_at,
        });
    }
    refs.commits_truncated |= refs.commits.len() > MAX_COMMITS;
    refs.commits.truncate(MAX_COMMITS);
    Ok(refs)
}

async fn list(workspace: &Path, args: &[&str]) -> Result<GitOutput> {
    let (_directory, mut command) = crate::git::worktree::git_command_at(workspace)?;
    configure_read_only(&mut command);
    command.args(args);
    let output = read_output(command, MAX_REF_LIST_BYTES).await?;
    if !output.success && !output.truncated {
        bail!("The branches and commits of this repository are unavailable");
    }
    Ok(output)
}

/// Lines of `output`, without one that the size limit cut short.
fn complete_lines(output: &GitOutput) -> impl Iterator<Item = &str> {
    let end = if output.truncated {
        output.text.rfind('\n').unwrap_or(0)
    } else {
        output.text.len()
    };
    output.text.get(..end).unwrap_or_default().lines()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{commit_all, git, repository, review};
    use super::super::{ReviewFileTotals, WorkspaceReviewRequest, list_review_refs};
    use super::*;
    use std::fs;

    fn head(workspace: &Path) -> String {
        let output = std::process::Command::new("git")
            .current_dir(workspace)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn compare(comparison: ReviewComparison) -> WorkspaceReviewRequest {
        WorkspaceReviewRequest { comparison, ..Default::default() }
    }

    /// `main` and `topic` have each gained a commit since they diverged.
    fn diverged() -> tempfile::TempDir {
        let temp = repository();
        git(temp.path(), &["branch", "-M", "main"]);
        git(temp.path(), &["checkout", "--quiet", "-b", "topic"]);
        fs::write(temp.path().join("topic.txt"), "committed on topic\n").unwrap();
        commit_all(temp.path(), "topic work");
        git(temp.path(), &["checkout", "--quiet", "main"]);
        fs::write(temp.path().join("main-only.txt"), "later on main\n").unwrap();
        commit_all(temp.path(), "main work");
        git(temp.path(), &["checkout", "--quiet", "topic"]);
        temp
    }

    #[tokio::test]
    async fn a_branch_compares_its_merge_base_with_the_working_tree() {
        let temp = diverged();
        fs::write(temp.path().join("tracked.txt"), "not committed\n").unwrap();
        let shown = review(temp.path(), compare(ReviewComparison::Branch("main".into()))).await;
        let patch = shown.snapshot.text.unwrap_or_else(|| panic!("{}", shown.snapshot.note));
        assert!(patch.contains("+committed on topic") && patch.contains("+not committed"));
        assert!(!patch.contains("main-only.txt"), "work on the other branch is not a change here");
        assert!(shown.snapshot.note.contains("diverged from main"), "{}", shown.snapshot.note);
    }

    #[tokio::test]
    async fn a_commit_compares_its_parent_with_itself() {
        let temp = repository();
        let root = head(temp.path());
        fs::write(temp.path().join("tracked.txt"), "second\n").unwrap();
        commit_all(temp.path(), "second");
        let second = head(temp.path());
        fs::write(temp.path().join("tracked.txt"), "third\n").unwrap();
        fs::write(temp.path().join("loose.txt"), "untracked\n").unwrap();

        let request = WorkspaceReviewRequest {
            include_untracked: true,
            ..compare(ReviewComparison::Commit(second))
        };
        let patch = review(temp.path(), request).await.snapshot.text.unwrap();
        assert!(patch.contains("-original") && patch.contains("+second"));
        assert!(!patch.contains("third") && !patch.contains("loose.txt"), "the working tree is not part of a commit");

        let first = review(temp.path(), compare(ReviewComparison::Commit(root))).await.snapshot;
        assert!(first.text.unwrap().contains("+original"));
        assert!(first.note.contains("first commit"), "{}", first.note);
    }

    #[tokio::test]
    async fn a_shallow_commit_is_not_shown_as_all_new() {
        let origin = repository();
        fs::write(origin.path().join("tracked.txt"), "second\n").unwrap();
        commit_all(origin.path(), "second");
        let clone = tempfile::tempdir().unwrap();
        let url = format!("file://{}", origin.path().display());
        git(clone.path(), &["clone", "--quiet", "--depth=1", &url, "."]);
        let shown = review(clone.path(), compare(ReviewComparison::Commit(head(clone.path())))).await;
        assert!(shown.snapshot.text.is_none());
        assert!(shown.snapshot.note.contains("shallow clone"), "{}", shown.snapshot.note);
    }

    #[tokio::test]
    async fn only_exact_branches_and_full_commit_ids_are_accepted() {
        let temp = diverged();
        git(temp.path(), &["tag", "v1"]);
        let id = head(temp.path());
        let refused = [
            ReviewComparison::Branch(String::new()),
            ReviewComparison::Branch("--output=written".into()),
            ReviewComparison::Branch("main~1".into()),
            ReviewComparison::Branch("main@{0}".into()),
            ReviewComparison::Branch("../tags/v1".into()),
            ReviewComparison::Branch("v1".into()),
            ReviewComparison::Branch("mai".into()),
            ReviewComparison::Branch("main\n".into()),
            ReviewComparison::Commit("--output=written".into()),
            ReviewComparison::Commit("HEAD".into()),
            ReviewComparison::Commit("HEAD~1".into()),
            ReviewComparison::Commit(id[..12].into()),
            ReviewComparison::Commit(format!("{id}~1")),
            ReviewComparison::Commit("0".repeat(40)),
        ];
        for comparison in refused {
            let shown = review(temp.path(), compare(comparison.clone())).await;
            assert!(shown.snapshot.text.is_none(), "{comparison:?} was accepted");
            assert!(shown.files.is_empty());
        }
        assert!(!temp.path().join("written").exists());
    }

    #[tokio::test]
    async fn unrelated_and_unborn_branches_are_explained() {
        let temp = repository();
        git(temp.path(), &["branch", "-M", "main"]);
        git(temp.path(), &["checkout", "--quiet", "--orphan", "island"]);
        let unborn = review(temp.path(), compare(ReviewComparison::Branch("main".into()))).await;
        assert!(unborn.snapshot.text.is_none(), "{}", unborn.snapshot.note);
        commit_all(temp.path(), "island");
        let unrelated = review(temp.path(), compare(ReviewComparison::Branch("main".into()))).await;
        assert!(unrelated.snapshot.note.contains("shares no history"), "{}", unrelated.snapshot.note);
    }

    #[tokio::test]
    async fn whitespace_changes_can_be_left_out() {
        let temp = repository();
        fs::write(temp.path().join("code.txt"), "one\ntwo\n").unwrap();
        commit_all(temp.path(), "code");
        fs::write(temp.path().join("tracked.txt"), "  original\n").unwrap();
        fs::write(temp.path().join("code.txt"), "\tone\n2\n").unwrap();
        let request = WorkspaceReviewRequest { ignore_whitespace: true, ..Default::default() };
        let patch = review(temp.path(), request).await.snapshot.text.unwrap();
        assert!(patch.contains("+2") && !patch.contains("-one") && !patch.contains("tracked.txt"), "{patch}");
        let all = review(temp.path(), WorkspaceReviewRequest::default())
            .await
            .snapshot
            .text
            .unwrap();
        assert!(all.contains("-one") && all.contains("tracked.txt"));
    }

    #[tokio::test]
    async fn a_cut_review_lists_every_file_and_loads_one_by_path() {
        let temp = repository();
        let scope = temp.path().join("scope");
        fs::create_dir(&scope).unwrap();
        for name in ["a-large.txt", "z last.txt", "z*.txt", "zebra.txt"] {
            fs::write(scope.join(name), "before\n").unwrap();
        }
        fs::write(scope.join("binary.bin"), [0, 1]).unwrap();
        commit_all(temp.path(), "scope");
        fs::write(scope.join("a-large.txt"), "large review line\n".repeat(20_000)).unwrap();
        fs::write(scope.join("z last.txt"), "after\nmore\n").unwrap();
        fs::write(scope.join("z*.txt"), "starred\n").unwrap();
        fs::write(scope.join("zebra.txt"), "striped\n").unwrap();
        fs::write(scope.join("binary.bin"), [0, 2]).unwrap();
        fs::write(temp.path().join("tracked.txt"), "outside the scope\n").unwrap();

        let shown = review(&scope, WorkspaceReviewRequest::default()).await;
        assert!(shown.snapshot.truncated);
        assert_eq!(shown.folder, "scope/");
        let patch = shown.snapshot.text.unwrap();
        assert!(patch.ends_with('\n') && !patch.contains("z last.txt"));
        let total = |path: &str, counts: Option<(u64, u64)>| ReviewFileTotals { path: path.into(), counts };
        assert_eq!(
            shown.files,
            [
                total("scope/a-large.txt", Some((20_000, 1))),
                total("scope/binary.bin", None),
                total("scope/z last.txt", Some((2, 1))),
                total("scope/z*.txt", Some((1, 1))),
                total("scope/zebra.txt", Some((1, 1))),
            ]
        );

        let load = |path: &str| WorkspaceReviewRequest { path: Some(path.into()), ..Default::default() };
        let one = review(&scope, load("scope/z last.txt")).await;
        assert!(!one.snapshot.truncated && one.files.is_empty());
        assert!(one.snapshot.text.unwrap().contains("+more"));
        let starred = review(&scope, load("scope/z*.txt")).await.snapshot.text.unwrap();
        assert!(starred.contains("+starred") && !starred.contains("striped"), "a path is never a pattern");
        for refused in [
            "",
            "tracked.txt",
            "scope/",
            "../tracked.txt",
            "scope/../tracked.txt",
            "/etc/hosts",
            ":(top)tracked.txt",
            ":!scope",
            "scope/a\nb",
        ] {
            assert!(review(&scope, load(refused)).await.snapshot.text.is_none(), "{refused:?} was accepted");
        }
    }

    #[tokio::test]
    async fn one_untracked_file_loads_by_path() {
        let temp = repository();
        fs::write(temp.path().join("first.txt"), "first\n").unwrap();
        fs::write(temp.path().join("second.txt"), "second\n").unwrap();
        let request = WorkspaceReviewRequest {
            include_untracked: true,
            path: Some("second.txt".into()),
            ..Default::default()
        };
        let patch = review(temp.path(), request).await.snapshot.text.unwrap();
        assert!(patch.contains("+second") && !patch.contains("first.txt"));
    }

    #[tokio::test]
    async fn refs_list_branches_and_commits_without_writing() {
        let temp = diverged();
        let index = fs::read(temp.path().join(".git/index")).unwrap();
        git(temp.path(), &["config", "log.showSignature", "true"]);
        git(temp.path(), &["config", "gpg.program", "touch gpg-ran"]);
        let refs = list_review_refs(temp.path()).await.unwrap();
        let mut branches: Vec<_> = refs
            .branches
            .iter()
            .map(|branch| (branch.name.as_str(), branch.current))
            .collect();
        branches.sort_unstable();
        assert_eq!(branches, [("main", false), ("topic", true)]);
        let subjects: Vec<_> = refs.commits.iter().map(|commit| commit.subject.as_str()).collect();
        assert_eq!(subjects, ["topic work", "fixture"]);
        assert_eq!(refs.commits[0].id, head(temp.path()));
        assert!(refs.commits[0].committed_at > 1_600_000_000);
        assert!(!refs.branches_truncated && !refs.commits_truncated);
        assert_eq!(fs::read(temp.path().join(".git/index")).unwrap(), index);
        assert!(!temp.path().join("gpg-ran").exists());
    }

    #[tokio::test]
    async fn refs_are_bounded_and_an_unborn_branch_has_no_commits() {
        let temp = repository();
        let id = head(temp.path());
        let updates: String = (0..=MAX_BRANCHES).map(|n| format!("{id} refs/heads/b{n:03}\n")).collect();
        fs::write(temp.path().join(".git/packed-refs"), format!("# pack-refs with: sorted \n{updates}")).unwrap();
        let refs = list_review_refs(temp.path()).await.unwrap();
        assert_eq!((refs.branches.len(), refs.branches_truncated), (MAX_BRANCHES, true));
        assert_eq!((refs.commits.len(), refs.commits_truncated), (1, false));

        let empty = tempfile::tempdir().unwrap();
        git(empty.path(), &["init", "--quiet"]);
        assert_eq!(list_review_refs(empty.path()).await.unwrap(), ReviewRefs::default());
        assert!(list_review_refs(tempfile::tempdir().unwrap().path()).await.is_err());
    }
}
