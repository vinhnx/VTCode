use super::*;

async fn python_registry(dir: &std::path::Path) -> ToolRegistry {
    let registry = ToolRegistry::new(dir.to_path_buf()).await;
    registry.allow_all_tools().await.unwrap();
    let mut commands = registry.commands_config();
    commands.allow_list.push("python3".into());
    registry.apply_commands_config(&commands);
    registry
}

async fn run(registry: &ToolRegistry, command: &str) -> Value {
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
