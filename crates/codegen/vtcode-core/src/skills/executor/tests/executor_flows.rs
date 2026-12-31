use super::*;

#[tokio::test]
async fn test_skill_tool_adapter_exposes_underlying_skill_name() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };

    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Instructions".to_string()).expect("failed to create skill");

    let adapter = SkillToolAdapter::new(skill);
    assert_eq!(adapter.skill().name(), "test-skill");
}
#[tokio::test]
async fn test_skill_tool_adapter_execute() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };

    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");

    let adapter = SkillToolAdapter::new(skill);
    let args = serde_json::json!({"test": "value"});
    let result = adapter.execute(args).await;

    assert!(result.is_ok());
    let res = result.unwrap();
    assert_eq!(res["skill_name"], "test-skill");
    assert_eq!(res["status"], "executing");
}
#[tokio::test]
async fn test_fork_skill_adapter_uses_fork_executor() {
    let manifest = SkillManifest {
        name: "fork-skill".to_string(),
        description: "Forked skill".to_string(),
        context: Some("fork".to_string()),
        vtcode_native: Some(true),
        ..Default::default()
    };

    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");

    let adapter = SkillToolAdapter::with_fork_executor(skill, Arc::new(FakeForkExecutor));
    let args = serde_json::json!({"task": "value"});
    let result = adapter.execute(args.clone()).await.expect("fork execution");

    assert_eq!(result["execution_context"], "fork");
    assert_eq!(result["delegate_session_id"], "child-session");
    assert_eq!(result["echo"], args);
}
#[tokio::test]
async fn blank_skill_input_uses_default_prompt_for_sub_llm() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;

    let result = execute_skill_with_sub_llm(
        &skill,
        String::new(),
        &EchoFirstUserProvider,
        &mut registry,
        Vec::new(),
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect("blank input should be normalized");

    assert_eq!(result, EMPTY_SKILL_INPUT_PROMPT);
}
#[tokio::test]
async fn non_empty_skill_input_is_preserved_for_sub_llm() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;

    let result = execute_skill_with_sub_llm(
        &skill,
        "security".to_string(),
        &EchoFirstUserProvider,
        &mut registry,
        Vec::new(),
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect("non-empty input should be preserved");

    assert_eq!(result, "security");
}
#[tokio::test]
async fn skill_executor_uses_normalized_stream_when_non_streaming_is_unsupported() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let provider = StreamingOnlySkillProvider { stream_calls: Mutex::new(0) };

    let result = execute_skill_with_sub_llm(
        &skill,
        "review".to_string(),
        &provider,
        &mut registry,
        Vec::new(),
        "gpt-5.2-codex".to_string(),
    )
    .await
    .expect("streaming-only skill execution should succeed");

    assert_eq!(result, "streamed skill result");
    assert_eq!(*provider.stream_calls.lock().expect("stream calls mutex"), 1);
}
#[tokio::test]
async fn skill_executor_errors_when_final_response_has_no_visible_content() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;

    let error = execute_skill_with_sub_llm(
        &skill,
        "review".to_string(),
        &EmptyFinalSkillProvider,
        &mut registry,
        Vec::new(),
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect_err("empty final response should be visible as an error");

    assert!(error.to_string().contains("completed without a visible final response"));
}
#[tokio::test]
async fn skill_executor_allows_tool_only_response_before_final_content() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let tool_name = "tool_only_skill_test_tool";
    let tool_calls = Arc::new(Mutex::new(0usize));
    registry
        .register_tool(
            ToolRegistration::from_tool_instance(
                tool_name,
                CapabilityLevel::CodeSearch,
                CountingSkillTool { calls: Arc::clone(&tool_calls) },
            )
            .with_network_access(ToolNetworkAccess::Local),
        )
        .await
        .expect("register tool");
    registry.allow_all_tools().await.expect("allow tools");
    let provider = ToolOnlyThenFinalizeProvider { tool_name, calls: Mutex::new(0) };

    let result = execute_skill_with_sub_llm(
        &skill,
        "review".to_string(),
        &provider,
        &mut registry,
        vec![ToolDefinition::function(
            tool_name.to_string(),
            "Tool-only test tool".to_string(),
            json!({"type": "object"}),
        )],
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect("tool-only response should continue to final content");

    assert_eq!(result, "finalized after tool-only response");
    assert_eq!(*tool_calls.lock().expect("tool calls mutex"), 1);
}
#[tokio::test]
async fn skill_executor_continues_after_stop_response_with_tool_calls() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let tool_name = "stop_finish_reason_skill_test_tool";
    let tool_calls = Arc::new(Mutex::new(0usize));
    registry
        .register_tool(
            ToolRegistration::from_tool_instance(
                tool_name,
                CapabilityLevel::CodeSearch,
                CountingSkillTool { calls: Arc::clone(&tool_calls) },
            )
            .with_network_access(ToolNetworkAccess::Local),
        )
        .await
        .expect("register tool");
    registry.allow_all_tools().await.expect("allow tools");
    let provider = StopWithToolCallsThenFinalizeProvider { tool_name, calls: Mutex::new(0) };

    let result = execute_skill_with_sub_llm(
        &skill,
        "review".to_string(),
        &provider,
        &mut registry,
        vec![ToolDefinition::function(
            tool_name.to_string(),
            "Stop finish reason test tool".to_string(),
            json!({"type": "object"}),
        )],
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect("stop response with tool calls should continue to final content");

    assert_eq!(result, "finalized after stop tool call");
    assert_eq!(*provider.calls.lock().expect("provider calls mutex"), 2);
    assert_eq!(*tool_calls.lock().expect("tool calls mutex"), 1);
}
#[tokio::test]
async fn skill_executor_forces_final_synthesis_after_unknown_tool() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    registry.allow_all_tools().await.expect("allow tools");
    let provider = UnknownToolThenFinalizeProvider { calls: Mutex::new(0) };

    let result = execute_skill_with_sub_llm(
        &skill,
        "review".to_string(),
        &provider,
        &mut registry,
        vec![ToolDefinition::function(
            "read_file".to_string(),
            "Read".to_string(),
            json!({"type": "object"}),
        )],
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect("unknown tool should trigger final synthesis");

    assert_eq!(result, "finalized after unknown tool");
}
#[tokio::test]
async fn skill_executor_blocks_registered_tool_outside_filtered_scope() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let tool_name = "skill_out_of_scope_test_tool";
    let tool_calls = Arc::new(Mutex::new(0usize));
    registry
        .register_tool(
            ToolRegistration::from_tool_instance(
                tool_name,
                CapabilityLevel::CodeSearch,
                CountingSkillTool { calls: Arc::clone(&tool_calls) },
            )
            .with_network_access(ToolNetworkAccess::Local),
        )
        .await
        .expect("register tool");
    registry.allow_all_tools().await.expect("allow tools");
    let provider = OutOfScopeToolThenFinalizeProvider { tool_name, calls: Mutex::new(0) };

    let result = execute_skill_with_sub_llm(
        &skill,
        "review".to_string(),
        &provider,
        &mut registry,
        vec![ToolDefinition::function(
            "read_file".to_string(),
            "Read".to_string(),
            json!({"type": "object"}),
        )],
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect("out-of-scope tool should trigger final synthesis");

    assert_eq!(result, "finalized after out-of-scope tool");
    assert_eq!(*tool_calls.lock().expect("tool calls mutex"), 0);
}
#[tokio::test]
async fn skill_executor_skips_repeated_tool_call_and_finalizes() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let tool_name = "skill_loop_test_tool";
    let tool_calls = Arc::new(Mutex::new(0usize));
    registry
        .register_tool(
            ToolRegistration::from_tool_instance(
                tool_name,
                CapabilityLevel::CodeSearch,
                CountingSkillTool { calls: Arc::clone(&tool_calls) },
            )
            .with_network_access(ToolNetworkAccess::Local),
        )
        .await
        .expect("register tool");
    registry.allow_all_tools().await.expect("allow tools");
    let provider = RepeatToolThenFinalizeProvider { tool_name, calls: Mutex::new(0) };

    let result = execute_skill_with_sub_llm(
        &skill,
        "review".to_string(),
        &provider,
        &mut registry,
        vec![ToolDefinition::function(
            tool_name.to_string(),
            "Loop test tool".to_string(),
            json!({"type": "object"}),
        )],
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect("looping tool calls should force a final synthesis");

    assert_eq!(result, "finalized after loop detection");
    assert_eq!(*tool_calls.lock().expect("tool calls mutex"), 1);
}
#[tokio::test]
async fn skill_executor_appends_soft_loop_warning_to_tool_result() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let tool_name = "skill_soft_warn_test_tool";
    let tool_calls = Arc::new(Mutex::new(0usize));
    registry
        .register_tool(
            ToolRegistration::from_tool_instance(
                tool_name,
                CapabilityLevel::CodeSearch,
                CountingSkillTool { calls: Arc::clone(&tool_calls) },
            )
            .with_network_access(ToolNetworkAccess::Local),
        )
        .await
        .expect("register tool");
    registry.allow_all_tools().await.expect("allow tools");
    let provider = DistinctArgToolThenFinalizeProvider { tool_name, calls: Mutex::new(0) };

    let result = execute_skill_with_sub_llm(
        &skill,
        "review".to_string(),
        &provider,
        &mut registry,
        vec![ToolDefinition::function(
            tool_name.to_string(),
            "Soft warning test tool".to_string(),
            json!({"type": "object"}),
        )],
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect("distinct-arg calls should run through the soft warning");

    // The provider asserts the appended warning in-history before finalizing.
    assert_eq!(result, "finalized after soft warning");
    assert_eq!(*tool_calls.lock().expect("tool calls mutex"), 3);
}
#[tokio::test]
async fn skill_executor_forces_final_synthesis_after_max_iterations() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let tool_calls = Arc::new(Mutex::new(0usize));
    let mut available_tools = Vec::with_capacity(MAX_SKILL_LLM_ITERATIONS);
    let mut tool_names = Vec::with_capacity(MAX_SKILL_LLM_ITERATIONS);

    for index in 0..MAX_SKILL_LLM_ITERATIONS {
        let tool_name = format!("skill_iteration_test_tool_{index}");
        registry
            .register_tool(
                ToolRegistration::from_tool_instance(
                    tool_name.as_str(),
                    CapabilityLevel::CodeSearch,
                    CountingSkillTool { calls: Arc::clone(&tool_calls) },
                )
                .with_network_access(ToolNetworkAccess::Local),
            )
            .await
            .unwrap_or_else(|error| panic!("register tool {tool_name}: {error}"));
        available_tools.push(ToolDefinition::function(
            tool_name.clone(),
            format!("Iteration tool {index}"),
            json!({"type": "object"}),
        ));
        tool_names.push(tool_name);
    }

    registry.allow_all_tools().await.expect("allow tools");
    let provider = MaxIterationsThenFinalizeProvider { tool_names, calls: Mutex::new(0) };

    let result = execute_skill_with_sub_llm(
        &skill,
        "analyze".to_string(),
        &provider,
        &mut registry,
        available_tools,
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect("max-iteration recovery should force a final synthesis");

    assert_eq!(result, "finalized after max iterations");
    assert_eq!(*tool_calls.lock().expect("tool calls mutex"), MAX_SKILL_LLM_ITERATIONS);
}

#[tokio::test]
async fn test_skill_adapter_records_success_and_failure_executions() {
    let collector = Arc::new(MetricsCollector::new());
    collector.record_skill_created("test-skill".to_string(), "agent_skill".to_string());
    collector.record_skill_created("fork-skill".to_string(), "agent_skill".to_string());

    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill = Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("skill");
    let adapter = SkillToolAdapter::new(skill).with_metrics(Arc::clone(&collector));
    adapter.execute(json!({})).await.expect("in-LM execution succeeds");

    let fork_manifest = SkillManifest {
        name: "fork-skill".to_string(),
        description: "Fork skill".to_string(),
        context: Some("fork".to_string()),
        ..Default::default()
    };
    let fork_skill = Skill::new(fork_manifest, PathBuf::from("/tmp"), "# Fork".to_string()).expect("fork skill");
    let fork_adapter = SkillToolAdapter::new(fork_skill).with_metrics(Arc::clone(&collector));
    assert!(fork_adapter.execute(json!({})).await.is_err(), "fork skill without an executor must fail");

    let snapshot = collector.get_skill_metrics();
    let success = snapshot.skill_stats.get("test-skill").expect("success stats");
    assert_eq!(success.execution_count, 1);
    assert_eq!(success.success_count, 1);
    let failure = snapshot.skill_stats.get("fork-skill").expect("failure stats");
    assert_eq!(failure.execution_count, 1);
    assert_eq!(failure.success_count, 0);
}

#[tokio::test]
async fn test_skill_adapter_without_metrics_runs_unrecorded() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill = Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("skill");

    let adapter = SkillToolAdapter::new(skill);
    let result = adapter.execute(json!({})).await.expect("unmetered execution succeeds");
    assert_eq!(result["skill_name"], "test-skill");
}

/// The batch stops at its first call; the synthesis request must still pair
/// every call with one response, or providers reject it.
struct BlockedBatchThenFinalizeProvider {
    calls: Mutex<usize>,
}

#[async_trait]
impl LLMProvider for BlockedBatchThenFinalizeProvider {
    fn name(&self) -> &str {
        "blocked-batch-then-finalize"
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["gpt-5.1-codex".to_string()]
    }

    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }

    async fn generate(&self, request: LLMRequest) -> Result<LLMResponse, LLMError> {
        let mut calls = self.calls.lock().expect("provider calls mutex");
        *calls += 1;
        if *calls == 1 {
            let call = |id: &str, tool: &str| ToolCall::function(id.to_string(), tool.to_string(), "{}".to_string());
            return Ok(LLMResponse {
                content: Some(String::new()),
                model: request.model,
                tool_calls: Some(vec![
                    call("blocked", "not_a_skill_tool"),
                    call("later", tool_constants::READ_FILE),
                ]),
                finish_reason: FinishReason::ToolCalls,
                ..Default::default()
            });
        }
        let responses: Vec<_> = request
            .messages
            .iter()
            .filter_map(|message| Some((message.tool_call_id.clone()?, message.content.as_text().into_owned())))
            .collect();
        let ids: Vec<_> = responses.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["blocked", "later"]);
        assert!(responses[1].1.contains("not executed"), "{}", responses[1].1);
        Ok(LLMResponse {
            content: Some("finalized with paired calls".to_string()),
            model: request.model,
            finish_reason: FinishReason::Stop,
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn skill_executor_answers_calls_left_after_a_blocked_one() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill =
        Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).expect("failed to create skill");
    let workspace = tempdir().expect("temp workspace");
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    registry.allow_all_tools().await.expect("allow tools");

    let result = execute_skill_with_sub_llm(
        &skill,
        "review".to_string(),
        &BlockedBatchThenFinalizeProvider { calls: Mutex::new(0) },
        &mut registry,
        vec![ToolDefinition::function(
            tool_constants::READ_FILE.to_string(),
            "Read".to_string(),
            json!({"type": "object"}),
        )],
        "gpt-5.1-codex".to_string(),
    )
    .await
    .expect("the blocked batch should end in a synthesis");

    assert_eq!(result, "finalized with paired calls");
}

/// Calls a tool with arguments that were cut off, then answers.
struct CutOffCallProvider {
    tool_name: &'static str,
    requests: Mutex<Vec<LLMRequest>>,
}

#[async_trait]
impl LLMProvider for CutOffCallProvider {
    fn name(&self) -> &str {
        "cut-off-call"
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["gpt-5.1-codex".to_string()]
    }

    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }

    async fn generate(&self, request: LLMRequest) -> Result<LLMResponse, LLMError> {
        let mut requests = self.requests.lock().expect("requests mutex");
        requests.push(request);
        let mut response = LLMResponse::new("gpt-5.1-codex", "done");
        if requests.len() == 1 {
            let arguments = r#"{"command":"rm -rf build"#.to_string();
            response.tool_calls = Some(vec![ToolCall::function(
                "cut".to_string(),
                self.tool_name.to_string(),
                arguments,
            )]);
            response.finish_reason = FinishReason::ToolCalls;
        }
        Ok(response)
    }
}

#[tokio::test]
async fn skill_executor_reports_a_cut_off_call_instead_of_running_it() {
    let manifest = SkillManifest {
        name: "test-skill".to_string(),
        description: "Test skill".to_string(),
        vtcode_native: Some(true),
        ..Default::default()
    };
    let skill = Skill::new(manifest, PathBuf::from("/tmp"), "# Test Instructions".to_string()).unwrap();
    let workspace = tempdir().unwrap();
    let mut registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let tool_name = "cut_off_skill_test_tool";
    let tool_calls = Arc::new(Mutex::new(0usize));
    let tool = CountingSkillTool { calls: Arc::clone(&tool_calls) };
    let registration = ToolRegistration::from_tool_instance(tool_name, CapabilityLevel::CodeSearch, tool)
        .with_network_access(ToolNetworkAccess::Local);
    registry.register_tool(registration).await.unwrap();
    registry.allow_all_tools().await.unwrap();
    let provider = CutOffCallProvider { tool_name, requests: Mutex::new(Vec::new()) };
    let tools = vec![ToolDefinition::function(
        tool_name.to_string(),
        "Cut-off test tool".to_string(),
        json!({"type": "object"}),
    )];

    let input = "review".to_string();
    execute_skill_with_sub_llm(&skill, input, &provider, &mut registry, tools, "gpt-5.1-codex".to_string())
        .await
        .unwrap();

    assert_eq!(*tool_calls.lock().unwrap(), 0, "the call must not run");
    let requests = provider.requests.lock().unwrap();
    let messages = &requests[1].messages;
    for call in messages.iter().flat_map(|message| message.tool_calls.iter().flatten()) {
        call.validate().expect("a provider refuses a request with an unreadable call");
    }
    let result = messages
        .iter()
        .find(|message| message.tool_call_id.as_deref() == Some("cut"))
        .unwrap();
    assert!(result.content.as_text().contains("cut off inside a text value"), "{result:?}");
}
