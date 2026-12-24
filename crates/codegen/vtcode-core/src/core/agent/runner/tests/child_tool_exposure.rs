//! Delegated children: every tool a child is offered must also be callable.

use super::*;
use crate::subagents::{build_child_config, filter_child_tools};
use crate::tools::registry::ToolRegistration;

/// Build a runner the way the child loop does, up to the toolset override.
async fn child_runner(workspace: &TempDir, agent: &str, profile: ToolProfile) -> (AgentRunner, Vec<String>) {
    let spec = vtcode_config::builtin_subagents()
        .into_iter()
        .find(|spec| spec.name == agent)
        .expect("builtin subagent");
    let model = ModelId::default();
    let mut parent = VTCodeConfig::default();
    parent.tools.profile = profile;
    // The provider runs its hosted tool search itself; it never reaches dispatch.
    parent.provider.anthropic.tool_search.enabled = false;
    let config = build_child_config(&parent, &spec, &model.as_str(), None, false);
    let mut runner = Box::pin(AgentRunner::new_with_bootstrap(
        crate::subagents::agent_type_for_spec(&spec),
        model,
        "test-key".to_string(),
        workspace.path().to_path_buf(),
        format!("thread-child-{agent}"),
        RunnerSettings { reasoning_effort: None, verbosity: None },
        None,
        ThreadBootstrap::new(None),
        Some(config),
    ))
    .await
    .expect("runner");
    runner.set_quiet(true);
    runner.set_subagent_mode(true);
    if spec.is_read_only() {
        runner.set_read_only_child();
    }
    runner.set_active_primary_agent(ActivePrimaryAgent::from_spec(&spec));
    let definitions = filter_child_tools(
        &spec,
        runner.build_universal_tools().await.expect("child tools"),
        spec.is_read_only(),
        false,
    );
    let names: Vec<String> = definitions.iter().map(|tool| tool.function_name().to_string()).collect();
    runner.set_tool_definitions_override(definitions);
    runner.enable_full_auto(&names).await;
    (runner, names)
}

const PROFILES: [ToolProfile; 2] = [ToolProfile::VtCode, ToolProfile::AdvancedVtCode];

#[tokio::test]
async fn every_tool_offered_to_a_builtin_child_is_callable() {
    for profile in PROFILES {
        for agent in ["explorer", "worker"] {
            let workspace = TempDir::new().expect("workspace");
            let (runner, names) = child_runner(&workspace, agent, profile).await;
            assert!(!names.is_empty(), "{agent} has no tools in {profile:?}");
            for name in &names {
                assert!(
                    runner.is_valid_tool(name).await,
                    "{agent} is offered `{name}` in {profile:?} but calling it is denied: {names:?}"
                );
            }
        }
    }
}

#[tokio::test]
async fn explorer_reads_a_line_range_and_cannot_write() {
    for profile in PROFILES {
        let workspace = TempDir::new().expect("workspace");
        fs::write(workspace.path().join("notes.txt"), "alpha\nbeta\ngamma\n").expect("fixture");
        let (runner, mut names) = child_runner(&workspace, "explorer", profile).await;
        names.sort();
        assert_eq!(names, [tools::CODE_SEARCH, tools::LIST_FILES, tools::READ_FILE], "{profile:?}");

        let mut state = AgentSessionState::new("thread-child-read".to_string(), 1, 8_000);
        // Models quote numbers; the published schema must not start rejecting them.
        for offset in [json!(2), json!("2")] {
            let prepared = runner
                .admit_tool_call(tools::READ_FILE, json!({"path": "notes.txt", "offset": offset}), &mut state)
                .expect("read is admitted");
            let output = runner
                .execute_prepared_tool_internal(&prepared)
                .await
                .result
                .expect("read succeeds");
            let content = output["content"].as_str().expect("content");
            assert!(content.contains("beta") && !content.contains("alpha"), "{content}");
        }

        for denied in [
            tools::WRITE_FILE,
            tools::EDIT_FILE,
            tools::APPLY_PATCH,
            tools::EXEC_COMMAND,
        ] {
            assert!(!runner.is_valid_tool(denied).await, "explorer must not call `{denied}` in {profile:?}");
        }
    }
}

#[tokio::test]
async fn writable_child_reads_through_exec_command_only() {
    let workspace = TempDir::new().expect("workspace");
    let (runner, names) = child_runner(&workspace, "worker", ToolProfile::VtCode).await;
    assert!(names.iter().any(|name| name == tools::EXEC_COMMAND));
    for tool in [tools::READ_FILE, tools::LIST_FILES] {
        assert!(!names.iter().any(|name| name == tool), "worker is offered `{tool}`");
        assert!(!runner.is_valid_tool(tool).await, "worker may call `{tool}`");
    }
}

#[tokio::test]
async fn read_deny_rule_blocks_a_namespaced_read_call() {
    // The deny must be judged against the canonical name, not the spelling.
    let workspace = TempDir::new().expect("workspace");
    let (mut runner, _) = child_runner(&workspace, "explorer", ToolProfile::VtCode).await;
    let mut state = AgentSessionState::new("thread-child-deny".to_string(), 1, 8_000);
    let call = json!({"path": "notes.txt"});
    assert!(runner.admit_tool_call("functions.read_file", call.clone(), &mut state).is_ok());

    let mut spec = vtcode_config::builtin_subagents()
        .into_iter()
        .find(|spec| spec.name == "explorer")
        .expect("explorer");
    spec.permissions.deny.push("Read".to_string());
    runner.set_active_primary_agent(ActivePrimaryAgent::from_spec(&spec));
    for name in [tools::READ_FILE, "functions.read_file"] {
        assert!(runner.admit_tool_call(name, call.clone(), &mut state).is_err(), "`{name}` escaped the deny rule");
    }
}

#[tokio::test]
async fn explorer_file_tools_stay_inside_the_workspace() {
    const SECRET: &str = "outside-secret-content";
    let root = TempDir::new().expect("root");
    let outside = root.path().join("outside");
    fs::create_dir(&outside).expect("outside directory");
    fs::write(outside.join("secret.txt"), SECRET).expect("outside file");
    let workspace = TempDir::new_in(root.path()).expect("workspace");
    fs::write(workspace.path().join("inside.txt"), "inside").expect("inside file");
    let mut escapes = vec!["../outside".to_string(), outside.display().to_string()];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, workspace.path().join("link")).expect("symlink");
        escapes.push("link".to_string());
    }

    let (runner, _) = child_runner(&workspace, "explorer", ToolProfile::VtCode).await;
    let mut state = AgentSessionState::new("thread-child-escape".to_string(), 1, 8_000);
    let inside = runner
        .admit_tool_call(tools::READ_FILE, json!({"path": "inside.txt"}), &mut state)
        .expect("inside read is admitted");
    assert!(runner.execute_prepared_tool_internal(&inside).await.result.is_ok());

    for directory in escapes {
        for (tool, path, leak) in [
            (tools::READ_FILE, format!("{directory}/secret.txt"), SECRET),
            (tools::LIST_FILES, directory.clone(), "secret.txt"),
        ] {
            // Refusing the call at admission is as good as failing it.
            let Ok(prepared) = runner.admit_tool_call(tool, json!({"path": path}), &mut state) else {
                continue;
            };
            let outcome = runner.execute_prepared_tool_internal(&prepared).await.result;
            assert!(outcome.is_err(), "`{tool}` followed `{path}` out of the workspace: {outcome:?}");
            assert!(!format!("{outcome:?}").contains(leak), "`{tool}` leaked through its error: {outcome:?}");
        }
    }
}

#[tokio::test]
async fn explorer_spends_its_read_budget_and_keeps_results_admitted_before_the_stop() {
    // Session audit, December 2026: 18 of 18 explorers ended on the fifth
    // consecutive read because a read-only child can never reset the navigation
    // streak, and calls admitted earlier in the same parallel batch were dropped.
    const CALLS: usize = 21;
    const EXECUTED: usize = crate::core::loop_detector::SUBAGENT_MAX_TOTAL_READONLY_CALLS - 1;
    let workspace = TempDir::new().expect("workspace");
    let mut reads = tool_call_response(tools::READ_FILE, json!({}));
    let mut calls = Vec::new();
    for index in 0..CALLS {
        fs::write(workspace.path().join(format!("part{index}.txt")), format!("body-{index}-end\n")).expect("fixture");
        calls.push(ToolCall::function(
            format!("read-{index}"),
            tools::READ_FILE.to_string(),
            json!({"path": format!("part{index}.txt")}).to_string(),
        ));
    }
    reads.tool_calls = Some(calls);
    let (mut runner, _) = child_runner(&workspace, "explorer", ToolProfile::VtCode).await;
    let provider = RecordingQueuedProvider::new(vec![reads, text_response("Findings: all parts inspected.")]);
    runner.provider_client = Box::new(provider.clone());

    let result = Box::pin(runner.execute_task(&task("Inspect parts", "explorer-budget"), &[]))
        .await
        .expect("run");

    assert_eq!(result.final_answer.as_deref(), Some("Findings: all parts inspected."));
    let requests = provider.recorded_requests();
    let messages = &requests.last().expect("synthesis request").messages;
    let response = |index: usize| {
        let id = format!("read-{index}");
        let matches: Vec<_> = messages
            .iter()
            .enumerate()
            .filter(|(_, message)| message.tool_call_id.as_deref() == Some(id.as_str()))
            .collect();
        assert_eq!(matches.len(), 1, "`{id}` needs exactly one response");
        (matches[0].0, matches[0].1.content.as_text().into_owned())
    };
    for index in 0..EXECUTED {
        let (_, text) = response(index);
        assert!(text.contains(&format!("body-{index}-end")), "read-{index} was dropped: {text}");
    }
    let mut last_response = 0;
    for index in EXECUTED..CALLS {
        let (position, text) = response(index);
        assert!(!text.contains(&format!("body-{index}-end")), "read-{index} ran past the budget");
        assert!(text.contains("not executed"), "{text}");
        last_response = last_response.max(position);
    }
    let directive = messages
        .iter()
        .position(|message| message.content.as_text().contains("Tools are disabled for this final turn"))
        .expect("synthesis directive");
    assert!(directive > last_response, "the directive must follow every tool response");
}

#[tokio::test]
async fn writable_child_keeps_the_navigation_streak_limit() {
    let workspace = TempDir::new().expect("workspace");
    let (runner, _) = child_runner(&workspace, "worker", ToolProfile::VtCode).await;
    let mut detector = runner.loop_detector.lock();
    let stops_at = (1..=20).find(|index| {
        detector
            .record_call(tools::CODE_SEARCH, &json!({"query": format!("term_{index}")}))
            .is_some_and(|message| message.starts_with(crate::core::loop_detector::HARD_STOP_PREFIX))
    });
    assert_eq!(stops_at, Some(crate::core::loop_detector::SUBAGENT_NAVIGATION_HARD_STOP_STREAK));
}

#[tokio::test]
async fn halting_failure_keeps_results_of_calls_that_ran_beside_it() {
    // Parallel calls have all finished by the time their results are recorded,
    // so a rate-limited sibling must not turn completed reads into lost calls.
    struct PartlyLimitedRead;
    #[async_trait::async_trait]
    impl Tool for PartlyLimitedRead {
        async fn execute(&self, args: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            if args["path"] == "limited.txt" {
                anyhow::bail!("HTTP 429: rate limit exceeded");
            }
            Ok(json!({"content": "completed-read-body"}))
        }
        fn name(&self) -> &str {
            tools::READ_FILE
        }
        fn description(&self) -> &str {
            "Rate limited for one path"
        }
    }

    let workspace = TempDir::new().expect("workspace");
    let (mut runner, _) = child_runner(&workspace, "explorer", ToolProfile::VtCode).await;
    assert!(
        runner
            .tool_registry
            .unregister_tool(tools::READ_FILE)
            .await
            .expect("unregister")
    );
    runner
        .tool_registry
        .register_tool(ToolRegistration::from_tool_instance(
            tools::READ_FILE,
            CapabilityLevel::CodeSearch,
            PartlyLimitedRead,
        ))
        .await
        .expect("register");
    runner.tool_registry.allow_all_tools().await.expect("policy");
    let call = |id: &str, path: &str| {
        ToolCall::function(id.to_string(), tools::READ_FILE.to_string(), json!({"path": path}).to_string())
    };
    let mut batch = tool_call_response(tools::READ_FILE, json!({}));
    batch.tool_calls = Some(vec![call("limited", "limited.txt"), call("read", "notes.txt")]);
    runner.provider_client =
        Box::new(QueuedProvider::new(vec![batch, text_response("Findings: done. The task is complete.")]));

    drop(Box::pin(runner.execute_task(&task("Inspect", "halt-siblings"), &[])).await);
    let messages = runner.session_messages();
    let output = |id: &str| {
        messages
            .iter()
            .find(|message| message.tool_call_id.as_deref() == Some(id))
            .map(|message| message.content.as_text().into_owned())
            .unwrap_or_default()
    };
    assert!(output("limited").to_lowercase().contains("rate limit"), "{}", output("limited"));
    assert!(output("read").contains("completed-read-body"), "completed sibling was dropped: {}", output("read"));
}
