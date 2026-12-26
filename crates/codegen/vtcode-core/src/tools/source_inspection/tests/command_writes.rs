use super::*;

#[tokio::test]
async fn command_caused_write_refreshes_conflict_baseline() {
    let (dir, registry) = fixture().await;
    let path = dir.path().join("sample.md");
    let monitor = registry.edited_file_monitor_ref();
    monitor.track_read(&path).await.unwrap();

    let rewrite = json!({"cmd":"printf 'rewritten\\nby command\\n' > sample.md", "yield_time_ms":20000});
    let output = {
        let _exemption = registry.trusted_user_command_exemption(&rewrite).unwrap();
        registry.execute_tool(tools::EXEC_COMMAND, rewrite).await.unwrap()
    };
    assert_eq!(output["exit_code"], 0, "{output}");
    assert!(
        monitor.detect_conflict(&path, None, None).await.unwrap().is_none(),
        "command-caused write must not surface as an external conflict: {output}"
    );
}

#[tokio::test]
async fn unrelated_mutating_command_does_not_clear_external_edit_conflict() {
    let (dir, registry) = fixture().await;
    let path = dir.path().join("sample.md");
    let monitor = registry.edited_file_monitor_ref();
    monitor.track_read(&path).await.unwrap();
    std::fs::write(&path, "external edit\n").unwrap();

    let unrelated = json!({"cmd":"printf 'scratch\\n' > scratch.txt", "yield_time_ms":20000});
    let output = {
        let _exemption = registry.trusted_user_command_exemption(&unrelated).unwrap();
        registry.execute_tool(tools::EXEC_COMMAND, unrelated).await.unwrap()
    };
    assert_eq!(output["exit_code"], 0, "{output}");
    assert!(
        monitor.detect_conflict(&path, None, None).await.unwrap().is_some(),
        "an unrelated command must not launder a prior external edit: {output}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn command_write_during_wait_refreshes_conflict_baseline() {
    let (dir, registry) = fixture().await;
    let path = dir.path().join("sample.md");
    let monitor = registry.edited_file_monitor_ref();
    monitor.track_read(&path).await.unwrap();

    // Yield while the command is still sleeping, so only the follow-up wait
    // observes the rewrite.
    let run = json!({"cmd":"sleep 1; printf 'waited rewrite\\n' > sample.md", "yield_time_ms":10});
    let output = {
        let _exemption = registry.trusted_user_command_exemption(&run).unwrap();
        registry.execute_tool(tools::EXEC_COMMAND, run).await.unwrap()
    };
    assert_eq!(output["is_exited"], false, "{output}");
    let session_id = output["session_id"].as_str().expect("running session id").to_string();

    let wait = json!({"session_id":session_id, "action":"wait", "wait_timeout_seconds":5});
    let output = registry.execute_tool(tools::WRITE_STDIN, wait).await.unwrap();
    assert_eq!(output["exit_code"], 0, "{output}");
    assert!(
        monitor.detect_conflict(&path, None, None).await.unwrap().is_none(),
        "a write completed during write_stdin wait must not surface as a conflict: {output}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn read_only_session_wait_does_not_adopt_an_external_edit() {
    let (dir, registry) = fixture().await;
    let path = dir.path().join("sample.md");
    let monitor = registry.edited_file_monitor_ref();
    monitor.track_read(&path).await.unwrap();

    // `tail -f` is classified read-only, so a wait that observes an external
    // edit must leave that conflict intact.
    let run = json!({"cmd":"tail -f /dev/null", "yield_time_ms":50});
    let output = {
        let _exemption = registry.trusted_user_command_exemption(&run).unwrap();
        registry.execute_tool(tools::EXEC_COMMAND, run).await.unwrap()
    };
    assert_eq!(output["is_exited"], false, "{output}");
    let session_id = output["session_id"].as_str().expect("running session id").to_string();

    let edit_path = path.clone();
    let editor = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        std::fs::write(edit_path, "external during wait\n").unwrap();
    });
    let wait = json!({"session_id":session_id, "action":"wait", "wait_timeout_seconds":1});
    let output = registry.execute_tool(tools::WRITE_STDIN, wait).await.unwrap();
    editor.join().unwrap();
    assert!(
        monitor.detect_conflict(&path, None, None).await.unwrap().is_some(),
        "a read-only session must not adopt an external edit made during its wait: {output}"
    );
    let _ = registry.terminate_all_exec_sessions_async().await;
}

#[tokio::test]
async fn truncated_failed_and_compound_shell_output_never_refreshes_conflict_baseline() {
    let (dir, registry) = fixture().await;
    let path = dir.path().join("sample.md");
    let monitor = registry.edited_file_monitor_ref();
    monitor.track_read(&path).await.unwrap();
    std::fs::write(&path, "new content\n").unwrap();
    for (args, output) in [
        (json!({"cmd":"cat sample.md"}), json!({"exit_code":1,"output":"new content\n"})),
        (json!({"cmd":"cat sample.md"}), json!({"exit_code":0,"success":false,"output":"new content\n"})),
        (json!({"cmd":"cat sample.md"}), json!({"exit_code":0,"cancelled":true,"output":"new content\n"})),
        (json!({"cmd":"cat sample.md"}), json!({"exit_code":0,"truncated":true,"output":"new content\n"})),
        (
            json!({"cmd":"cat sample.md"}),
            json!({"exit_code":0,"output":"new content\n","output_truncated":true}),
        ),
        (
            json!({"cmd":"cat sample.md"}),
            json!({"exit_code":0,"output":"new content\n","spool_path":"spool.txt"}),
        ),
        (json!({"cmd":"cat sample.md; true"}), json!({"exit_code":0,"output":"new content\n"})),
    ] {
        registry.observe_source_output(tools::EXEC_COMMAND, &args, &output).await;
        assert!(monitor.detect_conflict(&path, None, None).await.unwrap().is_some(), "{args}: {output}");
    }
}
