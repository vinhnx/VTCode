use super::*;

#[test]
fn recent_records_and_failures_respect_count_and_chronology() {
    let history = ToolExecutionHistory::new(10);
    for index in 0..5 {
        let record = if index % 2 == 0 {
            ToolExecutionRecord::new(format!("tool_{index}"), json!({}), Ok(json!("ok")))
        } else {
            ToolExecutionRecord::new(format!("tool_{index}"), json!({}), Err(format!("failed {index}")))
        };
        history.add_record(record);
    }

    let recent = history.get_recent_records(10);
    assert_eq!(recent.len(), 5);
    // Chronological order: earliest first.
    assert_eq!(recent.first().expect("first").tool_name, "tool_0");
    assert_eq!(recent.last().expect("last").tool_name, "tool_4");

    // count=0 boundary yields nothing without panic.
    assert!(history.get_recent_records(0).is_empty());
    assert!(history.get_recent_failures(0).is_empty());

    // More failures exist than requested: the newest wins, oldest first.
    assert_eq!(recent.len(), 5);
    let failures = history.get_recent_failures(1);
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].tool_name, "tool_3");

    let failures = history.get_recent_failures(10);
    assert_eq!(failures.iter().map(|r| r.tool_name.as_str()).collect::<Vec<_>>(), vec!["tool_1", "tool_3"]);
}
#[test]
fn finds_recent_spooled_result() {
    let args = json!({"command": "git diff"});
    let temp = tempdir().unwrap();
    let history = ToolExecutionHistory::with_workspace_root(10, temp.path().to_path_buf());
    let spool_path = ".vtcode/context/tool_outputs/spooled-output.txt";
    let full_path = temp.path().join(spool_path);
    std::fs::create_dir_all(full_path.parent().expect("spool parent")).unwrap();
    std::fs::write(&full_path, "diff output").unwrap();
    let result = json!({
        "spool_path": spool_path,
        "spool_state": "completed",
        "spooled_bytes": 11,
        "spool_sha256": vtcode_commons::utils::calculate_sha256(b"diff output"),
        "success": true
    });

    history.add_record(ToolExecutionRecord::new("run_pty_cmd".to_string(), args.clone(), Ok(result.clone())));

    let found = history.find_recent_spooled_result("run_pty_cmd", &args, Duration::from_secs(60));
    assert_eq!(found, Some(result));

    std::fs::write(&full_path, "changed-out").unwrap();
    assert!(
        history
            .find_recent_spooled_result("run_pty_cmd", &args, Duration::from_secs(60))
            .is_none()
    );
}
#[test]
fn ignores_non_spooled_or_stale_results() {
    let history = ToolExecutionHistory::new(10);
    let args = json!({"path": "README.md"});

    let mut record = ToolExecutionRecord::new("read_file".to_string(), args.clone(), Ok(json!({"content": "small"})));
    record.timestamp = SystemTime::UNIX_EPOCH;
    history.add_record(record);

    let found = history.find_recent_spooled_result("read_file", &args, Duration::from_secs(60));
    assert!(found.is_none());
}
#[test]
fn ignores_spooled_result_when_spool_file_is_missing() {
    let history = ToolExecutionHistory::new(10);
    let args = json!({"command": "cargo clippy"});
    let missing_spool_path = tempdir().unwrap().path().join("missing_spool.txt");
    let result = json!({
        "spool_path": missing_spool_path,
        "success": true
    });

    history.add_record(ToolExecutionRecord::new("run_pty_cmd".to_string(), args.clone(), Ok(result)));

    let found = history.find_recent_spooled_result("run_pty_cmd", &args, Duration::from_secs(60));
    assert!(found.is_none());
}
#[test]
fn find_recent_successful_result_skips_missing_spool_file() {
    let history = ToolExecutionHistory::new(10);
    let args = json!({"command": "cargo clippy"});
    let missing_spool_path = tempdir().unwrap().path().join("missing_spool.txt");
    let result = json!({
        "spool_path": missing_spool_path,
        "success": true
    });

    history.add_record(ToolExecutionRecord::new("run_pty_cmd".to_string(), args.clone(), Ok(result)));

    let found = history.find_recent_successful_result("run_pty_cmd", &args, Duration::from_secs(60));
    assert!(found.is_none());
}
