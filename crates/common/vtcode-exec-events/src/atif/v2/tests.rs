use super::super::Trajectory;
use super::*;
use crate::{
    CompactionMode, CompactionTrigger, ItemCompletedEvent, ThreadCompactBoundaryEvent, ThreadEvent, ThreadItem,
    ThreadItemDetails, ToolCallStatus, ToolInvocationItem, ToolOutputItem, TurnCompletedEvent, Usage,
};

fn fixed_ts() -> chrono::DateTime<chrono::Utc> {
    "2025-01-15T10:30:00Z".parse().unwrap()
}

fn tool_call(
    builder: &mut super::super::AtifTrajectoryBuilder,
    name: &str,
    output: &str,
    status: ToolCallStatus,
    exit_code: Option<i32>,
) {
    let inv = ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: "tool_1".to_string(),
            details: ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
                tool_name: name.to_string(),
                arguments: Some(serde_json::json!({"command": "cargo test", "path": "src/lib.rs"})),
                tool_call_id: Some("tc_0".to_string()),
                status: ToolCallStatus::Completed,
                outcome: None,
            })),
        },
    });
    builder.process_event_at(&inv, fixed_ts());
    let out = ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: "tool_1:output".to_string(),
            details: ThreadItemDetails::ToolOutput(Box::new(ToolOutputItem {
                subagent_ids: Vec::new(),
                is_delta: None,
                call_id: "tool_1".to_string(),
                tool_call_id: Some("tc_0".to_string()),
                spool_path: None,
                output: output.to_string(),
                exit_code,
                status,
                app_previews: Vec::new(),
            })),
        },
    });
    builder.process_event_at(&out, fixed_ts());
}

fn find_action<'a>(steps: &'a [Step], name: &str) -> &'a Action {
    steps
        .iter()
        .flat_map(|step| step.actions.iter())
        .find(|action| action.name.as_deref() == Some(name))
        .expect("action")
}

#[test]
fn ndjson_ordering_manifest_and_reader_round_trip() {
    let mut builder = super::super::AtifTrajectoryBuilder::new(super::super::AtifAgent::vtcode());
    tool_call(&mut builder, "exec_command", "ok", ToolCallStatus::Completed, Some(0));
    let trajectory = builder.finish(None);
    let ndjson = project(&trajectory)
        .iter()
        .map(|record| serde_json::to_string(record).expect("serialize record"))
        .collect::<Vec<_>>()
        .join("\n");

    let lines: Vec<Value> = ndjson.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let kinds: Vec<&str> = lines.iter().map(|line| line["type"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["meta", "session", "trajectory", "step"]);
    assert_eq!(lines[0]["meta"]["document_type"], "trajectories");
    assert_eq!(lines[0]["meta"]["manifest"]["trajectories"][0]["trajectory"]["step_count"], 1);
    assert!(lines[0]["meta"]["manifest"].to_string().find("content").is_none(), "manifest stays lightweight");
    assert_eq!(lines[3]["step"]["step_id"], 1);
    assert!(super::super::reader::content_has_steps(&ndjson));
    assert_eq!(detect_steps(&ndjson), vec![1]);
}

fn detect_steps(ndjson: &str) -> Vec<u64> {
    ndjson
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|value| value["type"] == "step")
        .map(|value| value["step"]["step_id"].as_u64().unwrap())
        .collect()
}

fn projected_steps(trajectory: &Trajectory) -> Vec<Step> {
    project(trajectory)
        .into_iter()
        .filter_map(|record| match record {
            AtifRecord::Step { step, .. } => Some(step),
            _ => None,
        })
        .collect()
}

#[test]
fn inclusive_metrics_split_cache_write() {
    let mut builder = super::super::AtifTrajectoryBuilder::new(super::super::AtifAgent::vtcode());
    builder.process_event_at(
        &ThreadEvent::TurnCompleted(TurnCompletedEvent {
            final_response_item_id: None,
            completed_at: None,
            usage: Usage {
                input_tokens: 1000,
                cached_input_tokens: 200,
                cache_creation_tokens: 50,
                output_tokens: 300,
            },
            in_progress_exec_sessions: Vec::new(),
        }),
        fixed_ts(),
    );
    let trajectory = builder.finish(None);
    let steps = projected_steps(&trajectory);
    let metrics = steps.last().expect("metrics step").metrics.clone().expect("metrics");
    assert_eq!(metrics.input_tokens, Some(1000));
    assert_eq!(metrics.cache_read_tokens, Some(200));
    assert_eq!(metrics.cache_write_tokens, Some(50));
    assert_eq!(metrics.output_tokens, Some(300));

    let records = project(&trajectory);
    let traj = records
        .iter()
        .find_map(|r| match r {
            AtifRecord::Trajectory { trajectory, .. } => Some(trajectory),
            _ => None,
        })
        .unwrap();
    let fm = traj.final_metrics.clone().expect("final");
    assert_eq!(fm.total_cache_write_tokens, Some(50), "v1 aggregate dropped write tokens; v2 sums them");
    assert_eq!(fm.total_cost_usd, None, "all-or-nothing cost rollup omits unknown cost");
    // Inclusive invariant holds with margin.
    assert!(fm.total_input_tokens.unwrap() >= 200 + 50);
}

#[test]
fn failed_tool_output_stays_pristine_with_structured_error() {
    let mut builder = super::super::AtifTrajectoryBuilder::new(super::super::AtifAgent::vtcode());
    tool_call(&mut builder, "exec_command", "boom happened", ToolCallStatus::Failed, Some(1));
    let trajectory = builder.finish(None);
    let v1_step = &trajectory.steps[0];
    assert_eq!(
        v1_step.observation.as_ref().unwrap().results[0].content,
        "boom happened",
        "no [FAILED] suffix pollution"
    );

    let steps = projected_steps(&trajectory);
    let action = find_action(&steps, "exec_command");
    assert_eq!(action.errored, Some(true));
    assert_eq!(action.error.as_ref().unwrap().code.as_deref(), Some("tool_failed"));
    assert_eq!(action.output.as_ref().unwrap()[0].text.as_deref(), Some("boom happened"));
    let canonical = serde_json::to_value(action.canonical.as_ref().unwrap()).unwrap();
    assert_eq!(canonical["type"], "shell_command");
    assert_eq!(canonical["shell_command"]["exit_code"], 1);
}

#[test]
fn oversized_output_is_truncated_with_original_bytes() {
    let big = "x".repeat(20_000);
    let mut builder = super::super::AtifTrajectoryBuilder::new(super::super::AtifAgent::vtcode());
    tool_call(&mut builder, "read_file", &big, ToolCallStatus::Completed, Some(0));
    let trajectory = builder.finish(None);
    let steps = projected_steps(&trajectory);
    let action = find_action(&steps, "read_file");
    let part = &action.output.as_ref().unwrap()[0];
    assert_eq!(part.text.as_ref().unwrap().len(), INLINE_PREVIEW_BYTES);
    let truncation = part.modified_fields.as_ref().unwrap()["text"].truncation.as_ref().unwrap();
    assert_eq!(truncation.original_bytes, Some(20_000));
    assert_eq!(truncation.strategy.as_deref(), Some("head"));
}

#[test]
fn compaction_projects_structured_info() {
    let mut builder = super::super::AtifTrajectoryBuilder::new(super::super::AtifAgent::vtcode());
    builder.process_event_at(
        &ThreadEvent::ThreadCompactBoundary(Box::new(ThreadCompactBoundaryEvent {
            thread_id: "thread-1".to_string(),
            trigger: CompactionTrigger::Auto,
            mode: CompactionMode::Local,
            original_message_count: 12,
            compacted_message_count: 5,
            history_artifact_path: Some("/tmp/history.json".to_string()),
            previous_segment_id: Some("segment-0001".to_string()),
            new_segment_id: Some("segment-0002".to_string()),
            previous_prefix_hash: None,
            new_prefix_hash: None,
            previous_catalog_hash: None,
            new_catalog_hash: None,
        })),
        fixed_ts(),
    );
    let trajectory = builder.finish(None);
    let steps = projected_steps(&trajectory);
    let compaction = steps[0].compaction.as_ref().expect("compaction info");
    assert_eq!(compaction.trigger.as_deref(), Some("auto"));
    assert_eq!(compaction.boundary.as_deref(), Some("replace"));
    let kept = compaction.extensions.as_ref().unwrap()[VTCODE_V1_EXTENSION].clone();
    assert_eq!(kept["new_segment_id"], "segment-0002");
    assert_eq!(kept["original_message_count"], 12);

    // Provider mode replaces history too (native retained items).
    let mut provider_builder = super::super::AtifTrajectoryBuilder::new(super::super::AtifAgent::vtcode());
    provider_builder.process_event_at(
        &ThreadEvent::ThreadCompactBoundary(Box::new(ThreadCompactBoundaryEvent {
            thread_id: "thread-1".to_string(),
            trigger: CompactionTrigger::Manual,
            mode: CompactionMode::Provider,
            original_message_count: 3,
            compacted_message_count: 1,
            history_artifact_path: None,
            previous_segment_id: None,
            new_segment_id: None,
            previous_prefix_hash: None,
            new_prefix_hash: None,
            previous_catalog_hash: None,
            new_catalog_hash: None,
        })),
        fixed_ts(),
    );
    let provider_steps = projected_steps(&provider_builder.finish(None));
    assert_eq!(
        provider_steps[0]
            .compaction
            .as_ref()
            .expect("provider compaction")
            .boundary
            .as_deref(),
        Some("replace")
    );
}
