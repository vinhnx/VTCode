use super::*;
use crate::agent::runloop::unified::state::CtrlCState;
use std::sync::Arc;

struct ExecHarness {
    context: ServiceContext,
    input: mpsc::UnboundedReceiver<InlineEvent>,
    stop: StopHandleSlot,
    _runtime_task: tokio::task::JoinHandle<()>,
}

impl ExecHarness {
    async fn new() -> Self {
        let workspace = std::env::temp_dir().join("vtcode-exec-commands-test");
        let startup = test_startup_context(&workspace);
        let (context, _notifications) = test_service_context(startup, workspace);
        let (input_sender, input) = mpsc::unbounded_channel();
        let (_exit_sender, exit) = oneshot::channel();
        let runtime_task = tokio::spawn(std::future::pending::<()>());
        let stop = stop_requests::new_stop_handle_slot();
        {
            let mut state = context.state.lock().await;
            state.initialized = true;
            state.session_id = Some("session".into());
            state.runtime = Some(RuntimeSession {
                session_id: "session".into(),
                input: input_sender,
                stop: Arc::clone(&stop),
                exit,
                abort: runtime_task.abort_handle(),
                command_forwarder: std::thread::spawn(|| {}),
            });
        }
        Self { context, input, stop, _runtime_task: runtime_task }
    }

    /// Publish stop handles and mark a turn active, mirroring a runloop that
    /// owns a running turn. Returns the published stop state for assertions.
    async fn publish_active_turn(&mut self) -> Arc<CtrlCState> {
        let ctrl_c = Arc::new(CtrlCState::new());
        let notify = Arc::new(Notify::new());
        stop_requests::publish_stop_handles(&self.stop, &ctrl_c, &notify);
        stop_requests::mark_host_turns_ready(&self.stop);
        let mut state = self.context.state.lock().await;
        state.active_turn_id = Some("turn-1".into());
        ctrl_c
    }

    fn request(&self, method: &str, session_id: &str) -> Request {
        Request {
            jsonrpc: "2.0".into(),
            id: RequestId::Number(1),
            method: method.into(),
            params: json!({ "sessionId": session_id }),
        }
    }
}

/// Publish an empty exec-session manager covering the manager-direct
/// fallback branch (no live sessions exist to kill).
fn publish_empty_manager(stop: &StopHandleSlot) {
    let workspace = std::env::temp_dir();
    let pty_sessions = vtcode_core::tools::registry::PtySessionManager::new(
        workspace.clone(),
        vtcode_core::config::PtyConfig::default(),
    );
    let manager = vtcode_core::tools::exec_session::ExecSessionManager::new(workspace, pty_sessions);
    assert!(stop_requests::publish_exec_sessions(stop, &manager));
}

#[tokio::test]
async fn force_cancel_accepted_and_queued() {
    let mut harness = ExecHarness::new().await;
    let request = harness.request(protocol::method::EXEC_FORCE_CANCEL, "session");
    let (result, shutdown) = handle_request(&harness.context, &request).await.expect("accepted");
    assert!(!shutdown);
    assert_eq!(result["accepted"], true);
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::ForceCancelPtySession)));
}

/// A force stop for a mid-turn long-running process must also fire the
/// forced stop signal: the queued event alone is only consumed between
/// turns, so the runloop's cancel paths are what kill the process now.
#[tokio::test]
async fn force_cancel_with_active_turn_fires_forced_stop_signal() {
    let mut harness = ExecHarness::new().await;
    let ctrl_c = harness.publish_active_turn().await;
    publish_empty_manager(&harness.stop);
    let request = harness.request(protocol::method::EXEC_FORCE_CANCEL, "session");
    let (result, shutdown) = handle_request(&harness.context, &request).await.expect("accepted");
    assert!(!shutdown);
    assert_eq!(result["accepted"], true);
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::ForceCancelPtySession)));
    assert!(ctrl_c.is_cancel_requested(), "the forced fire must stop the running turn");
    assert!(ctrl_c.is_force_kill(), "the forced fire must widen the session teardown to every session");
}

/// An unhandled stop signal belongs to the next submitted turn, so the
/// idle escape hatch must not fire one: it only queues the kill event the
/// parked driver consumes immediately.
#[tokio::test]
async fn force_cancel_without_active_turn_keeps_stop_signal_clear() {
    let mut harness = ExecHarness::new().await;
    let ctrl_c = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    stop_requests::publish_stop_handles(&harness.stop, &ctrl_c, &notify);
    stop_requests::mark_host_turns_ready(&harness.stop);
    let request = harness.request(protocol::method::EXEC_FORCE_CANCEL, "session");
    let (result, shutdown) = handle_request(&harness.context, &request).await.expect("accepted");
    assert!(!shutdown);
    assert_eq!(result["accepted"], true);
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::ForceCancelPtySession)));
    assert!(!ctrl_c.is_cancel_requested(), "no active turn must not consume the next one");
    assert!(!ctrl_c.is_force_kill());
}

/// Force-cancel kills owned processes directly even when the runloop never
/// consumes the queued event (wedged in a tool wait) or the turn already
/// ended (a stuck session outliving its turn). Verified compositionally: the
/// kill mechanics are pinned in vtcode-core's
/// `force_cancel_all_sessions_kills_background_too` (session creation is
/// crate-private there); here a published manager must run the direct-kill
/// branch and still accept, without firing a stop signal into the next turn.
#[tokio::test]
async fn force_cancel_with_published_manager_kills_directly_and_keeps_idle_signal_clear() {
    let mut harness = ExecHarness::new().await;
    let ctrl_c = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    stop_requests::publish_stop_handles(&harness.stop, &ctrl_c, &notify);
    stop_requests::mark_host_turns_ready(&harness.stop);
    publish_empty_manager(&harness.stop);

    let request = harness.request(protocol::method::EXEC_FORCE_CANCEL, "session");
    let (result, shutdown) = handle_request(&harness.context, &request).await.expect("accepted");
    assert!(!shutdown);
    assert_eq!(result["accepted"], true);
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::ForceCancelPtySession)));
    assert!(!ctrl_c.is_cancel_requested(), "idle direct kill must not consume the next turn");
    assert!(!ctrl_c.is_force_kill());
}

/// The direct kill prefers the registry observe path so terminated mutators
/// retire their verification boundary; with no sessions the kill is a no-op
/// and forced-signal behavior is unchanged. Wiring-only: session creation is
/// crate-private to vtcode-core (kill mechanics are pinned there); this pins
/// publish, branch selection, and accept.
#[tokio::test]
async fn force_cancel_with_published_registry_prefers_observe_cleanup() {
    let mut harness = ExecHarness::new().await;
    let ctrl_c = harness.publish_active_turn().await;
    let temp = tempfile::tempdir().expect("registry workspace");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(
        vtcode_commons::canonicalize(temp.path()).expect("canonical workspace"),
    )
    .await;
    assert!(stop_requests::publish_exec_registry(&harness.stop, &registry));
    assert!(!stop_requests::publish_exec_registry(&harness.stop, &registry), "first publish wins");

    let request = harness.request(protocol::method::EXEC_FORCE_CANCEL, "session");
    let (result, shutdown) = handle_request(&harness.context, &request).await.expect("accepted");
    assert!(!shutdown);
    assert_eq!(result["accepted"], true);
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::ForceCancelPtySession)));
    assert!(ctrl_c.is_cancel_requested(), "the forced fire must stop the running turn");
    assert!(ctrl_c.is_force_kill(), "the forced fire must widen the session teardown to every session");
}

async fn background(harness: &ExecHarness) -> protocol::ExecBackgroundOutcome {
    let request = harness.request(protocol::method::EXEC_BACKGROUND, "session");
    let (result, shutdown) = handle_request(&harness.context, &request).await.expect("answered");
    assert!(!shutdown);
    let result: protocol::ExecBackgroundResult = serde_json::from_value(result).expect("typed result");
    assert_eq!(result.session_id, "session");
    result.outcome
}

#[tokio::test]
async fn background_without_a_foreground_command_says_so_and_queues_nothing() {
    let mut harness = ExecHarness::new().await;
    assert_eq!(background(&harness).await, protocol::ExecBackgroundOutcome::NoForeground);
    publish_empty_manager(&harness.stop);
    assert_eq!(background(&harness).await, protocol::ExecBackgroundOutcome::NoForeground);
    assert!(harness.input.try_recv().is_err(), "the runloop reads its queue only between turns");
}

#[cfg(unix)]
#[tokio::test]
async fn a_running_command_moves_to_the_background_during_the_turn_and_stops_alone() {
    let mut harness = ExecHarness::new().await;
    let _ctrl_c = harness.publish_active_turn().await;
    let temp = tempfile::tempdir().expect("registry workspace");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(
        vtcode_commons::canonicalize(temp.path()).expect("canonical workspace"),
    )
    .await;
    let sessions = registry.exec_session_manager();
    assert!(stop_requests::publish_exec_sessions(&harness.stop, &sessions));
    assert!(stop_requests::publish_exec_registry(&harness.stop, &registry));

    let turn = registry.clone();
    let command = tokio::spawn(async move {
        turn.execute_harness_command_session(json!({
            "action": "run", "command": "sleep 60", "yield_time_ms": 30_000
        }))
        .await
    });
    let outcome = timeout(Duration::from_secs(10), async {
        loop {
            match background(&harness).await {
                protocol::ExecBackgroundOutcome::NoForeground => tokio::time::sleep(Duration::from_millis(10)).await,
                outcome => return outcome,
            }
        }
    })
    .await
    .expect("the command starts");
    assert_eq!(outcome, protocol::ExecBackgroundOutcome::Requested);
    assert!(sessions.take_background_shortcut_result().is_none(), "no answer is left for a later request");
    // The tool call returns long before its own wait would have ended.
    let _handed_back = timeout(Duration::from_secs(10), command)
        .await
        .expect("the wait ends when the command is moved")
        .expect("no panic")
        .expect("the call succeeds");
    let listed = sessions.background_session_snapshots().await;
    let [moved] = listed.as_slice() else {
        panic!("one background command, got {}", listed.len());
    };
    let id = moved.metadata.id.as_str().to_owned();
    assert!(sessions.is_session_completed(&id).await.unwrap().is_none(), "it keeps running");

    let stop = |session: &str, task: &str| Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(2),
        method: protocol::method::TASK_STOP.into(),
        params: json!({ "sessionId": session, "taskId": task, "kind": "exec_session" }),
    };
    for refused in [
        stop("other-session", &id),
        stop("session", "someone-elses"),
        stop("session", ""),
    ] {
        assert!(handle_request(&harness.context, &refused).await.is_err());
    }
    assert!(sessions.is_session_completed(&id).await.unwrap().is_none());
    let (result, _) = handle_request(&harness.context, &stop("session", &id)).await.expect("stopped");
    assert_eq!(result["taskId"], id.as_str());
    assert!(sessions.is_session_completed(&id).await.unwrap().is_some());
}

/// The rows of running commands know only the call that started them. Stopping
/// one must spare the command beside it and the turn both belong to.
#[cfg(unix)]
#[tokio::test]
async fn a_foreground_command_stops_by_its_call_and_the_turn_goes_on() {
    use vtcode_core::tools::registry::{ExecutionPolicySnapshot, ToolExecutionRequest, ToolRegistry};
    let mut harness = ExecHarness::new().await;
    let ctrl_c = harness.publish_active_turn().await;
    let temp = tempfile::tempdir().expect("registry workspace");
    let registry = ToolRegistry::new(vtcode_commons::canonicalize(temp.path()).expect("canonical workspace")).await;
    registry.allow_all_tools().await.expect("tools allowed");
    assert!(stop_requests::publish_exec_registry(&harness.stop, &registry));
    let run = |call: &str, command: &str| {
        let policy = ExecutionPolicySnapshot::default().with_invocation_id(Some(call.to_owned()));
        let args = json!({ "cmd": command, "yield_time_ms": 30_000 });
        let request = ToolExecutionRequest::new("exec_command", args).with_policy(policy);
        let registry = registry.clone();
        tokio::spawn(async move { registry.execute_public_tool_request(request).await })
    };
    let stopped = run("call-1:item", "echo before; sleep 60");
    let spared = run("call-2:item", "sleep 60");

    let stop = |call: &str| Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(5),
        method: protocol::method::TASK_STOP.into(),
        params: json!({ "sessionId": "session", "taskId": call, "kind": "exec_session" }),
    };
    let sessions = registry.exec_session_manager();
    timeout(Duration::from_secs(10), async {
        while sessions.in_progress_exec_sessions_checked(2).await.unwrap().0.len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // The first command has printed by now, so its output must survive.
        tokio::time::sleep(Duration::from_millis(300)).await;
    })
    .await
    .expect("both commands start");
    assert!(handle_request(&harness.context, &stop("call-3:item")).await.is_err(), "unknown call");
    let (result, _) = handle_request(&harness.context, &stop("call-1:item")).await.expect("stopped");
    assert_eq!(result["taskId"], "call-1:item");

    let outcome = timeout(Duration::from_secs(10), stopped)
        .await
        .expect("the call returns")
        .unwrap();
    let output = outcome.output.expect("a result, not an error").to_string();
    assert!(output.contains("before"), "{output}");
    assert!(output.contains("The user stopped this command"), "{output}");
    assert!(output.contains("\"termination_requested\":true"), "{output}");
    assert!(!spared.is_finished(), "the other command keeps running");
    assert!(!ctrl_c.is_cancel_requested(), "the turn goes on");
    assert!(harness.input.try_recv().is_err());

    let _ = handle_request(&harness.context, &stop("call-2:item")).await.expect("stopped");
    let _ended = timeout(Duration::from_secs(10), spared)
        .await
        .expect("the call returns")
        .unwrap();
}

/// Background agents are recorded per workspace, so the list also holds the
/// agents of other sessions, whose processes this one cannot end.
#[cfg(unix)]
#[tokio::test]
async fn stopping_a_background_agent_ends_its_process_or_says_why_not() {
    use vtcode_core::subagents::{BackgroundSubprocessStatus, SubagentController, SubagentControllerConfig};
    let harness = ExecHarness::new().await;
    let temp = tempfile::tempdir().expect("registry workspace");
    let workspace = vtcode_commons::canonicalize(temp.path()).expect("canonical workspace");
    let registry = vtcode_core::tools::registry::ToolRegistry::new(workspace.clone()).await;
    let sessions = registry.exec_session_manager();
    assert!(stop_requests::publish_exec_sessions(&harness.stop, &sessions));
    assert!(stop_requests::publish_exec_registry(&harness.stop, &registry));
    let launched = registry
        .execute_harness_command_session(json!({
            "action": "run", "command": "sleep 60", "background": true
        }))
        .await
        .expect("launched");
    let own = launched["session_id"].as_str().expect("still running").to_owned();
    assert!(sessions.is_session_completed(&own).await.unwrap().is_none());

    let record = |id: &str, process: &str| {
        json!({
            "id": id, "agent_name": id, "display_label": id, "description": "", "source": "project",
            "color": null, "session_id": id, "exec_session_id": process, "desired_enabled": true,
            "status": "running", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
            "started_at": null, "ended_at": null, "pid": null, "prompt": "", "summary": null, "error": null,
            "archive_path": null, "transcript_path": null, "max_turns": null, "model_override": null,
            "reasoning_override": null, "restart_attempts": 0
        })
    };
    let state = workspace.join(".vtcode/state");
    std::fs::create_dir_all(&state).unwrap();
    let records = json!({ "records": [record("own", &own), record("foreign", "process-of-another-session")] });
    std::fs::write(state.join("background_subagents.json"), records.to_string()).unwrap();
    let controller = SubagentController::new(SubagentControllerConfig {
        workspace_root: workspace,
        parent_session_id: "session".into(),
        parent_model: "test-model".into(),
        parent_provider: "openai".into(),
        parent_reasoning_effort: Default::default(),
        api_key: String::new(),
        vt_cfg: Default::default(),
        depth: 0,
        workspace_gated: false,
        exec_sessions: sessions.clone(),
        pty_manager: registry.pty_manager().clone(),
        managed_background_runtime: false,
    })
    .await
    .expect("controller");
    let controller = Arc::new(controller);
    registry.set_subagent_controller(Arc::clone(&controller));

    let stop = |task: &str| Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(4),
        method: protocol::method::TASK_STOP.into(),
        params: json!({ "sessionId": "session", "taskId": task, "kind": "background" }),
    };
    let refused = handle_request(&harness.context, &stop("foreign"))
        .await
        .expect_err("not this session's process");
    assert!(refused.to_string().contains("another session"), "{refused}");
    let still = controller.background_status_entries().await;
    let foreign = still.iter().find(|entry| entry.id == "foreign").expect("listed");
    assert_eq!(foreign.status, BackgroundSubprocessStatus::Running, "a refusal changes nothing");

    let (result, _) = handle_request(&harness.context, &stop("own")).await.expect("stopped");
    assert_eq!(result["taskId"], "own");
    assert!(!matches!(sessions.is_session_completed(&own).await, Ok(None)), "the answer waits for the exit");
}

#[tokio::test]
async fn agent_requests_need_a_controller_a_message_and_the_selected_session() {
    let harness = ExecHarness::new().await;
    let message = |session: &str, text: String| Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(3),
        method: protocol::method::SUBAGENT_MESSAGE.into(),
        params: json!({ "sessionId": session, "agentId": "agent-1", "message": text }),
    };
    let oversized = "x".repeat(protocol::MAX_SUBAGENT_MESSAGE_BYTES + 1);
    for (request, reason) in [
        (message("other-session", "go".into()), "not selected"),
        (message("session", "  ".into()), "must have text"),
        (message("session", oversized), "must have text"),
        (message("session", "go".into()), "not available"),
    ] {
        let error = handle_request(&harness.context, &request)
            .await
            .expect_err("refused")
            .to_string();
        assert!(error.contains(reason), "{error}");
    }
}

#[tokio::test]
async fn exec_commands_reject_unselected_session() {
    let mut harness = ExecHarness::new().await;
    for method in [protocol::method::EXEC_FORCE_CANCEL, protocol::method::EXEC_BACKGROUND] {
        let request = harness.request(method, "other-session");
        assert!(handle_request(&harness.context, &request).await.is_err(), "{method} rejected");
    }
    assert!(harness.input.try_recv().is_err(), "rejected commands queue nothing");
}

#[tokio::test]
async fn exec_commands_on_dead_runtime_bail() {
    let mut harness = ExecHarness::new().await;
    harness.input.close();
    let request = harness.request(protocol::method::EXEC_FORCE_CANCEL, "session");
    handle_request(&harness.context, &request)
        .await
        .expect_err("dead runtime bails");
}

#[tokio::test]
async fn quit_assessment_unknown_for_unselected_session() {
    let harness = ExecHarness::new().await;
    let request = harness.request(protocol::method::SESSION_QUIT_ASSESSMENT, "other-session");
    let (result, shutdown) = handle_request(&harness.context, &request).await.expect("assessed");
    assert!(!shutdown);
    let assessment: protocol::QuitAssessmentResult = serde_json::from_value(result).expect("assessment payload");
    assert_eq!(assessment.session_id, "other-session");
    assert_eq!(assessment.state, protocol::QuitWorkState::Unknown);
    assert!(assessment.needs_confirmation());
}

#[tokio::test]
async fn quit_assessment_idle_without_turn_or_registry() {
    let harness = ExecHarness::new().await;
    let request = harness.request(protocol::method::SESSION_QUIT_ASSESSMENT, "session");
    let (result, _shutdown) = handle_request(&harness.context, &request).await.expect("assessed");
    let assessment: protocol::QuitAssessmentResult = serde_json::from_value(result).expect("assessment payload");
    assert_eq!(assessment.state, protocol::QuitWorkState::Idle);
    assert!(!assessment.needs_confirmation());
}

#[tokio::test]
async fn quit_assessment_reports_active_turn_as_work() {
    let mut harness = ExecHarness::new().await;
    let _ctrl_c = harness.publish_active_turn().await;
    let request = harness.request(protocol::method::SESSION_QUIT_ASSESSMENT, "session");
    let (result, _shutdown) = handle_request(&harness.context, &request).await.expect("assessed");
    let assessment: protocol::QuitAssessmentResult = serde_json::from_value(result).expect("assessment payload");
    assert_eq!(assessment.state, protocol::QuitWorkState::Work);
    assert!(assessment.active_turn);
    assert!(assessment.needs_confirmation());
}
