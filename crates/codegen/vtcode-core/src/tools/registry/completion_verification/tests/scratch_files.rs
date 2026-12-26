//! A file the run adds and then removes leaves the code as it was.
#![cfg(unix)]

use super::workspace_proof::{python_registry, run};
use super::*;

const SUITE: &str = "import unittest\nclass T(unittest.TestCase):\n    def test_ok(self):\n        pass\n";

async fn workspace() -> (tempfile::TempDir, ToolRegistry) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lib.py"), "A = 1\n").unwrap();
    std::fs::write(dir.path().join("test_lib.py"), SUITE).unwrap();
    let registry = python_registry(dir.path()).await;
    (dir, registry)
}

async fn patch(registry: &ToolRegistry, body: &str) {
    let args = json!({"input": format!("*** Begin Patch\n{body}\n*** End Patch\n")});
    let output = registry.execute_tool(tools::APPLY_PATCH, args).await.unwrap();
    assert_eq!(output["success"], true, "{output}");
}

const ADD: &str = "*** Add File: probe.py\n+B = 1";
const DELETE: &str = "*** Delete File: probe.py";
const EDIT: &str = "*** Update File: lib.py\n@@\n-A = 1\n+A = 2";

#[tokio::test]
async fn a_scratch_file_needs_a_check_only_while_it_exists() {
    let (_dir, registry) = workspace().await;
    patch(&registry, ADD).await;
    assert!(registry.completion_verification_pending());
    patch(&registry, "*** Update File: probe.py\n@@\n-B = 1\n+B = 2").await;
    assert!(registry.completion_verification_pending());
    patch(&registry, DELETE).await;
    assert!(!registry.completion_verification_pending());

    patch(&registry, EDIT).await;
    assert!(registry.completion_verification_pending(), "a later edit is a new change");
}

#[tokio::test]
async fn every_scratch_file_must_be_gone() {
    let (_dir, registry) = workspace().await;
    patch(&registry, &format!("{ADD}\n*** Add File: other.py\n+C = 1")).await;
    patch(&registry, DELETE).await;
    assert!(registry.completion_verification_pending());
    patch(&registry, "*** Delete File: other.py").await;
    assert!(!registry.completion_verification_pending());
}

#[tokio::test]
async fn an_edit_beside_a_scratch_file_still_needs_a_check() {
    let (_dir, registry) = workspace().await;
    patch(&registry, ADD).await;
    patch(&registry, EDIT).await;
    patch(&registry, DELETE).await;
    assert!(registry.completion_verification_pending());
}

#[tokio::test]
async fn a_command_that_edits_code_beside_a_scratch_file_still_needs_a_check() {
    let (_dir, registry) = workspace().await;
    patch(&registry, ADD).await;
    let output = run(&registry, "python3 -c 'open(\"lib.py\", \"w\").write(\"A = 33\")'").await;
    assert_eq!(output["exit_code"], 0, "{output}");
    patch(&registry, DELETE).await;
    assert!(registry.completion_verification_pending());
}

#[tokio::test]
async fn deleting_a_file_that_was_there_before_needs_a_check() {
    let (_dir, registry) = workspace().await;
    patch(&registry, "*** Delete File: lib.py").await;
    assert!(registry.completion_verification_pending());
    patch(&registry, "*** Add File: lib.py\n+A = 9").await;
    assert!(registry.completion_verification_pending());
}

#[tokio::test]
async fn a_scratch_file_keeps_the_check_that_passed_before_it() {
    let (_dir, registry) = workspace().await;
    patch(&registry, EDIT).await;
    let output = run(&registry, "python3 -m unittest").await;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert!(registry.has_current_completion_verification());

    patch(&registry, ADD).await;
    assert!(registry.completion_verification_pending());
    patch(&registry, DELETE).await;
    assert!(registry.has_current_completion_verification());
    assert_eq!(registry.current_completion_verifier_results().len(), 1);
}

/// A test that was part of the checked code is not a scratch file.
#[tokio::test]
async fn deleting_a_test_after_it_passed_cancels_its_result() {
    let (_dir, registry) = workspace().await;
    let test = SUITE.lines().map(|line| format!("+{line}")).collect::<Vec<_>>().join("\n");
    patch(&registry, &format!("*** Add File: test_new.py\n{test}")).await;
    let output = run(&registry, "python3 -m unittest").await;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert!(!registry.completion_verification_pending());
    patch(&registry, "*** Delete File: test_new.py").await;
    assert!(registry.completion_verification_pending());
}

#[tokio::test]
async fn a_scratch_file_does_not_settle_a_required_check() {
    let (_dir, registry) = workspace().await;
    registry.set_required_completion_verifiers(vec!["python3 -m unittest".to_owned()]);
    patch(&registry, ADD).await;
    patch(&registry, DELETE).await;
    assert!(registry.completion_verification_pending());
}
