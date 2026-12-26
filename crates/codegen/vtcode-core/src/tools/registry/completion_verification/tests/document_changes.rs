//! A command that only moves, links, or edits documents changes no code.
#![cfg(unix)]

use super::workspace_proof::{python_registry, run};

/// Runs one Python command in a workspace of the given files and reports
/// whether it left a check to run.
async fn asks_for_a_check(files: &[&str], script: &str) -> bool {
    let dir = tempfile::tempdir().unwrap();
    for file in files {
        let path = dir.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "body\n").unwrap();
    }
    let registry = python_registry(dir.path()).await;
    let output = run(&registry, &format!("python3 -c 'import os; {script}'")).await;
    assert_eq!(output["exit_code"], 0, "{output}");
    registry.completion_verification_pending()
}

#[tokio::test]
async fn a_command_that_changes_only_documents_needs_no_check() {
    assert!(!asks_for_a_check(&["a.md", "lib.rs"], "open(\"a.md\", \"w\").write(\"longer text\")").await);
    assert!(!asks_for_a_check(&["a.md"], "os.rename(\"a.md\", \"b.md\")").await);
    assert!(!asks_for_a_check(&["a.md"], "os.remove(\"a.md\")").await);
}

/// The canonical-skills run: replace a folder of documents with a link.
#[tokio::test]
async fn linking_documents_needs_no_check() {
    let files = [".agents/skills/deploy/SKILL.md", ".claude/settings.json"];
    assert!(!asks_for_a_check(&files, "os.symlink(\"../.agents/skills\", \".claude/skills\")").await);
    assert!(!asks_for_a_check(&["a.md"], "os.symlink(\"a.md\", \"b.md\")").await);
}

#[tokio::test]
async fn a_command_that_also_changes_other_files_still_needs_a_check() {
    let both = "open(\"a.md\", \"w\").write(\"xx\"); open(\"lib.rs\", \"w\").write(\"xx\")";
    assert!(asks_for_a_check(&["a.md", "lib.rs"], both).await);
    assert!(asks_for_a_check(&["a.md"], "os.rename(\"a.md\", \"a.py\")").await);
    assert!(asks_for_a_check(&["requirements.txt"], "open(\"requirements.txt\", \"w\").write(\"xx\")").await);
}

#[tokio::test]
async fn a_link_that_reaches_anything_but_documents_still_needs_a_check() {
    let link = |target: &str, name: &str| format!("os.symlink(\"{target}\", \"{name}\")");
    assert!(asks_for_a_check(&["lib.rs"], &link("lib.rs", "notes.md")).await, "a document name on code");
    assert!(
        asks_for_a_check(&["skills/a.md", "skills/run.py"], &link("skills", "linked")).await,
        "a mixed folder"
    );
    assert!(asks_for_a_check(&["a.md"], &link("missing", "linked")).await, "a dangling link");
    assert!(asks_for_a_check(&["a.md"], &link("/etc", "linked")).await, "a link out of the workspace");
    // The walk skips ignored files, so the linked folder needs its own look.
    let dir = ["skills/a.md", "skills/build/run.py"];
    let ignored = "open(\"skills/.ignore\", \"w\").write(\"build\")";
    assert!(asks_for_a_check(&dir, &format!("{ignored}; {}", link("skills", "linked"))).await, "ignored code");
}

#[tokio::test]
async fn writing_through_a_document_link_to_code_still_needs_a_check() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lib.rs"), "fn a() {}\n").unwrap();
    std::os::unix::fs::symlink("lib.rs", dir.path().join("notes.md")).unwrap();
    let registry = python_registry(dir.path()).await;
    let output = run(&registry, "python3 -c 'open(\"notes.md\", \"w\").write(\"fn b() {}  \")'").await;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert!(registry.completion_verification_pending());
}
