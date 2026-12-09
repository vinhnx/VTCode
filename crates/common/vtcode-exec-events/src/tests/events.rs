use super::*;

#[test]
fn versioned_event_wraps_schema_version() {
    let event = ThreadEvent::ThreadStarted(ThreadStartedEvent { thread_id: "abc".to_string() });

    let versioned = VersionedThreadEvent::new(event.clone());

    assert_eq!(versioned.schema_version, EVENT_SCHEMA_VERSION);
    assert_eq!(versioned.event, event);
    assert_eq!(versioned.into_event(), event);
}

#[test]
fn plan_approval_events_round_trip_with_decision() {
    let requested = ThreadEvent::PlanApprovalRequested(PlanApprovalRequestedEvent {
        thread_id: "thread-1".to_string(),
        turn_id: "turn-2".to_string(),
        plan_file: Some(".vtcode/plans/change.md".to_string()),
    });
    let resolved = ThreadEvent::PlanApprovalResolved(PlanApprovalResolvedEvent {
        thread_id: "thread-1".to_string(),
        turn_id: "turn-3".to_string(),
        decision: PlanApprovalDecision::AutoAccept,
        automatic: false,
    });

    for event in [requested, resolved] {
        let serialized = serde_json::to_string(&event).expect("serialize plan approval event");
        let restored: ThreadEvent = serde_json::from_str(&serialized).expect("deserialize plan approval event");
        assert_eq!(restored, event);
    }
}

#[test]
fn context_reset_event_round_trips_with_handoff_metadata() {
    let event = ThreadEvent::ContextReset(ContextResetEvent {
        thread_id: "thread-1".to_string(),
        turn_id: "turn-3".to_string(),
        trigger: ContextResetTrigger::PlanApproval,
        plan_preserved: true,
        previous_context_usage_percent: 7,
        tool_budget_reset: true,
    });

    let serialized = serde_json::to_string(&event).expect("serialize context reset event");
    let restored: ThreadEvent = serde_json::from_str(&serialized).expect("deserialize context reset event");
    assert_eq!(restored, event);
    assert_eq!(serde_json::to_value(event).expect("wire value")["type"], "context.reset");
}

#[test]
fn plan_approval_decision_uses_stable_wire_names() {
    let event = ThreadEvent::PlanApprovalResolved(PlanApprovalResolvedEvent {
        thread_id: "thread-1".to_string(),
        turn_id: "turn-1".to_string(),
        decision: PlanApprovalDecision::SwitchBuild,
        automatic: false,
    });

    let serialized = serde_json::to_value(event).expect("serialize plan approval decision");
    assert_eq!(serialized["type"], "plan.approval.resolved");
    assert_eq!(serialized["decision"], "switch_build");
}

#[test]
fn plan_approval_decision_is_forward_compatible() {
    let payload = serde_json::json!({
        "type": "plan.approval.resolved",
        "thread_id": "thread-1",
        "turn_id": "turn-1",
        "decision": "future_decision",
        "automatic": true,
    });
    let event: ThreadEvent = serde_json::from_value(payload).expect("future decision should deserialize");
    assert!(matches!(
        event,
        ThreadEvent::PlanApprovalResolved(PlanApprovalResolvedEvent {
            decision: PlanApprovalDecision::Unknown,
            automatic: true,
            ..
        })
    ));
}

#[cfg(feature = "serde-json")]
#[test]
fn versioned_json_round_trip() -> Result<(), Box<dyn Error>> {
    let event = ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: "item-1".to_string(),
            details: ThreadItemDetails::AgentMessage(AgentMessageItem { text: "hello".to_string() }),
        },
    });

    let payload = json::versioned_to_string(&event)?;
    let restored = json::versioned_from_str(&payload)?;

    assert_eq!(restored.schema_version, EVENT_SCHEMA_VERSION);
    assert_eq!(restored.event, event);
    Ok(())
}

#[test]
fn compaction_trigger_serializes_snake_case_and_round_trips() {
    for trigger in [
        CompactionTrigger::Manual,
        CompactionTrigger::Auto,
        CompactionTrigger::Recovery,
        CompactionTrigger::ModelSwitch,
        CompactionTrigger::Unknown,
    ] {
        let json = serde_json::to_string(&trigger).unwrap();
        assert_eq!(json, format!("\"{}\"", trigger.as_str()));
        let restored: CompactionTrigger = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, trigger);
    }
}

/// `ThreadCompletionSubtype` and `CompactionMode` expose the same value through
/// the derived serde `snake_case` form and the hand-written `as_str()`. The
/// `as_str()` values feed `turn.completed.subtype` consumers and ATIF export, so
/// a one-sided edit would silently desync the wire contract. Lock both.
#[test]
fn completion_subtype_and_compaction_mode_stay_in_lockstep() {
    for subtype in [
        ThreadCompletionSubtype::Success,
        ThreadCompletionSubtype::ErrorMaxTurns,
        ThreadCompletionSubtype::ErrorMaxBudgetUsd,
        ThreadCompletionSubtype::ErrorDuringExecution,
        ThreadCompletionSubtype::Cancelled,
        ThreadCompletionSubtype::Unknown,
    ] {
        let json = serde_json::to_string(&subtype).unwrap();
        assert_eq!(json, format!("\"{}\"", subtype.as_str()), "subtype wire form drifted");
        let restored: ThreadCompletionSubtype = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, subtype);
    }
    for mode in [CompactionMode::Provider, CompactionMode::Local, CompactionMode::Unknown] {
        let json = serde_json::to_string(&mode).unwrap();
        assert_eq!(json, format!("\"{}\"", mode.as_str()), "compaction mode wire form drifted");
        let restored: CompactionMode = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, mode);
    }
}

#[test]
fn tool_invocation_round_trip() -> Result<(), Box<dyn Error>> {
    let event = ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: "tool_1".to_string(),
            details: ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
                tool_name: "read_file".to_string(),
                arguments: Some(serde_json::json!({ "path": "README.md" })),
                tool_call_id: Some("tool_call_0".to_string()),
                status: ToolCallStatus::Completed,
                outcome: None,
            })),
        },
    });

    let json = serde_json::to_string(&event)?;
    let restored: ThreadEvent = serde_json::from_str(&json)?;

    assert_eq!(restored, event);
    Ok(())
}

#[test]
fn tool_outcome_serializes_snake_case() {
    for outcome in [
        ToolOutcome::Success,
        ToolOutcome::Error,
        ToolOutcome::PermissionRejected,
        ToolOutcome::PermissionCancelled,
        ToolOutcome::Followup,
        ToolOutcome::HookDenied,
        ToolOutcome::InvalidTool,
        ToolOutcome::Cancelled,
    ] {
        let json = serde_json::to_string(&outcome).unwrap();
        let restored: ToolOutcome = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, outcome);
    }
}

#[test]
fn tool_invocation_outcome_round_trip() -> Result<(), Box<dyn Error>> {
    let event = ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: "tool_1".to_string(),
            details: ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
                tool_name: "exec_command".to_string(),
                arguments: Some(serde_json::json!({ "command": ["pwd"] })),
                tool_call_id: Some("tool_call_0".to_string()),
                status: ToolCallStatus::Failed,
                outcome: Some(ToolOutcome::PermissionRejected),
            })),
        },
    });

    let json = serde_json::to_string(&event)?;
    let restored: ThreadEvent = serde_json::from_str(&json)?;

    assert_eq!(restored, event);
    Ok(())
}

#[test]
fn tool_output_round_trip_preserves_raw_tool_call_id() -> Result<(), Box<dyn Error>> {
    let event = ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: "tool_1:output".to_string(),
            details: ThreadItemDetails::ToolOutput(Box::new(ToolOutputItem {
                subagent_ids: Vec::new(),
                is_delta: None,
                call_id: "tool_1".to_string(),
                tool_call_id: Some("tool_call_0".to_string()),
                spool_path: None,
                output: "done".to_string(),
                exit_code: Some(0),
                status: ToolCallStatus::Completed,
                app_previews: Vec::new(),
            })),
        },
    });

    let json = serde_json::to_string(&event)?;
    let restored: ThreadEvent = serde_json::from_str(&json)?;

    assert_eq!(restored, event);
    Ok(())
}

#[test]
fn tool_output_app_previews_round_trip_and_omit_when_empty() -> Result<(), Box<dyn Error>> {
    let item = ToolOutputItem {
        subagent_ids: Vec::new(),
        is_delta: None,
        call_id: "tool_1".to_string(),
        tool_call_id: None,
        spool_path: None,
        output: "done".to_string(),
        exit_code: Some(0),
        status: ToolCallStatus::Completed,
        app_previews: vec![AppPreviewItem {
            uri: "ui://demo/app.html".to_string(),
            mime_type: Some("text/html;profile=mcp-app".to_string()),
            bytes: 4312,
            blocks: 1,
            ui: Some(AppUiPosture {
                connect_domains: vec!["https://api.example.com".to_string()],
                permissions: vec!["camera".to_string()],
                ..AppUiPosture::default()
            }),
        }],
    };

    let value = serde_json::to_value(&item)?;
    assert_eq!(value["app_previews"][0]["uri"], "ui://demo/app.html");
    assert_eq!(value["app_previews"][0]["ui"]["connect_domains"], serde_json::json!(["https://api.example.com"]));
    // Empty lists are omitted; absent fields decode to empty.
    assert!(value["app_previews"][0]["ui"].get("frame_domains").is_none());
    let restored: ToolOutputItem = serde_json::from_value(value)?;
    assert_eq!(restored, item);

    let bare = ToolOutputItem {
        subagent_ids: Vec::new(),
        is_delta: None,
        call_id: "tool_1".to_string(),
        tool_call_id: None,
        spool_path: None,
        output: "done".to_string(),
        exit_code: Some(0),
        status: ToolCallStatus::Completed,
        app_previews: Vec::new(),
    };
    let value = serde_json::to_value(&bare)?;
    assert!(value.get("app_previews").is_none());

    // Legacy payloads without the field decode to empty previews.
    let legacy = serde_json::json!({
        "call_id": "tool_1",
        "output": "done",
        "status": "completed",
    });
    let restored: ToolOutputItem = serde_json::from_value(legacy)?;
    assert!(restored.app_previews.is_empty());
    assert_eq!(restored.is_delta, None);
    let mut delta = restored;
    delta.is_delta = Some(true);
    let encoded = serde_json::to_value(&delta)?;
    assert_eq!(encoded["is_delta"], true);
    assert_eq!(serde_json::from_value::<ToolOutputItem>(encoded)?.is_delta, Some(true));
    Ok(())
}

#[test]
fn tool_output_subagent_ids_round_trip_and_omit_when_empty() -> Result<(), Box<dyn Error>> {
    let legacy = serde_json::json!({"call_id": "spawn", "output": "", "status": "completed"});
    let mut item: ToolOutputItem = serde_json::from_value(legacy)?;
    assert!(item.subagent_ids.is_empty(), "older producers decode to no children");
    assert!(serde_json::to_value(&item)?.get("subagent_ids").is_none(), "empty ids are omitted");

    item.subagent_ids = vec!["agent-explorer-1".to_string()];
    let value = serde_json::to_value(&item)?;
    assert_eq!(value["subagent_ids"], serde_json::json!(["agent-explorer-1"]));
    assert_eq!(serde_json::from_value::<ToolOutputItem>(value)?, item);
    Ok(())
}

#[test]
fn harness_item_round_trip() -> Result<(), Box<dyn Error>> {
    let event = ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: "harness_1".to_string(),
            details: ThreadItemDetails::Harness(Box::new(HarnessEventItem {
                event: HarnessEventKind::VerificationFailed,
                message: Some("cargo check failed".to_string()),
                command: Some("cargo check".to_string()),
                path: None,
                exit_code: Some(101),
                attempt: None,
                error_category: None,
                duration_ms: None,
                task_id: None,
                session_id: None,
                correlation_id: None,
                exec_session_id: None,
                status: None,
                transcript_path: None,
                archive_path: None,
            })),
        },
    });

    let json = serde_json::to_string(&event)?;
    let restored: ThreadEvent = serde_json::from_str(&json)?;

    assert_eq!(restored, event);
    Ok(())
}

#[test]
fn background_completion_harness_item_preserves_terminal_identity() -> Result<(), Box<dyn Error>> {
    let event = ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: "background-completion:task:exec:0".to_string(),
            details: ThreadItemDetails::Harness(Box::new(HarnessEventItem {
                event: HarnessEventKind::BackgroundSubprocessCompleted,
                message: Some("Background subprocess completed successfully".to_string()),
                command: None,
                path: None,
                exit_code: Some(0),
                attempt: None,
                error_category: None,
                duration_ms: None,
                task_id: Some("task".to_string()),
                session_id: Some("child-session".to_string()),
                correlation_id: None,
                exec_session_id: Some("exec-session".to_string()),
                status: Some("stopped".to_string()),
                transcript_path: Some("/tmp/transcript.jsonl".to_string()),
                archive_path: Some("/tmp/archive.json".to_string()),
            })),
        },
    });

    let value = serde_json::to_value(&event)?;
    assert_eq!(value["item"]["event"], "background_subprocess_completed");
    assert_eq!(value["item"]["task_id"], "task");
    assert_eq!(value["item"]["exec_session_id"], "exec-session");
    assert_eq!(value["item"]["status"], "stopped");

    let restored: ThreadEvent = serde_json::from_value(value)?;
    assert_eq!(restored, event);
    Ok(())
}

#[test]
fn blocked_handoff_resolved_uses_stable_wire_name() -> Result<(), Box<dyn Error>> {
    let event = ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: "harness_resolved".to_string(),
            details: ThreadItemDetails::Harness(Box::new(HarnessEventItem {
                event: HarnessEventKind::BlockedHandoffResolved,
                message: Some("resolved".to_string()),
                command: None,
                path: None,
                exit_code: None,
                attempt: None,
                error_category: None,
                duration_ms: None,
                task_id: None,
                session_id: None,
                correlation_id: None,
                exec_session_id: None,
                status: None,
                transcript_path: None,
                archive_path: None,
            })),
        },
    });

    let value = serde_json::to_value(&event)?;
    assert_eq!(value["item"]["event"], "blocked_handoff_resolved");

    let restored: ThreadEvent = serde_json::from_value(value)?;
    assert_eq!(restored, event);
    Ok(())
}

#[test]
fn thread_completed_round_trip() -> Result<(), Box<dyn Error>> {
    let event = ThreadEvent::ThreadCompleted(Box::new(ThreadCompletedEvent {
        completed_at: None,
        thread_id: "thread-1".to_string(),
        session_id: "session-1".to_string(),
        subtype: ThreadCompletionSubtype::ErrorMaxBudgetUsd,
        outcome_code: "budget_limit_reached".to_string(),
        result: None,
        stop_reason: Some("max_tokens".to_string()),
        usage: Usage {
            input_tokens: 10,
            cached_input_tokens: 4,
            cache_creation_tokens: 2,
            output_tokens: 5,
        },
        total_cost_usd: serde_json::Number::from_f64(1.25),
        num_turns: 3,
    }));

    let json = serde_json::to_string(&event)?;
    let restored: ThreadEvent = serde_json::from_str(&json)?;

    assert_eq!(restored, event);
    Ok(())
}

#[test]
fn compact_boundary_round_trip() -> Result<(), Box<dyn Error>> {
    let event = ThreadEvent::ThreadCompactBoundary(Box::new(ThreadCompactBoundaryEvent {
        thread_id: "thread-1".to_string(),
        trigger: CompactionTrigger::Recovery,
        mode: CompactionMode::Provider,
        original_message_count: 12,
        compacted_message_count: 5,
        history_artifact_path: Some("/tmp/history.jsonl".to_string()),
        previous_segment_id: Some("segment-0001".to_string()),
        new_segment_id: Some("segment-0002".to_string()),
        previous_prefix_hash: Some("prefix-before".to_string()),
        new_prefix_hash: Some("prefix-after".to_string()),
        previous_catalog_hash: Some("catalog-before".to_string()),
        new_catalog_hash: Some("catalog-after".to_string()),
    }));

    let json = serde_json::to_string(&event)?;
    let restored: ThreadEvent = serde_json::from_str(&json)?;

    assert_eq!(restored, event);
    Ok(())
}

#[test]
fn compact_boundary_deserializes_legacy_payload_without_segment_metadata() -> Result<(), Box<dyn Error>> {
    let payload = r#"{
        "type":"thread.compact_boundary",
        "thread_id":"thread-1",
        "trigger":"recovery",
        "mode":"provider",
        "original_message_count":12,
        "compacted_message_count":5
    }"#;

    let restored: ThreadEvent = serde_json::from_str(payload)?;
    let ThreadEvent::ThreadCompactBoundary(event) = restored else {
        panic!("expected thread.compact_boundary event");
    };

    assert_eq!(event.thread_id, "thread-1");
    assert_eq!(event.history_artifact_path, None);
    assert_eq!(event.previous_segment_id, None);
    assert_eq!(event.new_segment_id, None);
    assert_eq!(event.previous_prefix_hash, None);
    assert_eq!(event.new_prefix_hash, None);
    assert_eq!(event.previous_catalog_hash, None);
    assert_eq!(event.new_catalog_hash, None);
    Ok(())
}

#[test]
fn tracker_updated_round_trip_preserves_snapshot() -> Result<(), Box<dyn Error>> {
    let snapshot = tracker::TrackerSnapshot {
        title: "Release".to_string(),
        completed: 1,
        total: 2,
        items: vec![
            tracker::TrackerItemState {
                index_path: "1".to_string(),
                description: "Write code".to_string(),
                status: tracker::TrackerItemStatus::Completed,
            },
            tracker::TrackerItemState {
                index_path: "2".to_string(),
                description: "Ship it".to_string(),
                status: tracker::TrackerItemStatus::Pending,
            },
        ],
    };
    let event = ThreadEvent::TrackerUpdated(Box::new(snapshot));
    let json = serde_json::to_string(&event)?;
    assert!(json.contains("\"tracker.updated\""), "tagged variant name: {json}");
    let restored: ThreadEvent = serde_json::from_str(&json)?;
    assert_eq!(restored, event);

    // Unknown item statuses from newer producers decode to the catch-all.
    let status: tracker::TrackerItemStatus = serde_json::from_str("\"archived\"")?;
    assert_eq!(status, tracker::TrackerItemStatus::Unknown);
    assert_eq!(tracker::TrackerItemStatus::InProgress.as_str(), "in_progress");
    Ok(())
}

#[test]
fn user_message_item_round_trips_and_defaults_to_non_final() {
    let full = ThreadItem {
        context: None,
        id: "turn-1:call-1:user_message".to_string(),
        details: ThreadItemDetails::UserMessage(Box::new(UserMessageItem {
            text: "Fixed the parser; see tests.".to_string(),
            is_final: true,
        })),
    };
    let value = serde_json::to_value(&full).expect("serialize user message");
    assert_eq!(value["type"], "user_message");
    assert_eq!(value["is_final"], true);
    assert_eq!(serde_json::from_value::<ThreadItem>(value).expect("deserialize"), full);

    let minimal: ThreadItem =
        serde_json::from_value(serde_json::json!({"id": "m", "type": "user_message", "text": "Working on it."}))
            .expect("deserialize minimal");
    let ThreadItemDetails::UserMessage(message) = &minimal.details else {
        panic!("expected user message, got {:?}", minimal.details);
    };
    assert!(!message.is_final);
}
