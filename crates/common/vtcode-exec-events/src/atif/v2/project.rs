//! v1.4 -> v2.0 projection: per-step conversion helpers and the
//! [`super::project`] entry point over the types declared in `super`.

use serde_json::Value;

use super::super::canonical::canonicalize;
use super::super::{FinalMetrics as V1FinalMetrics, Step as V1Step, StepMetrics as V1StepMetrics, Trajectory};
use super::*;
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

fn project_action(step: &V1Step, call: &super::super::AtifToolCall) -> Action {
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
            super::super::StepSource::System => "system".to_string(),
            super::super::StepSource::User => "user".to_string(),
            super::super::StepSource::Agent => "agent".to_string(),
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
