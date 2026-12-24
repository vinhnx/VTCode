use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures::stream::FuturesUnordered;
use tempfile::TempDir;
use tokio::sync::Notify;
use vtcode_core::config::constants::tools;
use vtcode_core::tools::registry::ToolRegistry;

use super::{PreparedToolCall, ValidatedToolCall, interrupt_parallel_group, planned_execution_group_stats};
use crate::agent::runloop::unified::turn::context::{PreparedAssistantToolCall, TurnHandlerOutcome, TurnLoopResult};

struct BlockingTool {
    started: tokio::sync::mpsc::UnboundedSender<()>,
    release: Arc<Notify>,
}

#[async_trait::async_trait]
impl vtcode_core::tools::traits::Tool for BlockingTool {
    async fn execute(&self, _args: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        let _ = self.started.send(());
        self.release.notified().await;
        Ok(serde_json::json!({"output": "released"}))
    }

    fn name(&self) -> &str {
        "steer_block"
    }

    fn description(&self) -> &str {
        "Blocking tool fixture"
    }
}

#[tokio::test]
async fn retained_navigation_notice_follows_tool_result_and_leaves_tools_available() {
    use crate::agent::runloop::unified::tool_pipeline::{ToolExecutionStatus, ToolPipelineOutcome};
    use crate::agent::runloop::unified::turn::tool_outcomes::helpers::{LoopTracker, update_repetition_tracker};

    let mut backing = super::super::tests::TestContextBacking::new().await;
    let mut ctx = backing.turn_processing_context();
    let mut tracker = LoopTracker::new();
    let args = serde_json::json!({"cmd":"sed -n '2,3p' README.md"});
    let result = ToolPipelineOutcome::from_status(ToolExecutionStatus::Success {
        output: serde_json::json!({"output":"second\nthird\n", "exit_code":0}),
        stdout: None,
        modified_files: vec![],
        command_success: true,
    });
    for _ in 0..2 {
        update_repetition_tracker(&mut tracker, &result, tools::EXEC_COMMAND, &args);
    }
    ctx.working_history.push(vtcode_core::llm::provider::Message::tool_response(
        "call-read".to_string(),
        "completed output".to_string(),
    ));
    super::flush_loop_notices(&mut ctx, &mut tracker);
    let last = ctx.working_history.last().expect("coaching after result");
    assert!(last.content.as_text().contains("only text evidence already gathered"));
    assert!(last.content.as_text().contains("Tools remain available"));
    super::flush_loop_notices(&mut ctx, &mut tracker);
    assert_eq!(
        ctx.working_history
            .iter()
            .filter(|m| m.content.as_text().contains("only text evidence already gathered"))
            .count(),
        1
    );
}

fn validated_call<'a>(
    call_id: &'a str,
    tool_name: &str,
    readonly_classification: bool,
    parallel_safe_after_preflight: bool,
    effective_args: serde_json::Value,
) -> ValidatedToolCall<'a> {
    let raw_tool_call = vtcode_core::llm::provider::ToolCall::function(
        call_id.to_string(),
        tool_name.to_string(),
        serde_json::to_string(&effective_args).expect("serialize args"),
    );
    ValidatedToolCall {
        tool_call: Box::leak(Box::new(PreparedAssistantToolCall::new(raw_tool_call))),
        prepared: PreparedToolCall {
            canonical_name: tool_name.to_string(),
            readonly_classification,
            parallel_safe_after_preflight,
            effective_args: effective_args.clone(),
            fallback_recommendation: None,
            already_preflighted: true,
        },
    }
}

#[tokio::test]
async fn steer_receipt_resolves_while_sequential_tool_is_blocked() {
    use crate::agent::runloop::unified::turn::tool_outcomes::helpers::LoopTracker;
    use vtcode_core::config::types::CapabilityLevel;
    use vtcode_core::core::agent::steering::{FollowUpSteer, SteerOutcome, SteeringMessage};
    use vtcode_core::llm::provider::{Message, ToolCall};
    use vtcode_core::tools::registry::ToolRegistration;

    let mut backing = super::super::tests::TestContextBacking::new().await;
    let registry = backing.turn_processing_context().tool_registry.clone();
    let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
    let release = Arc::new(Notify::new());
    registry
        .register_tool(ToolRegistration::from_tool_instance(
            "steer_block",
            CapabilityLevel::Basic,
            BlockingTool { started: started_tx, release: release.clone() },
        ))
        .await
        .expect("register blocking tool");
    registry.allow_all_tools().await.expect("allow test tool");

    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut ctx = backing.turn_processing_context();
    ctx.runtime_steering.set_receiver(Some(receiver));
    let call = ToolCall::function("blocked-call".to_string(), "steer_block".to_string(), "{}".to_string());
    ctx.working_history
        .push(Message::assistant_with_tools("running".to_string(), vec![call.clone()]));
    let mut tracker = LoopTracker::new();
    let mut modified_files = std::collections::BTreeSet::new();
    let execution = async {
        let outcome = super::execute_and_handle_tool_call(
            &mut ctx,
            &mut tracker,
            &mut modified_files,
            call.id.clone(),
            "steer_block",
            serde_json::json!({}),
            None,
            None,
        )
        .await;
        (outcome, ctx)
    };
    tokio::pin!(execution);

    tokio::select! {
        _ = &mut execution => panic!("tool execution must remain blocked"),
        _ = started_rx.recv() => {}
    }

    let (steer, receipt) = FollowUpSteer::channel("change course".to_string());
    sender.send(SteeringMessage::FollowUpInput(steer)).expect("queue steer");
    let receipt_wait = async move {
        tokio::time::timeout(std::time::Duration::from_secs(1), receipt)
            .await
            .expect("steer receipt must resolve while the tool is blocked")
            .expect("steer receipt sender dropped")
    };
    tokio::pin!(receipt_wait);
    let outcome = tokio::select! {
        _ = &mut execution => panic!("tool execution must remain blocked until released"),
        outcome = &mut receipt_wait => outcome,
    };
    assert!(
        matches!(outcome, SteerOutcome::Accepted { .. }),
        "a live steer during a blocked tool must be admitted, got {outcome:?}"
    );
    assert!(futures::poll!(&mut execution).is_pending(), "admitting steering must not cancel the tool");

    release.notify_one();
    let (outcome, ctx) = execution.await;
    let _ = outcome.expect("tool execution");
    let pending: Vec<String> = ctx
        .runtime_steering
        .pending_follow_up_intents_snapshot()
        .into_iter()
        .map(|intent| intent.into_parts().1)
        .collect();
    assert_eq!(pending, vec!["change course".to_string()]);
}

#[tokio::test]
async fn steer_receipt_resolves_while_parallel_tools_are_blocked() {
    use crate::agent::runloop::unified::tool_pipeline::ToolBatchOutcome;
    use crate::agent::runloop::unified::turn::tool_outcomes::ToolOutcomeContext;
    use crate::agent::runloop::unified::turn::tool_outcomes::helpers::LoopTracker;
    use vtcode_core::config::types::CapabilityLevel;
    use vtcode_core::core::agent::steering::{FollowUpSteer, SteerOutcome, SteeringMessage};
    use vtcode_core::llm::provider::Message;
    use vtcode_core::tools::registry::ToolRegistration;

    let mut backing = super::super::tests::TestContextBacking::new().await;
    let registry = backing.turn_processing_context().tool_registry.clone();
    let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
    let release = Arc::new(Notify::new());
    registry
        .register_tool(ToolRegistration::from_tool_instance(
            tools::READ_FILE,
            CapabilityLevel::Basic,
            BlockingTool { started: started_tx, release: release.clone() },
        ))
        .await
        .expect("register blocking read fixture");
    registry.allow_all_tools().await.expect("allow test tool");

    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut ctx = backing.turn_processing_context();
    ctx.runtime_steering.set_receiver(Some(receiver));
    let calls = vec![
        validated_call("blocked-read-1", tools::READ_FILE, true, true, serde_json::json!({"path": "a.txt"})),
        validated_call("blocked-read-2", tools::READ_FILE, true, true, serde_json::json!({"path": "b.txt"})),
    ];
    let raw_calls: Vec<_> = calls.iter().map(|call| call.tool_call.raw_call().clone()).collect();
    ctx.working_history
        .push(Message::assistant_with_tools("running".to_string(), raw_calls));
    let mut tracker = LoopTracker::new();
    let mut modified_files = std::collections::BTreeSet::new();
    let mut batch_tracker = ToolBatchOutcome::new();
    let mut t_ctx = ToolOutcomeContext {
        ctx: &mut ctx,
        repeated_tool_attempts: &mut tracker,
        turn_modified_files: &mut modified_files,
    };
    let execution = super::execute_parallel_group_inner(&mut t_ctx, calls, &mut batch_tracker);
    tokio::pin!(execution);

    let mut started = 0;
    while started < 2 {
        tokio::select! {
            _ = &mut execution => panic!("parallel tools must remain blocked"),
            _ = started_rx.recv() => started += 1,
        }
    }

    let (steer, receipt) = FollowUpSteer::channel("change course".to_string());
    sender.send(SteeringMessage::FollowUpInput(steer)).expect("queue steer");
    let receipt_wait = async move {
        tokio::time::timeout(std::time::Duration::from_secs(1), receipt)
            .await
            .expect("steer receipt must resolve while parallel tools are blocked")
            .expect("steer receipt sender dropped")
    };
    tokio::pin!(receipt_wait);
    let outcome = tokio::select! {
        _ = &mut execution => panic!("parallel tools must remain blocked until released"),
        outcome = &mut receipt_wait => outcome,
    };
    assert!(
        matches!(outcome, SteerOutcome::Accepted { .. }),
        "a live steer during blocked parallel tools must be admitted, got {outcome:?}"
    );

    release.notify_waiters();
    let _ = execution.await.expect("parallel tool execution");
}

#[test]
fn build_execution_groups_batches_contiguous_parallel_safe_reads() {
    let stats = planned_execution_group_stats(
        &[
            validated_call("call_1", tools::CODE_SEARCH, true, true, serde_json::json!({"query":"turn loop"})),
            validated_call("call_2", tools::READ_FILE, true, true, serde_json::json!({"path":"src/main.rs"})),
        ],
        true,
    );

    assert_eq!(stats, (1, 1, 2));
}

#[tokio::test]
async fn prevalidated_call_is_rejected_when_prior_group_exhausted_wall_clock() {
    let mut backing = super::super::tests::TestContextBacking::new().await;
    let mut ctx = backing.turn_processing_context();
    let call = validated_call("later-call", tools::READ_FILE, true, true, serde_json::json!({"path":"sample.txt"}));
    ctx.harness_state.tool_wall_clock_elapsed = std::time::Duration::from_secs(59);
    assert!(!super::reject_expired_wall_clock(&mut ctx, &call));
    ctx.harness_state.tool_wall_clock_elapsed += std::time::Duration::from_secs(1);
    assert!(super::reject_expired_wall_clock(&mut ctx, &call));
    assert!(ctx.working_history.iter().any(|message| {
        message.tool_call_id.as_deref() == Some("later-call") && message.content.as_text().contains("wall clock budget")
    }));
}

#[test]
fn build_execution_groups_preserves_order_around_mutating_calls() {
    let stats = planned_execution_group_stats(
        &[
            validated_call("call_1", tools::CODE_SEARCH, true, true, serde_json::json!({"query":"alpha"})),
            validated_call(
                "call_2",
                tools::UNIFIED_EXEC,
                false,
                false,
                serde_json::json!({"action":"run","command":["cargo","check"]}),
            ),
            validated_call("call_3", tools::CODE_SEARCH, true, true, serde_json::json!({"query":"omega"})),
        ],
        true,
    );

    assert_eq!(stats, (3, 0, 1));
}

#[test]
fn build_execution_groups_batches_duplicate_parallel_tool_names() {
    let stats = planned_execution_group_stats(
        &[
            validated_call("call_1", tools::CODE_SEARCH, true, true, serde_json::json!({"query":"alpha"})),
            validated_call("call_2", tools::CODE_SEARCH, true, true, serde_json::json!({"query":"beta"})),
        ],
        true,
    );

    assert_eq!(stats, (1, 1, 2));
}

#[test]
fn build_execution_groups_falls_back_to_serial_when_parallel_disabled() {
    let stats = planned_execution_group_stats(
        &[
            validated_call("call_1", tools::CODE_SEARCH, true, true, serde_json::json!({"query":"alpha"})),
            validated_call("call_2", tools::CODE_SEARCH, true, true, serde_json::json!({"query":"beta"})),
        ],
        false,
    );

    assert_eq!(stats, (2, 0, 1));
}

#[test]
fn build_execution_groups_keeps_non_parallel_safe_reads_serial() {
    let stats = planned_execution_group_stats(
        &[
            validated_call("call_1", tools::LIST_PTY_SESSIONS, true, false, serde_json::json!({})),
            validated_call("call_2", tools::CODE_SEARCH, true, true, serde_json::json!({"query":"beta"})),
        ],
        true,
    );

    assert_eq!(stats, (2, 0, 1));
}

#[test]
fn build_execution_groups_respects_post_preflight_parallel_safety() {
    let raw_tool_call = vtcode_core::llm::provider::ToolCall::function(
        "call_remapped".to_string(),
        tools::UNIFIED_FILE.to_string(),
        serde_json::json!({"path":"src/main.rs"}).to_string(),
    );
    let remapped = ValidatedToolCall {
        tool_call: Box::leak(Box::new(PreparedAssistantToolCall::new(raw_tool_call))),
        prepared: PreparedToolCall {
            canonical_name: tools::UNIFIED_EXEC.to_string(),
            readonly_classification: true,
            parallel_safe_after_preflight: false,
            effective_args: serde_json::json!({"action":"run","command":"git status"}),
            fallback_recommendation: None,
            already_preflighted: true,
        },
    };

    let stats = planned_execution_group_stats(
        &[
            remapped,
            validated_call("call_read", tools::CODE_SEARCH, true, true, serde_json::json!({"query":"beta"})),
        ],
        true,
    );

    assert_eq!(stats, (2, 0, 1));
}

#[tokio::test]
async fn interrupt_parallel_group_drains_pending_futures() {
    let temp_dir = TempDir::new().expect("create temp dir");
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    let completions = Arc::new(AtomicUsize::new(0));
    let mut futures = FuturesUnordered::new();

    for _ in 0..2 {
        let completions = Arc::clone(&completions);
        futures.push(async move {
            completions.fetch_add(1, Ordering::SeqCst);
        });
    }

    let outcome = interrupt_parallel_group(
        &registry,
        &mut futures,
        false,
        TurnLoopResult::Cancelled,
        "test interruption cleanup",
    )
    .await;

    assert!(matches!(outcome, TurnHandlerOutcome::Break(TurnLoopResult::Cancelled)));
    assert_eq!(completions.load(Ordering::SeqCst), 2);
    assert!(futures.is_empty());
}
