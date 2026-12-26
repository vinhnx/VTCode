use super::*;

/// Workspace with pending verification debt and the given script in place.
#[cfg(unix)]
async fn edited_workspace(script: &str, body: &str) -> (tempfile::TempDir, ToolRegistry) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(script);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, body).unwrap();
    let registry = ToolRegistry::new(dir.path().to_path_buf()).await;
    registry.allow_all_tools().await.unwrap();
    let mut commands = registry.commands_config();
    commands.allow_list.extend(["python3".into(), "bash".into()]);
    registry.apply_commands_config(&commands);
    registry
        .execute_tool(tools::WRITE_FILE, json!({"path":"app.py", "content":"LIMIT = 2\n", "mode":"overwrite"}))
        .await
        .unwrap();
    assert!(registry.completion_verification_pending());
    (dir, registry)
}

#[cfg(unix)]
async fn run(registry: &ToolRegistry, command: &str) -> i64 {
    let args = json!({"cmd":command, "yield_time_ms":10000});
    let output = registry.execute_tool(tools::EXEC_COMMAND, args).await.unwrap();
    output["exit_code"].as_i64().unwrap_or_else(|| panic!("{output}"))
}

/// The agent wrote the project's check script, ran it alone twice with exit 0,
/// and the run was still reported as unverified.
#[cfg(unix)]
#[tokio::test]
async fn passing_project_check_script_verifies_an_edit_and_a_failing_one_does_not() {
    // Keep the passing edit a different size: Python bytecode caches validate
    // source using its mtime and size, and consecutive writes can share an
    // mtime tick on CI filesystems.
    let body = "import sys, app\nsys.exit(0 if app.LIMIT == 300 else 1)\n";
    let (_dir, registry) = edited_workspace("check_limit.py", body).await;

    assert_eq!(run(&registry, "python3 check_limit.py").await, 1);
    assert!(registry.completion_verification_pending(), "a failing check must not verify the edit");

    let fix = json!({"path":"app.py", "content":"LIMIT = 300\n", "mode":"overwrite"});
    registry.execute_tool(tools::WRITE_FILE, fix).await.unwrap();
    assert_eq!(run(&registry, "python3 check_limit.py").await, 0);
    assert!(!registry.completion_verification_pending(), "a passing check must verify the edit");

    let later = json!({"path":"app.py", "content":"LIMIT = 4\n", "mode":"overwrite"});
    registry.execute_tool(tools::WRITE_FILE, later).await.unwrap();
    assert!(registry.completion_verification_pending(), "a later edit must need a new check");
}

/// A script that rewrites code while it "checks" leaves that code unchecked.
#[cfg(unix)]
#[tokio::test]
async fn project_check_script_that_edits_the_workspace_does_not_verify() {
    let body = "open('app.py', 'w').write('LIMIT = 9\\n')\n";
    let (dir, registry) = edited_workspace("scripts/verify_limit.py", body).await;

    assert_eq!(run(&registry, "python3 scripts/verify_limit.py").await, 0);
    assert_eq!(std::fs::read_to_string(dir.path().join("app.py")).unwrap(), "LIMIT = 9\n");
    assert!(registry.completion_verification_pending());
}

#[cfg(unix)]
#[tokio::test]
async fn only_a_check_script_of_this_project_run_alone_is_a_verifier() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("check_outside.py"), "").unwrap();
    let (dir, registry) = edited_workspace("scripts/check_docs.py", "").await;
    for name in [
        "scripts/verify-docs.sh",
        "scripts/test.sh",
        "scripts/test_docs.py",
        "scripts/build_docs.py",
        "checkout.py",
    ] {
        std::fs::write(dir.path().join(name), "").unwrap();
    }
    std::os::unix::fs::symlink(outside.path().join("check_outside.py"), dir.path().join("check_link.py")).unwrap();
    let is_verifier =
        |command: &str| registry.is_completion_verifier_call(tools::EXEC_COMMAND, &json!({"cmd":command}));

    let absolute = format!("python3 {}/scripts/check_docs.py", dir.path().display());
    for command in [
        "python3 scripts/check_docs.py",
        "python3 ./scripts/check_docs.py",
        "python3 scripts/check_docs.py 2>&1",
        "uv run python scripts/check_docs.py",
        "bash scripts/verify-docs.sh",
        "./scripts/test.sh",
        absolute.as_str(),
    ] {
        assert!(is_verifier(command), "{command}");
    }

    let outside_path = format!("python3 {}/check_outside.py", outside.path().display());
    for command in [
        // Not named as a check, or only sharing a prefix with one.
        "python3 scripts/build_docs.py",
        "python3 checkout.py",
        // Running a pytest-style file directly defines tests and runs none.
        "python3 scripts/test_docs.py",
        // Not this project's file.
        "python3 check_missing.py",
        "python3 check_link.py",
        "python3 ../check_outside.py",
        outside_path.as_str(),
        // Arguments can select another target or a mode that checks nothing.
        "python3 scripts/check_docs.py --help",
        "python3 scripts/check_docs.py --fix",
        "python3 scripts/check_docs.py /tmp/other",
        // The script is not what runs, or its exit status is masked.
        "python3 -c pass scripts/check_docs.py",
        "bash -n scripts/verify-docs.sh",
        "echo scripts/check_docs.py",
        "PYTHONPATH=/tmp python3 scripts/check_docs.py",
        "python3 scripts/check_docs.py; true",
        "python3 scripts/check_docs.py || true",
        "python3 scripts/check_docs.py | tail -1",
        "python3 scripts/check_docs.py &",
        "python3 scripts/check_docs.py $(id)",
    ] {
        assert!(!is_verifier(command), "{command}");
    }
}

/// Recognition is evidence accounting. A script name must never make a command
/// look read-only to planning or permission checks.
#[test]
fn a_check_name_grants_no_read_only_status() {
    let args = json!({"cmd":"python3 scripts/check_docs.py"});
    assert_eq!(
        tool_intent::classify_shell_activity(tools::EXEC_COMMAND, &json!({"cmd":"python3 scripts/check_anything.py"})),
        tool_intent::ShellActivity::Mutation
    );
    assert!(tool_intent::classify_tool_intent(tools::EXEC_COMMAND, &args).mutating);
}
