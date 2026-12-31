//! Tell the failures a task caused from those the project already had.
//!
//! After a failed final check, the same command runs once in a temporary copy of
//! the commit the task started from. The result only changes what the model is
//! told. It never counts as a passed check: the registry credits a command only
//! when it runs in the workspace root, and the copy is a folder below it.

use super::super::AgentRunner;
use super::super::continuation::VerificationResult;
use crate::core::agent::events::ExecEventRecorder;
use crate::core::agent::runtime::AgentRuntime;
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

/// pytest's exit code for "tests ran and some failed". Others, such as an
/// interrupted collection, leave tests out of the report.
const PYTEST_TESTS_FAILED: i32 = 1;

/// Failures of one check, split by whether they predate the task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct BaselineComparison {
    pub(in super::super) already_failing: Vec<String>,
    pub(in super::super) new_failures: Vec<String>,
}

impl BaselineComparison {
    /// `None` when no failure is shown to be old.
    fn new(current: &str, baseline: &str) -> Option<Self> {
        let current = pytest_failures(current)?;
        let baseline = pytest_failures(baseline)?;
        // Pytest leaves the error out when the line is too narrow for it. Two
        // such failures may differ.
        let unnamed = |error: &str| matches!(error.trim_end(), "FAILED" | "ERROR");
        if current
            .iter()
            .any(|(test, error)| unnamed(error) && baseline.contains_key(test))
        {
            return None;
        }
        // A test that now fails in another way may hide new damage.
        let (already_failing, new_failures): (Vec<_>, Vec<_>) =
            current.into_iter().partition(|(test, error)| baseline.get(test) == Some(error));
        if already_failing.is_empty() {
            return None;
        }
        let names = |failures: Vec<(String, String)>| failures.into_iter().map(|(test, _)| test).collect();
        Some(Self {
            already_failing: names(already_failing),
            new_failures: names(new_failures),
        })
    }

    /// What the model is told instead of "fix the failure".
    pub(in super::super) fn instructions(&self) -> String {
        let new = if self.new_failures.is_empty() {
            "No other test failed.".to_owned()
        } else {
            format!("These failures are new, and you must fix them: {}.", self.new_failures.join(", "))
        };
        format!(
            " These tests already failed, with the same error, on the code from before this task: {}. {new} \
             Do not change product code to make the old failures pass unless the user asked for it. Instead, correct the \
             tracker's `verify` command so that it still covers this task's changes, for example by running the tests from \
             the folder or with the command that the project itself uses, and run it. The run completes only when a check \
             exits zero.",
            self.already_failing.join(", ")
        )
    }

    /// What the evaluator and the final report are told.
    pub(in super::super) fn warning(&self, command: &str) -> String {
        let new = if self.new_failures.is_empty() {
            String::new()
        } else {
            format!(" New failures at that point: {}.", self.new_failures.join(", "))
        };
        format!(
            "The final check `{command}` failed. Already failing before this task: {}.{new} If the check was changed \
             afterwards, judge whether the new one still covers the changes.",
            self.already_failing.join(", ")
        )
    }
}

/// Each failed test with its error, from pytest's short summary. `None` unless
/// the list is complete: output is bounded, so lines can be missing.
fn pytest_failures(output: &str) -> Option<BTreeMap<String, String>> {
    let mut failures = BTreeMap::new();
    for line in output.lines() {
        let Some(entry) = line.strip_prefix("FAILED ").or_else(|| line.strip_prefix("ERROR ")) else {
            continue;
        };
        let (test, error) = split_test_id(entry);
        // Captured log lines can start with `ERROR` too.
        if test.split_whitespace().next().is_some_and(|word| word.contains(".py")) && !test.starts_with(' ') {
            failures.insert(test.to_owned(), format!("{} {error}", line.get(..6).unwrap_or_default()));
        }
    }
    let expected: usize = output.lines().rev().find_map(failure_count)?;
    (expected > 0 && failures.len() == expected).then_some(failures)
}

/// Split `t/test_a.py::test_x[1 - 2] - error`. A parameter can hold the separator,
/// so an ID with a parameter ends at a closing bracket.
fn split_test_id(entry: &str) -> (&str, &str) {
    entry
        .match_indices(" - ")
        .map(|(at, separator)| (&entry[..at], &entry[at + separator.len()..]))
        .find(|(test, _)| {
            let name = test.split_once("::").map_or("", |(_, name)| name);
            !name.contains('[') || name.ends_with(']')
        })
        .unwrap_or((entry, ""))
}

/// Failures and errors in a line like `== 2 failed, 1 error, 3 passed in 0.10s ==`.
fn failure_count(line: &str) -> Option<usize> {
    let (counts, duration) = line.trim_matches(['=', ' ']).split_once(" in ")?;
    if !duration.starts_with(|first: char| first.is_ascii_digit()) {
        return None;
    }
    let mut total = 0;
    for part in counts.split(", ") {
        let (count, label) = part.split_once(' ')?;
        let count: usize = count.parse().ok()?;
        if matches!(label, "failed" | "error" | "errors") {
            total += count;
        }
    }
    Some(total)
}

/// Appended to the copy's root `conftest.py`, which pytest loads.
///
/// It prints `marker` when the run ends, unless a module came from the real
/// workspace. That happens when the project is installed in editable mode: the
/// "old" run would then test the new code. Parallel workers are not covered, so
/// a run with pytest-xdist prints nothing.
fn isolation_probe(marker: &str, workspace: &Path) -> String {
    format!(
        r#"

def _vtcode_report_isolation(conftest=__file__):
    import os
    import sys

    workspace = os.path.join(os.path.realpath({workspace}), "")
    copy = os.path.join(os.path.dirname(os.path.realpath(conftest)), "")
    if "PYTEST_XDIST_WORKER" in os.environ or "xdist.dsession" in sys.modules:
        return
    for module in list(sys.modules.values()):
        source = getattr(module, "__file__", None)
        if not isinstance(source, str):
            continue
        source = os.path.realpath(source)
        if source.startswith(workspace) and not source.startswith(copy) and "site-packages" not in source:
            return
    print({marker}, flush=True)


__import__("atexit").register(_vtcode_report_isolation)
"#,
        workspace = serde_json::json!(workspace.to_string_lossy()),
        marker = serde_json::json!(marker),
    )
}

/// A copy of `commit` inside the workspace, where a command may run. The folder
/// is removed on drop.
fn copy_commit(workspace: &Path, commit: &str, marker: &str) -> Result<tempfile::TempDir> {
    let parent = workspace.join(".vtcode").join("tmp");
    std::fs::create_dir_all(&parent).context("create the folder for the old code")?;
    let real_workspace = vtcode_commons::canonicalize(workspace)?;
    ensure!(
        vtcode_commons::canonicalize(&parent)?.starts_with(&real_workspace),
        "the folder for the old code leaves the workspace"
    );
    let copy = tempfile::Builder::new().prefix("before-task-").tempdir_in(&parent)?;
    crate::git::write_commit_files(workspace, commit, copy.path())?;
    let conftest = copy.path().join("conftest.py");
    ensure!(!conftest.is_symlink(), "the root conftest.py is a link");
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&conftest)?
        .write_all(isolation_probe(marker, workspace).as_bytes())?;
    Ok(copy)
}

impl AgentRunner {
    /// Run a failed check on the code from before the task and compare.
    ///
    /// Returns `None` whenever the comparison is not certain: no matching start
    /// commit, output other than a complete pytest report, or an old run that
    /// loaded the new code.
    pub(in super::super) async fn compare_with_code_before_task(
        &self,
        failure: &VerificationResult,
        start_commit: Option<&str>,
        event_recorder: &mut ExecEventRecorder,
        runtime: &mut AgentRuntime,
    ) -> Option<BaselineComparison> {
        if failure.exit_code != Some(PYTEST_TESTS_FAILED) {
            return None;
        }
        pytest_failures(&failure.output)?;
        let commit = start_commit?.to_owned();
        let marker = format!("vtcode-old-code-only-{}", uuid::Uuid::new_v4().simple());
        let (workspace, copy_marker) = (self._workspace.clone(), marker.clone());
        let copied = tokio::task::spawn_blocking(move || copy_commit(&workspace, &commit, &copy_marker)).await;
        let copy = match copied {
            Ok(Ok(copy)) => copy,
            Ok(Err(error)) => {
                tracing::warn!(error = %format!("{error:#}"), "could not copy the code from before the task");
                return None;
            }
            Err(error) => {
                tracing::warn!(%error, "could not copy the code from before the task");
                return None;
            }
        };
        let label = format!("{} (on the code from before this task)", failure.command);
        let old = self
            .run_check(&failure.command, &label, copy.path(), None, event_recorder, runtime)
            .await;
        let copy_path = copy.path().to_string_lossy().into_owned();
        if let Err(error) = tokio::task::spawn_blocking(move || copy.close())
            .await
            .map_err(std::io::Error::other)
            .flatten()
        {
            tracing::warn!(%error, "could not remove the copy of the code from before the task");
        }
        if old.exit_code != Some(PYTEST_TESTS_FAILED) || !old.output.lines().any(|line| line.trim() == marker) {
            return None;
        }
        let old_output = old.output.replace(&copy_path, &self._workspace.to_string_lossy());
        BaselineComparison::new(&failure.output, &old_output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "FAILED tests/test_a.py::test_old - AssertionError: a\n2 failed, 1 passed in 1.67s";

    fn report(lines: &[&str], counts: &str) -> String {
        format!("{}\n=== {counts} in 0.21s ===\nFull output: .vtcode/x.txt", lines.join("\n"))
    }

    #[test]
    fn only_the_same_test_with_the_same_error_is_old() {
        let old = report(
            &[
                "FAILED t/test_a.py::test_x[1 - 2] - boom",
                "ERROR t/test_b.py::test_y - setup",
            ],
            "1 failed, 4 passed, 1 error",
        );
        let current = report(
            &[
                "FAILED t/test_a.py::test_x[1 - 2] - boom",
                "FAILED t/test_b.py::test_y - setup",
                "FAILED t/test_c.py::test_z - boom",
            ],
            "3 failed, 9 passed",
        );
        let comparison = BaselineComparison::new(&current, &old).unwrap();
        assert_eq!(comparison.already_failing.len(), 1);
        assert!(comparison.already_failing[0].starts_with("t/test_a.py::test_x"));
        assert_eq!(comparison.new_failures, ["t/test_b.py::test_y", "t/test_c.py::test_z"]);

        let unnamed = report(&["FAILED t/test_a.py::test_x"], "1 failed");
        assert_eq!(BaselineComparison::new(&unnamed, &unnamed), None, "the errors may differ");

        let other_error = report(&["FAILED t/test_a.py::test_x[1 - 2] - other"], "1 failed");
        assert_eq!(BaselineComparison::new(&other_error, &old), None);
    }

    #[test]
    fn a_test_id_keeps_its_whole_parameter() {
        let output = report(
            &[
                "FAILED t/test_a.py::test_x[1 - 2] - boom - bang",
                "FAILED t/test_a.py::test_x[1 - 3] - boom",
                "FAILED t/test_a.py::test_y[4 - 5]",
                "FAILED t/test_a.py::test_z - expected [a - b]",
            ],
            "4 failed",
        );
        let failures = pytest_failures(&output).unwrap();
        let expected = [
            ("t/test_a.py::test_x[1 - 2]", "FAILED boom - bang"),
            ("t/test_a.py::test_x[1 - 3]", "FAILED boom"),
            ("t/test_a.py::test_y[4 - 5]", "FAILED "),
            ("t/test_a.py::test_z", "FAILED expected [a - b]"),
        ];
        assert_eq!(failures, expected.map(|(test, error)| (test.to_owned(), error.to_owned())).into());
    }

    #[test]
    fn an_incomplete_or_foreign_report_is_not_compared() {
        assert_eq!(pytest_failures(OLD), None, "one of two failures was cut from the output");
        assert_eq!(pytest_failures("test auth::expired ... FAILED\ntest result: FAILED. 1 failed"), None);
        assert_eq!(pytest_failures("3 passed in 0.10s"), None);
        let with_log = report(
            &[
                "ERROR    app:app.py:688 lost the file",
                "FAILED t/test_a.py::test_x - boom",
            ],
            "1 failed",
        );
        assert_eq!(pytest_failures(&with_log).unwrap().len(), 1, "a captured log line is not a test");
    }

    /// An editable install makes the old tests import the new code from the workspace.
    #[cfg(unix)]
    #[test]
    fn an_old_run_that_loads_the_new_code_is_not_reported_as_isolated() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = vtcode_commons::canonicalize(temp.path()).unwrap();
        let copy = workspace.join(".vtcode/tmp/copy");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::write(workspace.join("project_module.py"), "").unwrap();
        std::fs::write(copy.join("project_module.py"), "").unwrap();
        for (loaded_from, isolated) in [(&copy, true), (&workspace, false)] {
            let conftest = format!(
                "import sys\nsys.path.insert(0, {})\nimport project_module\n{}",
                serde_json::json!(loaded_from),
                isolation_probe("only-old-code", &workspace)
            );
            std::fs::write(copy.join("conftest.py"), conftest).unwrap();
            let output = std::process::Command::new("python3")
                .arg("conftest.py")
                .current_dir(&copy)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert_eq!(String::from_utf8_lossy(&output.stdout).contains("only-old-code"), isolated, "{output:?}");
        }
    }
}
