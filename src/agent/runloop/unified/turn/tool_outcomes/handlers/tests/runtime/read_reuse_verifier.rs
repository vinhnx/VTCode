use super::*;

#[cfg(unix)]
#[tokio::test]
async fn masked_checker_feedback_is_bounded_and_standalone_verification_continues_loop() {
    let mut backing = TestContextBacking::new().await;
    backing.select_build_primary_agent();
    let workspace = backing.sample_file.parent().unwrap().to_path_buf();
    std::fs::create_dir(workspace.join("scripts")).unwrap();
    let checker = workspace.join("scripts/check_markdown.py");
    std::fs::write(&checker, "import sys, time, pathlib\nwhile not pathlib.Path('release-checker').exists(): time.sleep(0.01)\nprint('README: checker failed')\nsys.exit(7)\n").unwrap();
    let masked = json!({"cmd":"python3 scripts/check_markdown.py; echo \"lint exit: $?\"", "workdir":workspace, "yield_time_ms":250});
    let standalone = json!({"cmd":"python3 scripts/check_markdown.py", "workdir":workspace});
    let patch = json!({"input":"*** Begin Patch\n*** Update File: sample.txt\n@@\n-hello\n+continued after verification\n*** End Patch\n"});
    for (name, args) in [
        (tool_names::EXEC_COMMAND, &masked),
        (tool_names::EXEC_COMMAND, &standalone),
        (tool_names::WRITE_STDIN, &json!({"session_id":"placeholder", "chars":""})),
        (tool_names::APPLY_PATCH, &patch),
    ] {
        cache_tool_permission(&mut backing, name, args, PermissionGrant::Permanent).await;
    }
    let mut tracker = LoopTracker::new();
    let mut modified = BTreeSet::new();
    let mut ctx = backing.turn_processing_context();
    ctx.tool_registry
        .set_inspection_mode(vtcode_core::config::core::agent::InspectionMode::Off);
    let mut outcome_ctx = ToolOutcomeContext {
        ctx: &mut ctx,
        repeated_tool_attempts: &mut tracker,
        turn_modified_files: &mut modified,
    };
    for index in 0..2 {
        let mut call_id = format!("masked_checker_{index}");
        let call = PreparedAssistantToolCall::new(uni::ToolCall::function(
            call_id.clone(),
            tool_names::EXEC_COMMAND.to_string(),
            serde_json::to_string(&masked).unwrap(),
        ));
        assert!(handle_tool_calls(&mut outcome_ctx, &[call]).await.unwrap().is_none());
        let output = outcome_ctx
            .ctx
            .working_history
            .iter()
            .find(|message| message.tool_call_id.as_deref() == Some(&call_id))
            .unwrap()
            .content
            .as_text();
        let first: serde_json::Value = serde_json::from_str(&output).unwrap();
        let mut delivered = first["output"].as_str().unwrap_or_default().to_string();
        if index == 0 {
            std::fs::write(workspace.join("release-checker"), "release").unwrap();
            assert!(first.get("exit_code").is_none());
            assert!(first["next_wait_args"]["session_id"].is_string(), "expected a running session: {first}");
            assert!(!outcome_ctx.repeated_tool_attempts.piped_verification_notice_pending);
            assert!(
                !outcome_ctx
                    .ctx
                    .working_history
                    .iter()
                    .any(|message| message.content.as_text().contains("Verification was not recorded because"))
            );
        }
        // A loaded machine may not finish even the second run within its yield.
        if first.get("exit_code").is_none() {
            call_id = format!("masked_checker_poll_{index}");
            let poll = PreparedAssistantToolCall::new(uni::ToolCall::function(
                call_id.clone(),
                tool_names::WRITE_STDIN.to_string(),
                serde_json::to_string(&json!({"session_id":first["next_wait_args"]["session_id"], "action":"wait", "wait_timeout_seconds":10}))
                    .unwrap(),
            ));
            assert!(handle_tool_calls(&mut outcome_ctx, &[poll]).await.unwrap().is_none());
        }
        let output = outcome_ctx
            .ctx
            .working_history
            .iter()
            .find(|message| message.tool_call_id.as_deref() == Some(&call_id))
            .unwrap()
            .content
            .as_text();
        let payload: serde_json::Value = serde_json::from_str(&output).unwrap();
        // The wait returns only output the first call had not delivered.
        if call_id.starts_with("masked_checker_poll") {
            delivered.push_str(payload["output"].as_str().unwrap_or_default());
        }
        assert!(delivered.contains("lint exit: 7"), "the checker must really have failed: {output}");
        assert_eq!(payload["exit_code"], 0, "the final echo masks the checker's failure");
        let notice_count = outcome_ctx
            .ctx
            .working_history
            .iter()
            .filter(|message| {
                message.role == uni::MessageRole::System
                    && message.content.as_text().contains("Verification was not recorded because")
            })
            .count();
        assert_eq!(notice_count, 1, "repeated completed calls must not repeat coaching");
        if index == 0 {
            let history = &outcome_ctx.ctx.working_history;
            let output_index = history
                .iter()
                .position(|message| message.tool_call_id.as_deref() == Some(&call_id))
                .unwrap();
            let notice_index = history
                .iter()
                .position(|message| {
                    message.role == uni::MessageRole::System
                        && message.content.as_text().contains("Verification was not recorded because")
                })
                .unwrap();
            assert!(output_index < notice_index, "coaching must follow the tool's evidence");
        }
        assert!(!outcome_ctx.repeated_tool_attempts.verification_is_pending());
    }
    std::fs::write(&checker, "print('README: checker passed')\n").unwrap();
    outcome_ctx.repeated_tool_attempts.mark_verification_pending();
    assert!(
        handle_single_tool_call(&mut outcome_ctx, "standalone_checker", tool_names::EXEC_COMMAND, standalone)
            .await
            .unwrap()
            .is_none()
    );
    assert!(!outcome_ctx.repeated_tool_attempts.verification_is_pending());
    assert!(
        handle_single_tool_call(&mut outcome_ctx, "verified_edit", tool_names::APPLY_PATCH, patch)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(std::fs::read_to_string(workspace.join("sample.txt")).unwrap(), "continued after verification\n");
    assert_eq!(outcome_ctx.ctx.harness_state.blocked_tool_calls, 0);
    assert!(!outcome_ctx.ctx.is_recovery_active());
}

#[cfg(unix)]
#[tokio::test]
async fn filtered_verifier_failure_grants_repair_and_success_continues_loop() {
    let mut backing = TestContextBacking::new().await;
    backing.select_build_primary_agent();
    let workspace = backing.sample_file.parent().unwrap().to_path_buf();
    std::fs::create_dir(workspace.join("scripts")).unwrap();
    let checker = workspace.join("scripts/check_markdown.py");
    let command = "python3 scripts/check_markdown.py 2>&1 | grep";
    let args = json!({"cmd":command, "raw_command":command, "args":["README"], "workdir":workspace});
    cache_tool_permission(&mut backing, tool_names::EXEC_COMMAND, &args, PermissionGrant::Permanent).await;
    let patch = json!({"input":"*** Begin Patch\n*** Update File: sample.txt\n@@\n-hello\n+verified continuation\n*** End Patch\n"});
    cache_tool_permission(&mut backing, tool_names::APPLY_PATCH, &patch, PermissionGrant::Permanent).await;
    // Completion debt belongs to observed code mutations, not the local snapshot alone.
    let setup_patch = json!({"input":"*** Begin Patch\n*** Add File: verification_fixture.rs\n+pub fn requires_verification() {}\n*** End Patch\n"});
    cache_tool_permission(&mut backing, tool_names::APPLY_PATCH, &setup_patch, PermissionGrant::Permanent).await;
    let mut tracker = LoopTracker::new();
    let mut modified = BTreeSet::new();
    let mut ctx = backing.turn_processing_context();
    let mut outcome_ctx = ToolOutcomeContext {
        ctx: &mut ctx,
        repeated_tool_attempts: &mut tracker,
        turn_modified_files: &mut modified,
    };
    handle_single_tool_call(&mut outcome_ctx, "establish_verification_debt", tool_names::APPLY_PATCH, setup_patch)
        .await
        .unwrap();
    assert!(workspace.join("verification_fixture.rs").is_file(), "fixture must establish a real code mutation");
    assert!(outcome_ctx.ctx.tool_registry.completion_verification_pending());
    assert!(outcome_ctx.repeated_tool_attempts.verification_is_pending());
    for (exit, pending) in [(7, true), (0, false)] {
        std::fs::write(
            &checker,
            format!("import sys\nprint('README: checker output')\nprint('unrelated output')\nsys.exit({exit})\n"),
        )
        .unwrap();
        let start = outcome_ctx.ctx.working_history.len();
        handle_single_tool_call(
            &mut outcome_ctx,
            &format!("filtered_check_{exit}"),
            tool_names::EXEC_COMMAND,
            args.clone(),
        )
        .await
        .unwrap();
        let output = outcome_ctx.ctx.working_history[start..]
            .iter()
            .filter(|message| message.role == uni::MessageRole::Tool)
            .map(|message| message.content.as_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            outcome_ctx.repeated_tool_attempts.verification_is_pending(),
            pending,
            "exit={exit}; tool responses: {output}"
        );
        assert!(output.contains("README: checker output"), "{output}");
        assert!(!output.contains("unrelated output"), "filter must be preserved: {output}");
        assert_eq!(outcome_ctx.ctx.harness_state.blocked_tool_calls, 0);
    }
    handle_single_tool_call(&mut outcome_ctx, "after_filtered_verification", tool_names::APPLY_PATCH, patch)
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(workspace.join("sample.txt")).unwrap(), "verified continuation\n");
    assert!(!outcome_ctx.ctx.is_recovery_active());
}

#[tokio::test]
async fn repeated_paginated_sed_reads_eventually_trip_per_file_path_cap() {
    // turn_911-style regression: simple `sed -n` pagination should behave like
    // file reads. Different ranges must not trip the identical-slice family
    // cap, but repeated exploration of the same file should still block that
    // path without disabling unrelated reads or edits for the turn.
    let mut backing = TestContextBacking::new().await;
    backing.select_build_primary_agent();
    let sample_file = backing.sample_file.clone();
    std::fs::write(&sample_file, (1..=16).map(|idx| format!("line {idx}\n")).collect::<String>())
        .expect("rewrite sample file");
    let sample_path = sample_file.to_string_lossy().to_string();
    let other_file = sample_file.with_file_name("other.txt");
    std::fs::write(&other_file, "other evidence\n").expect("write unrelated read fixture");
    let patch_args = json!({
        "input": "*** Begin Patch\n*** Update File: sample.txt\n@@\n-line 1\n+edited line 1\n*** End Patch\n"
    });
    cache_tool_permission(&mut backing, tool_names::APPLY_PATCH, &patch_args, PermissionGrant::Permanent).await;

    let mut repeated_tool_attempts = LoopTracker::new();
    let mut turn_modified_files = BTreeSet::new();
    let mut tp_ctx = backing.turn_processing_context();
    let mut outcome_ctx = ToolOutcomeContext {
        ctx: &mut tp_ctx,
        repeated_tool_attempts: &mut repeated_tool_attempts,
        turn_modified_files: &mut turn_modified_files,
    };

    let mut blocked_at = None;
    for idx in 1..=10 {
        let args = json!({
            "cmd": format!("sed -n '{idx},{idx}p' {sample_path}")
        });
        let execution_history_len = outcome_ctx.ctx.tool_registry.execution_history_len();
        let outcome =
            handle_single_tool_call(&mut outcome_ctx, &format!("sed_read_{idx}"), tool_names::EXEC_COMMAND, args)
                .await
                .expect("sed read should complete");

        if outcome_ctx
            .ctx
            .working_history
            .iter()
            .any(|message| message.content.as_text().contains("repeated_read_path"))
        {
            assert!(outcome.is_none(), "path-specific rejection should not schedule broad recovery");
            assert_eq!(
                outcome_ctx.ctx.tool_registry.execution_history_len(),
                execution_history_len,
                "the capped read must not execute"
            );
            blocked_at = Some(idx);
            break;
        }
    }

    assert_eq!(blocked_at, Some(7), "sed pagination should stop on the shared per-file-path cap");
    assert_eq!(
        outcome_ctx.ctx.harness_state.consecutive_same_file_read_family_calls, 1,
        "different sed ranges must reset the identical-slice family streak"
    );
    assert!(!outcome_ctx.ctx.is_recovery_active(), "path cap must not disable tools for the turn");
    assert!(
        outcome_ctx.ctx.working_history.iter().any(|message| {
            let content = message.content.as_text();
            content.contains("repeated_read_path")
                && content.contains("further reads of this path are blocked")
                && content.to_ascii_lowercase().contains("reads of other paths, edits")
        }),
        "path-cap error should explain its scope and available next actions"
    );

    let path_error_count_before_retry = outcome_ctx
        .ctx
        .working_history
        .iter()
        .filter(|message| message.content.as_text().contains("repeated_read_path"))
        .count();
    let execution_history_len_before_retry = outcome_ctx.ctx.tool_registry.execution_history_len();
    let repeated_path_read = handle_single_tool_call(
        &mut outcome_ctx,
        "sed_read_same_path_blocked",
        tool_names::EXEC_COMMAND,
        json!({"cmd": format!("sed -n '17,17p' {sample_path}")}),
    )
    .await
    .expect("a read of the capped path should be rejected");
    assert!(repeated_path_read.is_none(), "path-scoped blocks do not schedule recovery by themselves");
    assert_eq!(
        outcome_ctx.ctx.tool_registry.execution_history_len(),
        execution_history_len_before_retry,
        "a later read of the capped path must remain unexecuted"
    );
    assert_eq!(
        outcome_ctx
            .ctx
            .working_history
            .iter()
            .filter(|message| message.content.as_text().contains("repeated_read_path"))
            .count(),
        path_error_count_before_retry + 1,
        "the later read should receive a path-cap error"
    );
    assert!(!outcome_ctx.ctx.is_recovery_active(), "a repeated blocked read must remain path-scoped");

    let execution_history_len_before_other_read = outcome_ctx.ctx.tool_registry.execution_history_len();
    let unrelated_read = handle_single_tool_call(
        &mut outcome_ctx,
        "sed_read_other_path",
        tool_names::EXEC_COMMAND,
        json!({"cmd": format!("sed -n '1,1p' {}", other_file.display())}),
    )
    .await
    .expect("an unrelated read should execute");
    assert!(unrelated_read.is_none());
    assert!(
        outcome_ctx.ctx.tool_registry.execution_history_len() > execution_history_len_before_other_read,
        "an unrelated path read must execute after the capped path is blocked"
    );
    assert!(
        outcome_ctx
            .ctx
            .working_history
            .iter()
            .any(|message| message.content.as_text().contains("other evidence")),
        "the unrelated read should return its content"
    );

    let patch =
        handle_single_tool_call(&mut outcome_ctx, "patch_after_path_read_cap", tool_names::APPLY_PATCH, patch_args)
            .await
            .expect("an edit should execute after the path cap");
    assert!(patch.is_none());
    assert_eq!(
        std::fs::read_to_string(sample_file)
            .expect("read edited fixture")
            .lines()
            .next(),
        Some("edited line 1")
    );
    assert!(!outcome_ctx.ctx.is_recovery_active(), "productive tools should remain enabled");
}
