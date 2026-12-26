//! Output of a read-only command is reused only while the files stay as they were.
#![cfg(unix)]

use super::*;

async fn registry(dir: &TempDir) -> ToolRegistry {
    std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
    let registry = ToolRegistry::new(dir.path().to_path_buf()).await;
    registry.allow_all_tools().await.unwrap();
    let mut commands = registry.commands_config();
    commands.allow_list.push("python3".into());
    registry.apply_commands_config(&commands);
    registry
}

async fn run(registry: &ToolRegistry, command: &str) -> Value {
    let args = json!({"cmd": command, "yield_time_ms": 10000});
    registry.execute_tool(tools::EXEC_COMMAND, args).await.unwrap()
}

async fn patch(registry: &ToolRegistry, body: &str) {
    let args = json!({"input": format!("*** Begin Patch\n{body}\n*** End Patch\n")});
    let output = registry.execute_tool(tools::APPLY_PATCH, args).await.unwrap();
    assert_eq!(output["success"], true, "{output}");
}

fn text(output: &Value) -> String {
    assert!(output.get("error").is_none(), "{output}");
    output["output"].as_str().unwrap_or_default().to_owned()
}

#[tokio::test]
async fn an_unchanged_workspace_reuses_the_output() {
    let dir = TempDir::new().unwrap();
    let registry = registry(&dir).await;
    run(&registry, "ls -la").await;
    assert_eq!(run(&registry, "ls -la").await["reused_recent_result"], true);
}

#[tokio::test]
async fn a_patch_makes_earlier_output_outdated() {
    let dir = TempDir::new().unwrap();
    let registry = registry(&dir).await;
    assert!(!text(&run(&registry, "ls -la").await).contains("new.txt"));
    patch(&registry, "*** Add File: new.txt\n+two").await;
    let output = run(&registry, "ls -la").await;
    assert!(text(&output).contains("new.txt"), "{output}");
    assert!(output.get("reused_recent_result").is_none(), "{output}");
}

#[tokio::test]
async fn a_command_that_may_write_makes_earlier_output_outdated() {
    let dir = TempDir::new().unwrap();
    let registry = registry(&dir).await;
    assert!(text(&run(&registry, "ls -la").await).contains("a.txt"));
    let removed = run(&registry, "python3 -c 'import os; os.remove(\"a.txt\")'").await;
    assert_eq!(removed["exit_code"], 0, "{removed}");
    assert!(!text(&run(&registry, "ls -la").await).contains("a.txt"));
}

/// Looking again after every change is progress, so it is never blocked.
#[tokio::test]
async fn looking_after_each_change_is_not_a_loop() {
    let dir = TempDir::new().unwrap();
    let registry = registry(&dir).await;
    for round in 0..8 {
        let made = run(&registry, &format!("python3 -c 'open(\"f{round}\", \"w\")'")).await;
        assert_eq!(made["exit_code"], 0, "{made}");
        let output = run(&registry, "ls -la").await;
        assert!(text(&output).contains(&format!("f{round}")), "round {round}: {output}");
    }
}
