use serde_json::json;

use super::*;
use crate::subagents::owned_commands::OwnedCommands;
use crate::tools::registry::ToolRegistry;

async fn running_command(workspace: &std::path::Path) -> (ToolRegistry, u32) {
    let registry = ToolRegistry::new(workspace.to_path_buf()).await;
    let _ = registry
        .execute_harness_command_session(json!({"action": "run", "command": "sleep 60", "background": true}))
        .await
        .expect("command");
    let sessions = registry.exec_session_manager().background_session_snapshots().await;
    let pid = sessions[0].metadata.child_pid.expect("pid");
    (registry, pid)
}

async fn ends(pid: u32) -> bool {
    tokio::time::timeout(Duration::from_secs(5), async {
        while vtcode_bash_runner::process_group::is_process_running(pid) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .is_ok()
}

#[tokio::test]
#[cfg(unix)]
async fn a_stopped_agent_does_not_leave_its_commands_running() {
    let temp = TempDir::new().expect("tempdir");
    let (registry, pid) = running_command(temp.path()).await;
    let run = tokio::spawn(async move {
        let _owned = OwnedCommands::new(registry);
        std::future::pending::<()>().await;
    });
    tokio::task::yield_now().await;
    assert!(vtcode_bash_runner::process_group::is_process_running(pid));

    run.abort();
    assert!(ends(pid).await);
}

#[tokio::test]
#[cfg(unix)]
async fn a_finished_run_confirms_that_its_commands_ended() {
    let temp = TempDir::new().expect("tempdir");
    let (registry, pid) = running_command(temp.path()).await;
    let mut owned = OwnedCommands::new(registry);
    assert!(owned.end().await);
    assert!(ends(pid).await);
    assert!(owned.end().await, "nothing is left");
}
