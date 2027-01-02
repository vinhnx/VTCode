//! Builder folding `ThreadEvent` streams into ATIF `Step`s.
use chrono::{DateTime, Utc};
use serde_json::Value;

use super::{
    ATIF_SCHEMA_VERSION, AtifAgent, AtifToolCall, FinalMetrics, Observation, ObservationResult, Step, StepMetrics,
    StepSource, Trajectory,
};
use crate::{ThreadEvent, ThreadItemDetails, ToolCallStatus};

/// Stateful collector that converts a live [`ThreadEvent`] stream into an
/// ATIF-compliant [`Trajectory`].
///
/// Feed events via [`process_event`](Self::process_event) (timestamps at
/// observation time) or [`process_event_at`](Self::process_event_at)
/// (deterministic timestamps for tests). Call [`finish`](Self::finish) to
/// produce the final trajectory.
#[must_use = "finish the trajectory before discarding the builder"]
pub struct AtifTrajectoryBuilder {
    completed_at: Option<String>,
    agent: AtifAgent,
    session_id: Option<String>,
    steps: Vec<Step>,
    next_step_id: u64,
    // Running token accumulators for final metrics
    total_input_tokens: u64,
    total_output_tokens: u64,
    total_cached_tokens: u64,
    num_turns: usize,
    /// Whether any per-turn `TurnCompleted`/`TurnFailed` usage was observed.
    /// Guards the `ThreadCompleted` aggregate from double-counting usage.
    saw_per_turn_usage: bool,
    /// Pending tool invocations awaiting matching ToolOutput.
    pending_tool_calls: Vec<PendingToolCall>,
}

struct PendingToolCall {
    call_id: String,
    tool_call_id: Option<String>,
    tool_name: String,
    arguments: Option<Value>,
    timestamp: String,
}

impl AtifTrajectoryBuilder {
    /// Create a new builder for the given agent.
    pub fn new(agent: AtifAgent) -> Self {
        Self {
            agent,
            completed_at: None,
            session_id: None,
            steps: Vec::new(),
            next_step_id: 1,
            total_input_tokens: 0,
            total_output_tokens: 0,
            total_cached_tokens: 0,
            num_turns: 0,
            saw_per_turn_usage: false,
            pending_tool_calls: Vec::new(),
        }
    }

    /// Set the session ID explicitly. If not set, it will be derived from
    /// `ThreadStarted` or `ThreadCompleted` events.
    pub fn set_session_id(&mut self, id: impl Into<String>) {
        self.session_id = Some(id.into());
    }

    /// Process a thread event using the current wall-clock time.
    pub fn process_event(&mut self, event: &ThreadEvent) {
        self.process_event_at(event, Utc::now());
    }

    /// Process a thread event with an explicit timestamp (for deterministic tests).
    pub fn process_event_at(&mut self, event: &ThreadEvent, ts: DateTime<Utc>) {
        let first_step = self.steps.len();
        let ts_str = ts.to_rfc3339();
        match event {
            ThreadEvent::ThreadStarted(e) => {
                if self.session_id.is_none() {
                    self.session_id = Some(e.thread_id.clone());
                }
            }
            ThreadEvent::ThreadCompleted(e) => {
                self.completed_at = e.completed_at.clone();
                if self.session_id.is_none() {
                    self.session_id = Some(e.session_id.clone());
                }
                self.num_turns = e.num_turns;
                // `ThreadCompleted` carries the *aggregate* usage, which equals
                // the sum of per-turn usage already accumulated by the
                // `TurnCompleted`/`TurnFailed` arms. Only fall back to it when
                // no per-turn usage was observed (e.g. a harness that emits
                // only the thread aggregate), otherwise totals double-count.
                if !self.saw_per_turn_usage {
                    self.total_input_tokens = self.total_input_tokens.saturating_add(e.usage.input_tokens);
                    self.total_output_tokens = self.total_output_tokens.saturating_add(e.usage.output_tokens);
                    self.total_cached_tokens = self.total_cached_tokens.saturating_add(e.usage.cached_input_tokens);
                }
            }
            ThreadEvent::TurnCompleted(e) => {
                self.saw_per_turn_usage = true;
                self.total_input_tokens = self.total_input_tokens.saturating_add(e.usage.input_tokens);
                self.total_output_tokens = self.total_output_tokens.saturating_add(e.usage.output_tokens);
                self.total_cached_tokens = self.total_cached_tokens.saturating_add(e.usage.cached_input_tokens);
                self.num_turns += 1;

                let mut step = Step::new(self.next_step_id, StepSource::System, "turn_completed");
                step.timestamp = Some(ts_str);
                step.metrics = Some(StepMetrics::from_usage(&e.usage));
                if !e.in_progress_exec_sessions.is_empty() {
                    step.extra = Some(serde_json::json!({
                        "in_progress_exec_sessions": e.in_progress_exec_sessions,
                    }));
                }
                self.push_step(step);
            }
            ThreadEvent::TurnFailed(e) => {
                if let Some(usage) = &e.usage {
                    self.saw_per_turn_usage = true;
                    self.total_input_tokens = self.total_input_tokens.saturating_add(usage.input_tokens);
                    self.total_output_tokens = self.total_output_tokens.saturating_add(usage.output_tokens);
                    self.total_cached_tokens = self.total_cached_tokens.saturating_add(usage.cached_input_tokens);
                }
                let mut step = Step::new(self.next_step_id, StepSource::System, &e.message);
                step.timestamp = Some(ts_str);
                step.metrics = e.usage.as_ref().map(StepMetrics::from_usage);
                self.push_step(step);
            }
            ThreadEvent::TurnBlocked(e) => {
                if let Some(usage) = &e.usage {
                    self.saw_per_turn_usage = true;
                    self.total_input_tokens = self.total_input_tokens.saturating_add(usage.input_tokens);
                    self.total_output_tokens = self.total_output_tokens.saturating_add(usage.output_tokens);
                    self.total_cached_tokens = self.total_cached_tokens.saturating_add(usage.cached_input_tokens);
                }
                let mut step = Step::new(self.next_step_id, StepSource::System, &e.message);
                step.timestamp = Some(ts_str);
                step.metrics = e.usage.as_ref().map(StepMetrics::from_usage);
                step.extra = Some(serde_json::json!({
                    "last_tool": e.last_tool,
                    "blocked_streak": e.blocked_streak,
                    "blocked_total": e.blocked_total,
                    "consecutive_cap": e.consecutive_cap,
                    "total_cap": e.total_cap,
                    "recovery_active": e.recovery_active,
                }));
                self.push_step(step);
            }
            ThreadEvent::ItemCompleted(e) => {
                self.process_item_completed(&e.item.id, &e.item.details, &ts_str);
            }
            ThreadEvent::AppSandboxDenied(e) => {
                let mut step = Step::new(
                    self.next_step_id,
                    StepSource::System,
                    format!("app_sandbox_denied: {} refused {}", e.tool, e.uris.join(", ")),
                );
                step.timestamp = Some(ts_str);
                step.extra = Some(serde_json::json!({
                    "tool": e.tool,
                    "tier": e.tier,
                    "uris": e.uris,
                }));
                self.push_step(step);
            }
            ThreadEvent::ThreadCompactBoundary(e) => {
                let msg = format!(
                    "context_compaction: {} messages -> {} messages ({})",
                    e.original_message_count,
                    e.compacted_message_count,
                    e.trigger.as_str()
                );
                let mut step = Step::new(self.next_step_id, StepSource::System, msg);
                step.timestamp = Some(ts_str);
                // Preserve structured compaction identity for the v2.0
                // `CompactionInfo` projection; the message stays a fallback.
                let mut compaction = serde_json::Map::new();
                let _ = compaction.insert("trigger".to_string(), Value::String(e.trigger.as_str().to_string()));
                let _ = compaction.insert("mode".to_string(), Value::String(e.mode.as_str().to_string()));
                let _ = compaction.insert("original_message_count".to_string(), Value::from(e.original_message_count));
                let _ =
                    compaction.insert("compacted_message_count".to_string(), Value::from(e.compacted_message_count));
                for (key, value) in [
                    ("history_artifact_path", e.history_artifact_path.as_ref()),
                    ("previous_segment_id", e.previous_segment_id.as_ref()),
                    ("new_segment_id", e.new_segment_id.as_ref()),
                    ("previous_prefix_hash", e.previous_prefix_hash.as_ref()),
                    ("new_prefix_hash", e.new_prefix_hash.as_ref()),
                    ("previous_catalog_hash", e.previous_catalog_hash.as_ref()),
                    ("new_catalog_hash", e.new_catalog_hash.as_ref()),
                ] {
                    if let Some(value) = value {
                        let _ = compaction.insert(key.to_string(), Value::String(value.clone()));
                    }
                }
                step.extra = Some(serde_json::json!({ "compaction": compaction }));
                self.push_step(step);
            }
            ThreadEvent::ContextReset(e) => {
                let msg = format!(
                    "context_reset: {}% context used; plan preserved: {}; tool budget reset: {}",
                    e.previous_context_usage_percent, e.plan_preserved, e.tool_budget_reset
                );
                let mut step = Step::new(self.next_step_id, StepSource::System, msg);
                step.timestamp = Some(ts_str);
                step.extra = Some(serde_json::json!({
                    "thread_id": e.thread_id,
                    "turn_id": e.turn_id,
                    "trigger": e.trigger,
                    "plan_preserved": e.plan_preserved,
                    "previous_context_usage_percent": e.previous_context_usage_percent,
                    "tool_budget_reset": e.tool_budget_reset,
                }));
                self.push_step(step);
            }
            ThreadEvent::Error(e) => {
                let mut step = Step::new(self.next_step_id, StepSource::System, &e.message);
                step.timestamp = Some(ts_str);
                self.push_step(step);
            }
            // Skip streaming/lifecycle events that don't map to ATIF steps
            ThreadEvent::TurnStarted(e) => {
                if let Some(context) = &e.context {
                    let mut step = Step::new(
                        self.next_step_id,
                        StepSource::Agent,
                        context.goal.as_deref().unwrap_or("Turn started"),
                    );
                    step.source = StepSource::User;
                    step.timestamp = Some(context.timestamp.clone());
                    step.extra = Some(serde_json::json!({"execution_context": context}));
                    self.push_step(step);
                }
            }
            ThreadEvent::MatrixUpdated(_)
            | ThreadEvent::TrackerUpdated(_)
            | ThreadEvent::GoalUpdated(_)
            | ThreadEvent::ItemStarted(_)
            | ThreadEvent::ItemUpdated(_)
            | ThreadEvent::PlanDelta(_)
            | ThreadEvent::PlanApprovalRequested(_)
            | ThreadEvent::PlanApprovalResolved(_)
            | ThreadEvent::PermissionRequested(_)
            | ThreadEvent::PermissionResolved(_)
            | ThreadEvent::Interjected(_)
            | ThreadEvent::Unknown => {}
        }
        for step in self.steps.iter_mut().skip(first_step) {
            let context = match event {
                ThreadEvent::ItemCompleted(e) => e.item.context.as_deref(),
                _ => None,
            };
            if let Some(context) = context {
                step.timestamp = Some(context.timestamp.clone());
                let extra = step.extra.get_or_insert_with(|| serde_json::json!({}));
                if let Some(extra) = extra.as_object_mut() {
                    let _ = extra.insert("item_context".into(), serde_json::json!(context));
                }
            }
            match event {
                ThreadEvent::TurnCompleted(e) => {
                    if let Some(ts) = &e.completed_at {
                        step.timestamp = Some(ts.to_string());
                    }
                }
                ThreadEvent::TurnFailed(e) => {
                    if let Some(ts) = &e.completed_at {
                        step.timestamp = Some(ts.to_string());
                    }
                }
                ThreadEvent::TurnBlocked(e) => {
                    if let Some(ts) = &e.completed_at {
                        step.timestamp = Some(ts.clone());
                    }
                }
                _ => {}
            }
        }
    }

    fn process_item_completed(&mut self, item_id: &str, details: &ThreadItemDetails, ts: &str) {
        match details {
            ThreadItemDetails::Decision(d) => {
                let mut step = Step::new(self.next_step_id, StepSource::Agent, &d.summary);
                step.timestamp = Some(ts.to_owned());
                step.extra = Some(
                    serde_json::json!({"vtcode_item_type": "decision", "public_rationale": d.rationale, "alternatives": d.alternatives, "evidence_ids": d.evidence_ids}),
                );
                self.push_step(step);
            }
            ThreadItemDetails::AgentMessage(msg) => {
                let mut step = Step::new(self.next_step_id, StepSource::Agent, &msg.text);
                step.timestamp = Some(ts.to_string());
                self.push_step(step);
            }
            ThreadItemDetails::UserMessage(msg) => {
                let mut step = Step::user(self.next_step_id, &msg.text);
                step.timestamp = Some(ts.to_owned());
                step.extra = Some(serde_json::json!({
                    "vtcode_item_type": "user_message",
                    "is_final": msg.is_final,
                }));
                self.push_step(step);
            }
            ThreadItemDetails::Plan(plan) => {
                let mut step = Step::new(self.next_step_id, StepSource::Agent, &plan.text);
                step.timestamp = Some(ts.to_string());
                step.extra = Some(serde_json::json!({ "vtcode_item_type": "plan" }));
                self.push_step(step);
            }
            ThreadItemDetails::Reasoning(r) => {
                let mut step = Step::new(self.next_step_id, StepSource::Agent, "");
                step.timestamp = Some(ts.to_string());
                if let Some(diagnostic) = &r.diagnostic {
                    step.message = Some(diagnostic.summary.clone());
                    step.extra = Some(serde_json::json!({ "diagnostic": diagnostic }));
                } else {
                    step.reasoning_content = Some(r.text.clone());
                    step.message = None;
                }
                self.push_step(step);
            }
            ThreadItemDetails::ToolInvocation(inv) => {
                // Buffer the invocation; we'll pair it with the ToolOutput
                self.pending_tool_calls.push(PendingToolCall {
                    call_id: item_id.to_string(),
                    tool_call_id: inv.tool_call_id.clone(),
                    tool_name: inv.tool_name.clone(),
                    arguments: inv.arguments.clone(),
                    timestamp: ts.to_string(),
                });
            }
            ThreadItemDetails::ToolOutput(output) => {
                // Find the matching pending invocation
                let pending_idx = self.pending_tool_calls.iter().position(|p| p.call_id == output.call_id);

                let (tool_name, arguments, tool_call_id, inv_ts) = if let Some(idx) = pending_idx {
                    let p = self.pending_tool_calls.remove(idx);
                    (p.tool_name, p.arguments, p.tool_call_id, p.timestamp)
                } else {
                    ("unknown".to_string(), None, output.tool_call_id.clone(), ts.to_string())
                };

                let call_id = tool_call_id.clone().unwrap_or_else(|| output.call_id.clone());

                let mut step = Step::new(self.next_step_id, StepSource::Agent, "");
                step.timestamp = Some(inv_ts);
                step.message = None;
                step.tool_calls = Some(vec![AtifToolCall {
                    tool_call_id: call_id.clone(),
                    function_name: tool_name,
                    arguments,
                }]);

                // Keep raw output pristine; status travels as structured
                // `extra` so v2.0 projection can set `errored`/`exit_code`
                // without parsing payload text (ATIF v2.0 canonical errors).
                let content = output.output.clone();
                step.observation = Some(Observation {
                    results: vec![ObservationResult { source_call_id: call_id, content }],
                });
                let nonzero_exit = output.exit_code.is_some_and(|code| code != 0);
                if output.status != ToolCallStatus::Completed || nonzero_exit {
                    let status = match output.status {
                        ToolCallStatus::Failed => "failed",
                        ToolCallStatus::InProgress => "in_progress",
                        ToolCallStatus::Completed => "completed",
                    };
                    let mut extra = serde_json::Map::new();
                    let _ = extra.insert("tool_status".to_string(), Value::String(status.to_string()));
                    if let Some(exit_code) = output.exit_code {
                        let _ = extra.insert("exit_code".to_string(), Value::from(exit_code));
                    }
                    step.extra = Some(Value::Object(extra));
                }
                self.push_step(step);
            }
            ThreadItemDetails::CommandExecution(cmd) => {
                let call_id = item_id.to_string();
                let mut step = Step::new(self.next_step_id, StepSource::Agent, "");
                step.timestamp = Some(ts.to_string());
                step.message = None;
                step.tool_calls = Some(vec![AtifToolCall {
                    tool_call_id: call_id.clone(),
                    function_name: "command_execution".to_string(),
                    arguments: Some(serde_json::json!({
                        "command": cmd.command,
                        "arguments": cmd.arguments,
                    })),
                }]);
                step.observation = Some(Observation {
                    results: vec![ObservationResult {
                        source_call_id: call_id,
                        content: cmd.aggregated_output.clone(),
                    }],
                });
                if let Some(exit_code) = cmd.exit_code {
                    step.extra = Some(serde_json::json!({ "exit_code": exit_code }));
                }
                self.push_step(step);
            }
            ThreadItemDetails::McpToolCall(mcp) => {
                let call_id = item_id.to_string();
                let mut step = Step::new(self.next_step_id, StepSource::Agent, "");
                step.timestamp = Some(ts.to_string());
                step.message = None;
                step.tool_calls = Some(vec![AtifToolCall {
                    tool_call_id: call_id.clone(),
                    function_name: mcp.tool_name.clone(),
                    arguments: mcp.arguments.clone(),
                }]);
                if let Some(result) = &mcp.result {
                    step.observation = Some(Observation {
                        results: vec![ObservationResult { source_call_id: call_id, content: result.clone() }],
                    });
                }
                if matches!(mcp.status, Some(crate::McpToolCallStatus::Failed)) {
                    step.extra = Some(serde_json::json!({ "tool_status": "failed" }));
                }
                self.push_step(step);
            }
            ThreadItemDetails::FileChange(fc) => {
                let changes: Vec<String> = fc.changes.iter().map(|c| format!("{}: {:?}", c.path, c.kind)).collect();
                let msg = format!("file_changes: {}", changes.join(", "));
                let mut step = Step::new(self.next_step_id, StepSource::System, msg);
                step.timestamp = Some(ts.to_string());
                let mut extra = serde_json::Map::new();
                let _ = extra.insert("vtcode_item_type".to_string(), Value::String("file_change".to_string()));
                let _ = extra.insert("status".to_string(), Value::String(fc.status.as_str().to_string()));
                let changes_json: Vec<Value> = fc
                    .changes
                    .iter()
                    .map(|c| serde_json::json!({ "path": c.path, "kind": format!("{:?}", c.kind) }))
                    .collect();
                let _ = extra.insert("changes".to_string(), Value::Array(changes_json));
                if let Some(additions) = fc.additions {
                    let _ = extra.insert("additions".to_string(), Value::from(additions));
                }
                if let Some(deletions) = fc.deletions {
                    let _ = extra.insert("deletions".to_string(), Value::from(deletions));
                }
                if let Some(incomplete) = fc.diff_incomplete {
                    let _ = extra.insert("diff_incomplete".to_string(), Value::Bool(incomplete));
                }
                if let Some(diff) = &fc.unified_diff {
                    let _ = extra.insert("unified_diff".to_string(), Value::String(diff.clone()));
                }
                step.extra = Some(Value::Object(extra));
                self.push_step(step);
            }
            ThreadItemDetails::WebSearch(ws) => {
                let mut step = Step::new(self.next_step_id, StepSource::System, format!("web_search: {}", ws.query));
                step.timestamp = Some(ts.to_string());
                if let Some(provider) = &ws.provider {
                    step.extra = Some(serde_json::json!({ "provider": provider }));
                }
                if let Some(results) = &ws.results {
                    step.observation = Some(Observation {
                        results: results
                            .iter()
                            .enumerate()
                            .map(|(i, r)| ObservationResult {
                                source_call_id: format!("search_{i}"),
                                content: r.clone(),
                            })
                            .collect(),
                    });
                }
                self.push_step(step);
            }
            ThreadItemDetails::Harness(h) => {
                let msg = format!("harness: {:?}", h.event);
                let mut step = Step::new(self.next_step_id, StepSource::System, msg);
                step.timestamp = Some(ts.to_string());
                let mut extra = serde_json::Map::new();
                if let Some(m) = &h.message {
                    let _ = extra.insert("harness_message".to_string(), Value::String(m.clone()));
                }
                if matches!(
                    h.event,
                    crate::HarnessEventKind::BackgroundSubprocessCompleted
                        | crate::HarnessEventKind::SessionMessageSent
                        | crate::HarnessEventKind::SessionMessageReceived
                        | crate::HarnessEventKind::SessionMessageExpired
                        | crate::HarnessEventKind::SkillCommandCompleted
                ) {
                    for (key, value) in [
                        ("task_id", h.task_id.as_ref()),
                        ("session_id", h.session_id.as_ref()),
                        ("correlation_id", h.correlation_id.as_ref()),
                        ("exec_session_id", h.exec_session_id.as_ref()),
                        ("status", h.status.as_ref()),
                        ("transcript_path", h.transcript_path.as_ref()),
                        ("archive_path", h.archive_path.as_ref()),
                        ("error_category", h.error_category.as_ref()),
                    ] {
                        if let Some(value) = value {
                            let _ = extra.insert(key.to_string(), Value::String(value.clone()));
                        }
                    }
                    if let Some(exit_code) = h.exit_code {
                        let _ = extra.insert("exit_code".to_string(), Value::from(exit_code));
                    }
                }
                if !extra.is_empty() {
                    step.extra = Some(Value::Object(extra));
                }
                self.push_step(step);
            }
            ThreadItemDetails::Error(e) => {
                let mut step = Step::new(self.next_step_id, StepSource::System, &e.message);
                step.timestamp = Some(ts.to_string());
                self.push_step(step);
            }
        }
    }

    fn push_step(&mut self, step: Step) {
        self.next_step_id = step.step_id + 1;
        self.steps.push(step);
    }

    /// Consume the builder and produce the final ATIF trajectory.
    ///
    /// Pass optional `FinalMetrics` to override the accumulated values.
    /// If `None`, final metrics are derived from observed events.
    #[must_use]
    pub fn finish(self, override_metrics: Option<FinalMetrics>) -> Trajectory {
        let final_metrics = override_metrics.unwrap_or_else(|| FinalMetrics {
            total_prompt_tokens: Some(self.total_input_tokens),
            total_completion_tokens: Some(self.total_output_tokens),
            total_cached_tokens: if self.total_cached_tokens > 0 {
                Some(self.total_cached_tokens)
            } else {
                None
            },
            total_cost_usd: None,
            total_steps: Some(self.steps.len() as u64),
            extra: Some(serde_json::json!({ "num_turns": self.num_turns })),
        });

        Trajectory {
            schema_version: ATIF_SCHEMA_VERSION.to_string(),
            session_id: self.session_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            agent: self.agent,
            steps: self.steps,
            notes: None,
            final_metrics: Some(final_metrics),
            extra: self.completed_at.map(|timestamp| serde_json::json!({"completed_at":timestamp})),
        }
    }

    /// Returns the number of steps collected so far.
    pub fn step_count(&self) -> usize {
        self.steps.len()
    }
}

impl crate::EventEmitter for AtifTrajectoryBuilder {
    fn emit(&mut self, event: &ThreadEvent) {
        self.process_event(event);
    }
}
