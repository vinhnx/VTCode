//! A failed final check separates the failures this task caused from those the project already had.

use super::*;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

const CHECK: &str = "./rustc --version";

/// A stand-in for a pytest suite: one test always fails, another fails when `feature.py` says `broken`.
/// Running `conftest.py` is what pytest does with it.
const SUITE: &str = "#!/bin/sh
[ -f conftest.py ] && python3 conftest.py
count=1
echo 'FAILED tests/test_app.py::test_old - AssertionError: wrong folder'
if grep -q broken feature.py; then
  count=2
  echo 'FAILED tests/test_app.py::test_feature - AssertionError: broken'
fi
echo \"$count failed, 3 passed in 0.10s\"
exit 1
";

fn git(workspace: &Path, args: &[&str]) {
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
        .current_dir(workspace)
        .output()
        .expect("git");
    assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
}

async fn run_task(feature: &str, dirty_start: bool, after_failure: Vec<LLMResponse>) -> (TempDir, TaskResults, String) {
    let temp = TempDir::new().expect("tempdir");
    let workspace = workspace_root(&temp);
    fs::write(workspace.join("rustc"), SUITE).unwrap();
    fs::set_permissions(workspace.join("rustc"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(workspace.join("feature.py"), "original\n").unwrap();
    fs::write(workspace.join("covers_task.py"), "fine\n").unwrap();
    git(&workspace, &["init", "-q"]);
    git(&workspace, &["add", "."]);
    git(&workspace, &["commit", "-qm", "start"]);
    if dirty_start {
        fs::write(workspace.join("feature.py"), "edited by the user\n").unwrap();
    }

    let mut config = VTCodeConfig::default();
    config.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    config.commands.allow_list.push("./rustc".into());
    let mut runner = Box::pin(make_runner(&temp, config, "thread-baseline")).await;
    runner
        .enable_full_auto(&[tools::TASK_TRACKER.into(), tools::APPLY_PATCH.into()])
        .await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    let old_line = if dirty_start { "edited by the user" } else { "original" };
    let mut responses = vec![
        tool_call_response(
            tools::TASK_TRACKER,
            json!({"action":"create", "title":"Change", "items":[{
                "description":"Change the feature", "status":"completed", "verify":CHECK
            }]}),
        ),
        tool_call_response(
            tools::APPLY_PATCH,
            json!({"input": format!(
                "*** Begin Patch\n*** Update File: feature.py\n@@\n-{old_line}\n+{feature}\n*** End Patch"
            )}),
        ),
        text_response("The task is complete."),
    ];
    responses.extend(after_failure);
    let provider = RecordingQueuedProvider::new(responses);
    let observed = provider.clone();
    runner.provider_client = Box::new(provider);
    let result = Box::pin(runner.execute_task(&task("Baseline", "exec-task"), &[]))
        .await
        .expect("result");
    let feedback = observed
        .recorded_requests()
        .iter()
        .flat_map(|request| request.messages.iter().map(|message| message.content.as_text().into_owned()))
        .find(|text| text.contains("Verification failed: "))
        .unwrap_or_default();
    (temp, result, feedback)
}

fn check_other_than_the_old_failure() -> Vec<LLMResponse> {
    vec![
        tool_call_response(
            tools::TASK_TRACKER,
            json!({"action":"update", "index":1, "status":"completed", "verify":"cat covers_task.py"}),
        ),
        text_response("The check now covers this change."),
    ]
}

#[tokio::test]
async fn old_failures_are_named_and_only_a_passing_check_completes_the_run() {
    let (temp, result, feedback) = run_task("changed", false, check_other_than_the_old_failure()).await;

    assert!(feedback.contains("tests/test_app.py::test_old"), "{feedback}");
    assert!(feedback.contains("already failed"), "{feedback}");
    assert!(feedback.contains("Do not change product code"), "{feedback}");
    assert!(!feedback.contains("Fix the failure"), "{feedback}");
    assert_eq!(result.outcome, TaskOutcome::Success);
    let warning = result.warnings.iter().find(|warning| warning.contains("test_old"));
    assert!(warning.is_some_and(|warning| warning.contains(CHECK)), "{:?}", result.warnings);
    let copies = fs::read_dir(workspace_root(&temp).join(".vtcode/tmp")).map_or(0, |entries| entries.count());
    assert_eq!(copies, 0, "the copy of the old code is removed");
}

#[tokio::test]
async fn a_run_with_only_old_failures_still_fails_without_a_passing_check() {
    let (_temp, result, feedback) =
        run_task("changed", false, vec![text_response("Those failures are old, so I am done.")]).await;

    assert!(feedback.contains("already failed"), "{feedback}");
    assert!(!result.outcome.is_success(), "{:?}", result.outcome);
}

#[tokio::test]
async fn a_failure_the_task_caused_is_never_called_old() {
    let (_temp, result, feedback) =
        run_task("broken", false, vec![text_response("Those failures are old, so I am done.")]).await;

    let (old, new) = feedback.split_once("must fix").expect(&feedback);
    assert!(old.contains("test_old") && !old.contains("test_feature"), "{feedback}");
    assert!(new.contains("test_feature"), "{feedback}");
    assert!(!result.outcome.is_success(), "{:?}", result.outcome);
}

#[tokio::test]
async fn an_uncommitted_start_makes_no_claim_about_old_failures() {
    let (_temp, result, feedback) = run_task("changed", true, vec![text_response("Done.")]).await;

    assert!(feedback.contains("Fix the failure"), "{feedback}");
    assert!(!feedback.contains("already failed"), "{feedback}");
    assert!(!result.outcome.is_success(), "{:?}", result.outcome);
}
