use super::*;

pub(super) async fn python_registry(dir: &std::path::Path) -> ToolRegistry {
    let registry = ToolRegistry::new(dir.to_path_buf()).await;
    registry.allow_all_tools().await.unwrap();
    let mut commands = registry.commands_config();
    commands.allow_list.push("python3".into());
    registry.apply_commands_config(&commands);
    registry
}

pub(super) async fn run(registry: &ToolRegistry, command: &str) -> Value {
    let args = json!({"cmd":command, "yield_time_ms":10000});
    registry.execute_tool(tools::EXEC_COMMAND, args).await.unwrap()
}

/// Sessions 20261121T151315Z / 20261123T073213Z / 20261119T182737Z: commands
/// the static classifier cannot prove read-only (commits, OS automation,
/// screenshots to /tmp) forced a harness `cargo check` with no code changed.
#[cfg(unix)]
#[tokio::test]
async fn unprovable_command_without_workspace_change_incurs_no_debt() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lib.rs"), "fn a() {}\n").unwrap();
    let outside = tempfile::tempdir().unwrap();
    let registry = python_registry(dir.path()).await;

    let target = outside.path().join("shot.png");
    let command = format!("python3 -c 'open(\"{}\", \"w\").write(\"png\")'", target.display());
    let output = run(&registry, &command).await;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert!(target.exists(), "command must really have run: {output}");
    assert!(!registry.completion_verification_pending(), "outside write must not need verification");
}

#[cfg(unix)]
#[tokio::test]
async fn unprovable_command_that_edits_the_workspace_still_incurs_debt() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lib.rs"), "fn a() {}\n").unwrap();
    let registry = python_registry(dir.path()).await;

    let output = run(&registry, "python3 -c 'open(\"lib.rs\", \"w\").write(\"fn b() {}\\n\")'").await;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert_eq!(std::fs::read_to_string(dir.path().join("lib.rs")).unwrap(), "fn b() {}\n");
    assert!(registry.completion_verification_pending(), "workspace edit must need verification");
}

/// Running Python leaves bytecode caches beside the source. They are output,
/// not an edit, so neither creating nor removing them may ask for a check.
#[cfg(unix)]
#[tokio::test]
async fn python_bytecode_caches_are_not_code_changes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("deliver.py"), "RETRIES = 3\n").unwrap();
    let registry = python_registry(dir.path()).await;

    let output = run(&registry, "python3 -c 'import sys; sys.dont_write_bytecode = False; import deliver'").await;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert!(dir.path().join("__pycache__").is_dir(), "the import must have written a cache: {output}");
    assert!(!registry.completion_verification_pending(), "writing a cache must not need verification");

    let output = run(&registry, "python3 -c 'import shutil; shutil.rmtree(\"__pycache__\")'").await;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert!(!dir.path().join("__pycache__").exists(), "{output}");
    assert!(!registry.completion_verification_pending(), "removing a cache must not need verification");
}

#[cfg(unix)]
#[tokio::test]
async fn passing_unittest_run_verifies_an_edit_and_a_failing_one_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let suite = "import unittest, calc\nclass T(unittest.TestCase):\n    def test_two(self):\n        self.assertEqual(calc.two(), 2)\n";
    std::fs::write(dir.path().join("test_calc.py"), suite).unwrap();
    let registry = python_registry(dir.path()).await;

    let write = |body: &str| json!({"path":"calc.py", "content":body, "mode":"overwrite"});
    registry
        .execute_tool(tools::WRITE_FILE, write("def two():\n    return 33\n"))
        .await
        .unwrap();
    assert!(registry.completion_verification_pending());
    let output = run(&registry, "python3 -m unittest test_calc").await;
    assert_eq!(output["exit_code"], 1, "{output}");
    assert!(registry.completion_verification_pending(), "a failing suite must not verify the edit");

    registry
        .execute_tool(tools::WRITE_FILE, write("def two():\n    return 2\n"))
        .await
        .unwrap();
    let output = run(&registry, "python3 -m unittest test_calc").await;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert!(!registry.completion_verification_pending(), "a passing suite must verify the edit");
}
