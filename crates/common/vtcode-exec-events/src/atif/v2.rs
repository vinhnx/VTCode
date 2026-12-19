//! ATIF v2.0 `"trajectories"` NDJSON projection of the internal v1.4 fold.
//!
//! One root trajectory per document (root `trajectory_id` may equal
//! `session_id`). Record order obeys the spec: line-1 `meta` (with a
//! lightweight manifest preview), `session`, `trajectory`, then ascending
//! `step` records. Subagent/branch sibling splitting needs actor-grouped
//! folding the v1 builder does not do; `actor_id` is preserved per step as
//! `agent_name` instead of fabricating lineage.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::canonical::{CanonicalAction, canonicalize};
use super::{FinalMetrics as V1FinalMetrics, Step as V1Step, StepMetrics as V1StepMetrics, Trajectory};

/// Wire schema version emitted by this projection.
const ATIF_V2_SCHEMA_VERSION: &str = "ATIF-v2.0";
/// Inline preview ceiling for oversized text fields (spec recommendation).
const INLINE_PREVIEW_BYTES: usize = 16 * 1024;
/// Namespaced extension key preserving the v1 payload losslessly.
const VTCODE_V1_EXTENSION: &str = "io.vtcode.v1";

pub type Extensions = BTreeMap<String, Value>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DocumentMeta {
    schema_version: String,
    document_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    create_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    manifest: Option<DocumentManifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DocumentManifest {
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    sessions: Vec<AtifRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    trajectories: Vec<AtifRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentMetadata {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<ModelMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ErrorInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Session {
    #[serde(skip_serializing_if = "Option::is_none")]
    start_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    final_metrics: Option<FinalMetrics>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrajectoryMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<AgentMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_step_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    final_metrics: Option<FinalMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

/// Inclusive token accounting: `input_tokens` already contains cache
/// read/write tokens; `output_tokens` contains reasoning tokens. VT Code's
/// `normalized_turn_usage` guarantees this upstream (Anthropic/Minimax
/// exclusive counts are summed there); the `max` guard only keeps the
/// emitted document spec-valid if a future producer regresses.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct StepMetrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_write_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cost_usd: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FinalMetrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    total_input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_cache_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_cache_write_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_cost_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_steps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TruncationInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    original_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    strategy: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FieldModification {
    #[serde(skip_serializing_if = "Option::is_none")]
    truncation: Option<TruncationInfo>,
}

pub type ModifiedFields = BTreeMap<String, FieldModification>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompactionInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    trigger: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    boundary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReasoningContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ContentPart {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    part_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<ReasoningContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    modified_fields: Option<ModifiedFields>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Action {
    action_id: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    action_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    arguments: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<Vec<ContentPart>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    errored: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ErrorInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    canonical: Option<CanonicalAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Step {
    step_id: u64,
    source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<ModelMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compaction: Option<CompactionInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    content: Vec<ContentPart>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    actions: Vec<Action>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metrics: Option<StepMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Extensions>,
}

/// One NDJSON line envelope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum AtifRecord {
    Meta {
        meta: DocumentMeta,
    },
    Session {
        session_id: String,
        session: Session,
    },
    Trajectory {
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        trajectory_id: String,
        trajectory: TrajectoryMeta,
    },
    Step {
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        trajectory_id: String,
        step: Step,
    },
}

fn inclusive_input(input: Option<u64>, read: Option<u64>, write: Option<u64>) -> Option<u64> {
    let floor = read.unwrap_or(0).saturating_add(write.unwrap_or(0));
    input.map(|value| value.max(floor))
}

fn cache_write_from_extra(metrics: &V1StepMetrics) -> Option<u64> {
    metrics.extra.as_ref()?.get("cache_creation_tokens")?.as_u64()
}

fn step_metrics_v2(metrics: &V1StepMetrics) -> StepMetrics {
    let read = metrics.cached_tokens;
    let write = cache_write_from_extra(metrics);
    StepMetrics {
        input_tokens: inclusive_input(metrics.prompt_tokens, read, write),
        output_tokens: metrics.completion_tokens,
        cache_read_tokens: read,
        cache_write_tokens: write,
        cost_usd: metrics.cost_usd,
    }
}

fn final_metrics_v2(final_metrics: &V1FinalMetrics, steps: &[V1Step]) -> FinalMetrics {
    // The v1 aggregate never accumulated cache-write; sum the per-step
    // values (still carried in step metrics `extra`) instead of dropping them.
    let total_write: u64 = steps
        .iter()
        .filter_map(|step| step.metrics.as_ref())
        .filter_map(cache_write_from_extra)
        .fold(0u64, u64::saturating_add);
    let read = final_metrics.total_cached_tokens;
    let write = (total_write > 0).then_some(total_write);
    let mut extensions = Extensions::new();
    if let Some(num_turns) = final_metrics.extra.as_ref().and_then(|extra| extra.get("num_turns")) {
        let _ = extensions.insert("io.vtcode.num_turns".to_string(), num_turns.clone());
    }
    FinalMetrics {
        total_input_tokens: inclusive_input(final_metrics.total_prompt_tokens, read, write),
        total_output_tokens: final_metrics.total_completion_tokens,
        total_cache_read_tokens: read,
        total_cache_write_tokens: write,
        // All-or-nothing rollup: builder never records cost, so omit.
        total_cost_usd: None,
        total_steps: final_metrics.total_steps,
        extensions: (!extensions.is_empty()).then_some(extensions),
    }
}

/// Lossy inline truncation: returns the preview plus its modification entry
/// when `text` exceeds the inline ceiling. Preview keeps whole UTF-8 chars.
/// The binary exporter redacts records after projection, so the preview is
/// redacted before write while `original_bytes` counts pre-redaction bytes
/// (this crate cannot depend on the sanitizer in vtcode-commons).
fn truncate_preview(text: &str, key: &str) -> (String, Option<(String, FieldModification)>) {
    if text.len() <= INLINE_PREVIEW_BYTES {
        return (text.to_string(), None);
    }
    let mut end = INLINE_PREVIEW_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let modification = FieldModification {
        truncation: Some(TruncationInfo {
            original_bytes: Some(text.len() as u64),
            strategy: Some("head".to_string()),
        }),
    };
    (text.get(..end).unwrap_or(text).to_string(), Some((key.to_string(), modification)))
}

fn text_part(text: &str) -> ContentPart {
    let (preview, modification) = truncate_preview(text, "text");
    ContentPart {
        part_type: Some("text".to_string()),
        text: Some(preview),
        reasoning: None,
        action_id: None,
        modified_fields: modification.map(|(key, value)| ModifiedFields::from([(key, value)])),
    }
}

fn reasoning_part(text: &str) -> ContentPart {
    let (preview, modification) = truncate_preview(text, "reasoning.text");
    ContentPart {
        part_type: Some("reasoning".to_string()),
        text: None,
        reasoning: Some(ReasoningContent { text: Some(preview) }),
        action_id: None,
        modified_fields: modification.map(|(key, value)| ModifiedFields::from([(key, value)])),
    }
}

fn extra_exit_code(step: &V1Step) -> Option<i32> {
    step.extra
        .as_ref()?
        .get("exit_code")?
        .as_i64()
        .map(|code| i32::try_from(code).unwrap_or(if code < 0 { i32::MIN } else { i32::MAX }))
}

fn extra_tool_status(step: &V1Step) -> Option<String> {
    step.extra.as_ref()?.get("tool_status")?.as_str().map(str::to_string)
}

fn action_arguments(arguments: &Option<Value>) -> Option<Value> {
    let value = arguments.as_ref()?;
    match value {
        Value::Object(_) => Some(value.clone()),
        // Spec types arguments as a record; wrap scalars losslessly.
        other => Some(serde_json::json!({ "value": other })),
    }
}

fn project_action(step: &V1Step, call: &super::AtifToolCall) -> Action {
    let output_text = step
        .observation
        .as_ref()
        .and_then(|observation| {
            observation
                .results
                .iter()
                .find(|result| result.source_call_id == call.tool_call_id)
        })
        .map(|result| result.content.as_str());
    let exit_code = extra_exit_code(step);
    let failed = extra_tool_status(step).as_deref() == Some("failed") || exit_code.is_some_and(|code| code != 0);
    Action {
        action_id: call.tool_call_id.clone(),
        action_type: Some("tool".to_string()),
        name: Some(call.function_name.clone()),
        arguments: action_arguments(&call.arguments),
        output: output_text.map(|text| vec![text_part(text)]),
        errored: failed.then_some(true),
        error: failed.then(|| ErrorInfo {
            code: Some("tool_failed".to_string()),
            message: output_text.map(|text| text.lines().next().unwrap_or_default().to_string()),
        }),
        canonical: Some(canonicalize(&call.function_name, call.arguments.as_ref(), exit_code)),
        extensions: None,
    }
}

fn project_compaction(step: &V1Step) -> Option<CompactionInfo> {
    let compaction = step.extra.as_ref()?.get("compaction")?.as_object()?;
    let boundary = match compaction.get("mode").and_then(Value::as_str) {
        // Both VT Code modes replace summarized history: local rebuilds
        // summary-plus-retained messages; provider (native standalone/inline)
        // returns retained items used as-is.
        Some("local") | Some("provider") => Some("replace".to_string()),
        _ => None,
    };
    let kept: Extensions = compaction
        .iter()
        .filter(|(key, _)| *key != "trigger" && *key != "mode")
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Some(CompactionInfo {
        trigger: compaction.get("trigger").and_then(Value::as_str).map(str::to_string),
        boundary,
        extensions: (!kept.is_empty()).then_some(Extensions::from([(
            VTCODE_V1_EXTENSION.to_string(),
            Value::Object(kept.into_iter().collect()),
        )])),
    })
}

fn actor_name(step: &V1Step) -> Option<String> {
    step.extra
        .as_ref()?
        .get("item_context")?
        .get("actor_id")?
        .as_str()
        .map(str::to_string)
}

fn v1_extensions(step: &V1Step) -> Option<Extensions> {
    let mut payload = serde_json::Map::new();
    if let Some(extra) = &step.extra {
        let _ = payload.insert("extra".to_string(), extra.clone());
    }
    if let Some(observation) = &step.observation {
        if step.tool_calls.as_ref().is_none_or(|calls| calls.is_empty()) {
            // Observations without a colocated action (web search, harness
            // notices) survive under the v1 extension instead of vanishing.
            let results: Vec<Value> = observation
                .results
                .iter()
                .map(|result| serde_json::json!({"source_call_id": result.source_call_id, "content": result.content}))
                .collect();
            let _ = payload.insert("observation_results".to_string(), Value::Array(results));
        }
    }
    if payload.is_empty() {
        return None;
    }
    Some(Extensions::from([(VTCODE_V1_EXTENSION.to_string(), Value::Object(payload))]))
}

fn project_step(step: &V1Step) -> Step {
    let mut content = Vec::new();
    let mut actions = Vec::new();
    if let Some(message) = &step.message {
        if !message.is_empty() {
            content.push(text_part(message));
        }
    }
    if let Some(reasoning) = &step.reasoning_content {
        content.push(reasoning_part(reasoning));
    }
    if let Some(calls) = &step.tool_calls {
        for call in calls {
            content.push(ContentPart {
                part_type: Some("action".to_string()),
                text: None,
                reasoning: None,
                action_id: Some(call.tool_call_id.clone()),
                modified_fields: None,
            });
            actions.push(project_action(step, call));
        }
    }
    Step {
        step_id: step.step_id,
        source: match step.source {
            super::StepSource::System => "system".to_string(),
            super::StepSource::User => "user".to_string(),
            super::StepSource::Agent => "agent".to_string(),
        },
        agent_name: actor_name(step),
        start_time: step.timestamp.clone(),
        end_time: step.timestamp.clone(),
        model: step.model_name.as_ref().map(|name| ModelMetadata { name: Some(name.clone()) }),
        compaction: project_compaction(step),
        content,
        actions,
        metrics: step.metrics.as_ref().map(step_metrics_v2),
        extensions: v1_extensions(step),
    }
}

/// Project a finished v1.4 trajectory into ordered v2.0 records.
pub fn project(trajectory: &Trajectory) -> Vec<AtifRecord> {
    let session_id = trajectory.session_id.clone();
    let timestamps: Vec<&String> = trajectory.steps.iter().filter_map(|step| step.timestamp.as_ref()).collect();
    let start_time = timestamps.first().map(|value| value.to_string());
    let end_time = timestamps.last().map(|value| value.to_string());
    let final_metrics = trajectory
        .final_metrics
        .as_ref()
        .map(|fm| final_metrics_v2(fm, &trajectory.steps));
    let completed = trajectory
        .extra
        .as_ref()
        .is_some_and(|extra| extra.get("completed_at").is_some());
    let agent = AgentMetadata {
        name: trajectory.agent.name.clone(),
        version: Some(trajectory.agent.version.clone()),
        model: trajectory
            .agent
            .model_name
            .as_ref()
            .map(|name| ModelMetadata { name: Some(name.clone()) }),
    };
    let mut traj_extensions = Extensions::new();
    let _ = traj_extensions
        .insert(VTCODE_V1_EXTENSION.to_string(), serde_json::json!({ "schema_version": trajectory.schema_version }));
    let trajectory_meta = TrajectoryMeta {
        status: Some(if completed { "completed" } else { "running" }.to_string()),
        start_time: start_time.clone(),
        end_time: end_time.clone(),
        agent: Some(agent.clone()),
        step_count: Some(trajectory.steps.len() as u64),
        first_step_id: (!trajectory.steps.is_empty()).then_some(1),
        final_metrics: final_metrics.clone(),
        extensions: Some(traj_extensions),
    };
    let session = Session {
        start_time: start_time.clone(),
        end_time,
        final_metrics: final_metrics.clone(),
    };
    // Manifest preview: summary fields only, never step bodies.
    let manifest_agent = AgentMetadata {
        name: agent.name.clone(),
        version: None,
        model: agent.model.clone(),
    };
    let mut manifest_trajectory = trajectory_meta.clone();
    manifest_trajectory.agent = Some(manifest_agent);
    manifest_trajectory.extensions = None;
    let manifest = DocumentManifest {
        sessions: vec![AtifRecord::Session {
            session_id: session_id.clone(),
            session: session.clone(),
        }],
        trajectories: vec![AtifRecord::Trajectory {
            session_id: Some(session_id.clone()),
            trajectory_id: session_id.clone(),
            trajectory: manifest_trajectory,
        }],
    };
    let mut records = vec![
        AtifRecord::Meta {
            meta: DocumentMeta {
                schema_version: ATIF_V2_SCHEMA_VERSION.to_string(),
                document_type: "trajectories".to_string(),
                create_time: None,
                manifest: Some(manifest),
                extensions: None,
            },
        },
        AtifRecord::Session { session_id: session_id.clone(), session },
        AtifRecord::Trajectory {
            session_id: Some(session_id.clone()),
            trajectory_id: session_id.clone(),
            trajectory: trajectory_meta,
        },
    ];
    for step in &trajectory.steps {
        records.push(AtifRecord::Step {
            session_id: Some(session_id.clone()),
            trajectory_id: session_id.clone(),
            step: project_step(step),
        });
    }
    records
}

#[cfg(test)]
mod tests {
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
}
