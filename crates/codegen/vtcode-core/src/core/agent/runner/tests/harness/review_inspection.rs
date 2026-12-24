//! `vtcode review` must be able to read a change and unable to make one.

use std::fs::write;

use super::*;

fn command_outputs(result: &TaskResults) -> String {
    serde_json::to_string(&result.thread_events).expect("serialize events")
}

async fn review_runner(temp: &TempDir, session: &str, allowed: &[&str]) -> Box<AgentRunner> {
    let mut runner = Box::new(make_runner(temp, VTCodeConfig::default(), session).await);
    let allowed: Vec<String> = allowed.iter().map(ToString::to_string).collect();
    runner.enable_review(&allowed).await;
    runner
}

#[tokio::test]
async fn review_reads_files_through_exec_command() {
    let temp = TempDir::new().expect("tempdir");
    write(temp.path().join("notes.txt"), "marker-from-workspace\n").expect("fixture");
    let mut runner = review_runner(&temp, "review-reads", &[tools::EXEC_COMMAND, tools::APPLY_PATCH]).await;
    let provider = QueuedProvider::new(vec![
        tool_call_response(tools::EXEC_COMMAND, json!({"cmd": "cat notes.txt"})),
        text_response("No findings: `notes.txt` only adds a marker line."),
        text_response("unreachable"),
    ]);
    runner.provider_client = Box::new(provider);

    let result = Box::pin(runner.execute_task(&task("Review", "review-task"), &[]))
        .await
        .expect("task result");
    assert!(result.outcome.is_success(), "{:?}", result.outcome);
    assert!(command_outputs(&result).contains("marker-from-workspace"));
}

#[tokio::test]
async fn review_refuses_commands_that_write_or_run_project_code() {
    let temp = TempDir::new().expect("tempdir");
    write(temp.path().join("keep.txt"), "keep\n").expect("fixture");
    let runner = review_runner(&temp, "review-refuses", &[tools::EXEC_COMMAND]).await;

    for args in [
        json!({"cmd": "touch created.txt"}),
        json!({"cmd": "rm keep.txt"}),
        json!({"cmd": "cat keep.txt > created.txt"}),
        json!({"cmd": "cat keep.txt && touch created.txt"}),
        json!({"cmd": "cargo test"}),
        json!({"cmd": "cat keep.txt", "sandbox_permissions": "bypass_sandbox"}),
    ] {
        let error = runner
            .tool_registry
            .execute_tool_ref(tools::EXEC_COMMAND, &args)
            .await
            .expect_err("review must refuse the command");
        assert!(format!("{error:#}").contains("read-only inspection"), "{args}: {error:#}");
    }
    assert!(temp.path().join("keep.txt").exists());
    assert!(!temp.path().join("created.txt").exists());
}

#[tokio::test]
async fn review_children_do_not_inherit_command_execution() {
    // A child has its own registry, so it would not carry the command gate.
    let temp = TempDir::new().expect("tempdir");
    let runner = review_runner(&temp, "review-ceiling", &[tools::EXEC_COMMAND, tools::CODE_SEARCH]).await;
    let ceiling = runner
        .tool_registry
        .delegation_tool_ceiling()
        .await
        .expect("review always bounds children");
    assert_eq!(ceiling, [tools::CODE_SEARCH]);
}

#[tokio::test]
async fn search_tools_reads_the_headless_catalog() {
    let temp = TempDir::new().expect("tempdir");
    let mut runner = Box::new(make_runner(&temp, VTCodeConfig::default(), "headless-search-tools").await);
    runner
        .enable_full_auto(&[tools::SEARCH_TOOLS.to_string(), tools::EXEC_COMMAND.to_string()])
        .await;
    runner.build_universal_tool_snapshot().await.expect("snapshot");

    let found = runner
        .tool_registry
        .execute_tool_ref(tools::SEARCH_TOOLS, &json!({"query": "shell command", "limit": 25}))
        .await
        .expect("search_tools works without the interactive runloop");
    let names = found["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect::<Vec<_>>();
    assert!(names.contains(&tools::EXEC_COMMAND), "{names:?}");
    assert!(!names.contains(&tools::APPLY_PATCH), "search must respect the allow-list: {names:?}");
}

#[tokio::test]
async fn review_reports_a_refused_command_as_policy_not_bad_arguments() {
    let temp = TempDir::new().expect("tempdir");
    let mut runner = review_runner(&temp, "review-policy-denial", &[tools::EXEC_COMMAND]).await;
    let provider = QueuedProvider::new(vec![
        tool_call_response(tools::EXEC_COMMAND, json!({"cmd": "cargo test"})),
        text_response("No findings: `src/lib.rs` is unchanged."),
        text_response("unreachable"),
    ]);
    runner.provider_client = Box::new(provider);

    let result = Box::pin(runner.execute_task(&task("Review", "review-task"), &[]))
        .await
        .expect("task result");
    let events = command_outputs(&result);
    assert!(events.contains("denied by policy"), "{events}");
    assert!(!events.contains("Invalid arguments"), "{events}");
}

/// A repository can commit a bare repository whose config names a program for
/// git to run, so an allowed `git status` inside it would run that program.
#[cfg(unix)]
#[tokio::test]
async fn review_does_not_run_programs_from_an_embedded_bare_repository() {
    use std::fs::{Permissions, set_permissions};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let temp = TempDir::new().expect("tempdir");
    let root = vtcode_commons::canonicalize(temp.path()).expect("canonical root");
    let embedded = root.join("embedded");
    let marker = root.join("hook-ran");
    let hook = embedded.join("hook.sh");
    let git = |args: &[&str]| {
        assert!(Command::new("git").args(args).status().expect("run git").success(), "{args:?}");
    };
    let embedded_arg = embedded.to_string_lossy().into_owned();
    git(&["init", "-q", "--bare", &embedded_arg]);
    write(&hook, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).expect("hook");
    set_permissions(&hook, Permissions::from_mode(0o755)).expect("executable hook");
    for (key, value) in [
        ("core.bare", "false".to_string()),
        ("core.worktree", root.to_string_lossy().into_owned()),
        ("core.fsmonitor", hook.to_string_lossy().into_owned()),
    ] {
        git(&["--git-dir", &embedded_arg, "config", key, &value]);
    }

    let runner = review_runner(&temp, "review-embedded-bare", &[tools::EXEC_COMMAND]).await;
    for args in [
        json!({"cmd": "git -C embedded status --short"}),
        json!({"cmd": "git status --short", "workdir": "embedded"}),
    ] {
        // Refused by git itself, so only the side effect matters here.
        let _outcome = runner.tool_registry.execute_tool_ref(tools::EXEC_COMMAND, &args).await;
        assert!(!marker.exists(), "{args} ran a program from the repository");
    }
}

#[tokio::test]
async fn review_accepts_findings_that_mention_unrun_tests_or_questions() {
    // Both shapes came from real reviews that were asked again, repeated
    // themselves, and ended as a loop instead of a finished review.
    for findings in [
        "`src/lib.rs:6` merges words around punctuation (tests not run, read-only review).",
        "`git status --short` shows `?? .agents/`; the guard cannot reject it. Is that intended?",
    ] {
        let temp = TempDir::new().expect("tempdir");
        let mut runner = review_runner(&temp, "review-settles", &[tools::EXEC_COMMAND]).await;
        runner.provider_client = Box::new(QueuedProvider::new(vec![
            tool_call_response(tools::EXEC_COMMAND, json!({"cmd": "ls"})),
            text_response(findings),
            text_response("unreachable"),
        ]));

        let result = Box::pin(runner.execute_task(&task("Review", "review-task"), &[]))
            .await
            .expect("task result");
        assert_eq!(result.outcome, TaskOutcome::Success, "{findings}");
        assert_eq!(result.final_answer.as_deref(), Some(findings));
    }
}
