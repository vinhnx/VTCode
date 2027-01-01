//! Runtime-owned task identity and item annotation shared by both runners.
use crate::exec::events::{
    CommandActivity, ExecutionContext, InputOrigin, ItemContext, ThreadEvent, ThreadItemDetails,
};
use crate::tools::tool_intent::{ShellActivity, classify_shell_activity};
use std::collections::VecDeque;

mod exec_launch;

use exec_launch::{ExecSessionLaunch, track_exec_launch};

const MAX_EXEC_ID_BYTES: usize = 256;

/// Validate public rationale bounds at the tool boundary, independent of schemas.
pub(crate) fn validate_decision_input(args: serde_json::Value) -> anyhow::Result<crate::exec::events::DecisionItem> {
    use anyhow::{Context, bail};
    crate::tools::output_limits::max_output_tokens(&args)?;
    let args = crate::tools::output_limits::args_without_output_metadata(&args);
    if args.as_object().is_none_or(|o| {
        o.keys()
            .any(|k| !matches!(k.as_str(), "summary" | "rationale" | "alternatives" | "evidence_ids"))
    }) {
        bail!("invalid decision fields");
    }
    let d: crate::exec::events::DecisionItem = serde_json::from_value(args).context("invalid public decision")?;
    if d.summary.trim().is_empty()
        || d.summary.chars().count() > 240
        || d.rationale.trim().is_empty()
        || d.rationale.chars().count() > 1000
        || d.alternatives.len() > 3
        || d.evidence_ids.len() > 8
        || d.alternatives.iter().any(|a| a.chars().count() > 1000)
        || d.evidence_ids.iter().any(|id| id.is_empty() || id.chars().count() > 240)
    {
        bail!("public decision exceeds input bounds");
    }
    Ok(d)
}

/// Validate a `message_user` call at the tool boundary, independent of schemas.
///
/// The wire argument `final` maps to [`UserMessageItem::is_final`]; bounds are
/// the shared `MESSAGE_USER_MAX_TEXT_CHARS` the schema advertises.
///
/// [`UserMessageItem::is_final`]: crate::exec::events::UserMessageItem::is_final
pub(crate) fn validate_message_user_input(
    args: serde_json::Value,
) -> anyhow::Result<crate::exec::events::UserMessageItem> {
    use anyhow::{Context, bail};
    use vtcode_utility_tool_specs::MESSAGE_USER_MAX_TEXT_CHARS;

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct MessageUserArgs {
        text: String,
        #[serde(default, rename = "final")]
        is_final: bool,
    }

    crate::tools::output_limits::max_output_tokens(&args)?;
    let args = crate::tools::output_limits::args_without_output_metadata(&args);
    let parsed: MessageUserArgs = serde_json::from_value(args).context("invalid message_user arguments")?;
    if parsed.text.trim().is_empty() {
        bail!("message_user text must not be empty");
    }
    if parsed.text.chars().count() > MESSAGE_USER_MAX_TEXT_CHARS {
        bail!("message_user text exceeds {MESSAGE_USER_MAX_TEXT_CHARS} characters");
    }
    Ok(crate::exec::events::UserMessageItem { text: parsed.text, is_final: parsed.is_final })
}

/// Item id of the `user_message` derived from a `message_user` invocation item.
pub fn user_message_item_id(invocation_item_id: &str) -> String {
    format!("{invocation_item_id}:user_message")
}

/// Parse one raw checklist item into snapshot state.
///
/// Mirrors `compact_task_tree_view_from_items` filtering: items without a
/// non-empty description/text are skipped, unparseable statuses are skipped,
/// and a missing status defaults to pending. Index paths accept dotted
/// `index_path` values and numeric `index` values, falling back to the
/// 1-based position so every row keeps a stable identity.
fn tracker_item_state(
    item: &serde_json::Value,
    position: usize,
) -> Option<crate::exec::events::tracker::TrackerItemState> {
    use crate::exec::events::tracker::{TrackerItemState, TrackerItemStatus};
    use std::str::FromStr;

    let index_path = item
        .get("index_path")
        .and_then(serde_json::Value::as_str)
        .filter(|path| !path.trim().is_empty())
        .map(str::to_string)
        .or_else(|| {
            item.get("index")
                .and_then(serde_json::Value::as_u64)
                .map(|index| index.to_string())
        })
        .unwrap_or_else(|| (position + 1).to_string());
    let status = match item.get("status").and_then(serde_json::Value::as_str) {
        Some(raw) => TrackerItemStatus::from_str(raw).ok()?,
        None => TrackerItemStatus::Pending,
    };
    let description = item
        .get("description")
        .and_then(serde_json::Value::as_str)
        .or_else(|| item.get("text").and_then(serde_json::Value::as_str))
        .filter(|description| !description.trim().is_empty())?;
    let short = crate::tools::handlers::task_tracking::short_task_description(description);
    let description = if short.trim().is_empty() {
        description.trim().to_string()
    } else {
        short
    };
    Some(TrackerItemState { index_path, description, status })
}

/// Resolve snapshot progress counts.
///
/// Explicit `completed`/`total` win; otherwise counts derive from the parsed
/// items. Returns `None` when neither source can describe progress, mirroring
/// the CLI progress-line contract.
fn tracker_snapshot_counts(
    checklist: &serde_json::Map<String, serde_json::Value>,
    items: &[crate::exec::events::tracker::TrackerItemState],
) -> Option<(usize, usize)> {
    use crate::exec::events::tracker::TrackerItemStatus;

    if let (Some(completed), Some(total)) = (
        checklist.get("completed").and_then(serde_json::Value::as_u64),
        checklist.get("total").and_then(serde_json::Value::as_u64),
    ) {
        return Some((usize::try_from(completed).unwrap_or(usize::MAX), usize::try_from(total).unwrap_or(usize::MAX)));
    }
    if items.is_empty() {
        return None;
    }
    let completed = items.iter().filter(|item| item.status == TrackerItemStatus::Completed).count();
    Some((completed, items.len()))
}

#[cfg(test)]
mod tests;

/// Convert a successful `record_decision` or `message_user` call into its
/// canonical structured item (`Decision` or `UserMessage`).
///
/// The executor only validates; the canonical item is derived from the
/// completed invocation so every runner emits it the same way, with the
/// invocation's context and a stable `{invocation}:{kind}` id.
pub fn structured_item_completed_event(event: &ThreadEvent) -> Option<ThreadEvent> {
    let ThreadEvent::ItemCompleted(e) = event else {
        return None;
    };
    let ThreadItemDetails::ToolInvocation(t) = &e.item.details else {
        return None;
    };
    if t.status != crate::exec::events::ToolCallStatus::Completed
        || t.outcome != Some(crate::exec::events::ToolOutcome::Success)
    {
        return None;
    }
    let (id, details) = match t.tool_name.as_str() {
        crate::config::constants::tools::RECORD_DECISION => (
            format!("{}:decision", e.item.id),
            ThreadItemDetails::Decision(Box::new(validate_decision_input(t.arguments.clone()?).ok()?)),
        ),
        crate::config::constants::tools::MESSAGE_USER => (
            user_message_item_id(&e.item.id),
            ThreadItemDetails::UserMessage(Box::new(validate_message_user_input(t.arguments.clone()?).ok()?)),
        ),
        _ => return None,
    };
    Some(ThreadEvent::ItemCompleted(crate::exec::events::ItemCompletedEvent {
        item: crate::exec::events::ThreadItem { id, context: e.item.context.clone(), details },
    }))
}

#[derive(Default)]
pub struct ExecutionContextTracker {
    current: Option<ExecutionContext>,
    /// Verifier launches: authoritative exec results are folded back onto the
    /// original verification card. Deliberately verification-only — broadening
    /// this list would make `record_exec_session_output` emit extra rows for
    /// every command.
    exec_launches: VecDeque<ExecSessionLaunch>,
    /// Every command launch, used only by detached observation. Keeps live
    /// progress and terminal notices on the original card regardless of the
    /// command's activity class, without changing the result-event fan-out.
    detached_launches: VecDeque<ExecSessionLaunch>,
    lifecycle: crate::exec::events::LifecycleGuard,
}

impl ExecutionContextTracker {
    /// Admit an event through the turn/item lifecycle guard before
    /// annotation and fan-out. Every emitter funnel that owns a tracker calls
    /// this once per event so the rules are enforced in one place, and emits
    /// [`Admission::into_events`](crate::exec::events::Admission::into_events)
    /// plus a diagnostic per violation (see
    /// [`Violation::event`](crate::exec::events::Violation::event)).
    pub fn admit_lifecycle(&mut self, event: ThreadEvent) -> crate::exec::events::Admission {
        self.lifecycle.admit(event)
    }

    /// Preserve native delegation metadata before tool-output compaction.
    ///
    /// Status-shaped outputs (`entry` or a bare status entry) yield one event;
    /// a `send_input` result yields one event per delivered target, keyed by
    /// child so a broadcast keeps every child's status.
    pub fn delegation_status_events(
        &self,
        call_item_id: &str,
        tool_name: &str,
        output: &serde_json::Value,
    ) -> Vec<ThreadEvent> {
        if !crate::subagents::is_subagent_tool(tool_name) {
            return Vec::new();
        }
        let Some(current) = self.current.as_ref() else {
            return Vec::new();
        };
        if let Ok(result) = serde_json::from_value::<crate::subagents::SendInputResult>(output.clone()) {
            return result
                .results
                .into_iter()
                .filter(|target| target.error.is_none())
                .filter_map(|target| {
                    let session_id = target.session_id?;
                    let status = target.status?;
                    let label = target.display_label.unwrap_or_else(|| target.id.clone());
                    let delivery = target.delivery.map_or("delivered", |delivery| delivery.as_str());
                    delegation_event(
                        current,
                        format!("{call_item_id}:delegated-agent:{}", target.id),
                        DelegationFields {
                            message: format!("Messaged {label} ({delivery})"),
                            task_id: target.id,
                            session_id,
                            parent_thread_id: current.actor_id.clone(),
                            status: status.as_str(),
                            timestamp: chrono::Utc::now().to_rfc3339(),
                        },
                    )
                })
                .collect();
        }
        let value = output.get("entry").unwrap_or(output);
        let Ok(entry) = serde_json::from_value::<crate::subagents::SubagentStatusEntry>(value.clone()) else {
            return Vec::new();
        };
        if entry.parent_thread_id != current.actor_id {
            return Vec::new();
        }
        delegation_event(
            current,
            format!("{call_item_id}:delegated-agent"),
            DelegationFields {
                message: format!("Delegated {}: {}", entry.display_label, entry.description),
                task_id: entry.id,
                session_id: entry.session_id,
                parent_thread_id: entry.parent_thread_id,
                status: entry.status.as_str(),
                timestamp: entry.updated_at.to_rfc3339(),
            },
        )
        .into_iter()
        .collect()
    }

    /// Preserve peer-messaging sends as harness status before tool-output compaction.
    ///
    /// Mirrors [`Self::delegation_status_events`]: a successful `ask_session` or
    /// `answer_session` call fans out a `SessionMessageSent` event carrying the
    /// peer session and the mailbox message id as `correlation_id`, so the
    /// later `SessionMessageReceived` drain event can be linked to this send.
    pub(crate) fn session_message_event(
        &self,
        call_item_id: &str,
        tool_name: &str,
        output: &serde_json::Value,
    ) -> Option<ThreadEvent> {
        use crate::config::constants::tools;
        use crate::exec::events::{HarnessEventItem, HarnessEventKind, ItemCompletedEvent, ThreadItem};
        if !matches!(tool_name, tools::ASK_SESSION | tools::ANSWER_SESSION) {
            return None;
        }
        let current = self.current.as_ref()?;
        let message_id = output.get("message_id")?.as_str()?;
        let to_session = output.get("to_session")?.as_str()?;
        if message_id.is_empty() || to_session.is_empty() || to_session.len() > MAX_EXEC_ID_BYTES {
            return None;
        }
        let item: HarnessEventItem = serde_json::from_value(serde_json::json!({
            "event": HarnessEventKind::SessionMessageSent,
            "message": format!("Message to session {to_session}"),
            "task_id": current.task_id,
            "session_id": to_session,
            "correlation_id": message_id,
        }))
        .ok()?;
        Some(ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem {
                id: format!("{call_item_id}:session-message"),
                context: Some(Box::new(ItemContext {
                    task_id: current.task_id.clone(),
                    turn_id: current.turn_id.clone(),
                    actor_id: current.actor_id.clone(),
                    parent_actor_id: None,
                    timestamp: chrono::Utc::now().to_rfc3339(),
                    activity: None,
                })),
                details: ThreadItemDetails::Harness(Box::new(item)),
            },
        }))
    }

    /// Publish a typed checklist snapshot after a `task_tracker` mutation.
    ///
    /// Mirrors [`Self::delegation_status_events`]: parses the structured tool
    /// output (still a [`serde_json::Value`] here, before output compaction
    /// renders it into display text) into a [`ThreadEvent::TrackerUpdated`]
    /// snapshot so archive consumers replay typed state instead
    /// of re-parsing rendered output. Returns `None` for other tools,
    /// missing checklists, and checklists with neither renderable items nor
    /// explicit counts.
    pub fn tracker_status_event(&self, tool_name: &str, output: &serde_json::Value) -> Option<ThreadEvent> {
        use crate::config::constants::tools;
        use crate::exec::events::tracker::TrackerSnapshot;

        if tool_name != tools::TASK_TRACKER {
            return None;
        }
        let checklist = output.get("checklist")?.as_object()?;
        let mut items = Vec::new();
        if let Some(raw_items) = checklist.get("items").and_then(serde_json::Value::as_array) {
            for (position, item) in raw_items.iter().enumerate() {
                if let Some(state) = tracker_item_state(item, position) {
                    items.push(state);
                }
            }
        }
        let (completed, total) = tracker_snapshot_counts(checklist, &items)?;
        let title = checklist
            .get("title")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        Some(ThreadEvent::TrackerUpdated(Box::new(TrackerSnapshot { title, completed, total, items })))
    }

    /// A new idle user request starts a task; other origins retain its root goal.
    pub fn begin(&mut self, actor: &str, turn: &str, input: &str, origin: InputOrigin) -> ExecutionContext {
        let previous = self.current.as_ref().filter(|_| origin != InputOrigin::User);
        let context = ExecutionContext {
            task_id: previous.map_or_else(|| format!("task-{}", uuid::Uuid::new_v4()), |c| c.task_id.clone()),
            turn_id: turn.to_owned(),
            actor_id: actor.to_owned(),
            parent_actor_id: None,
            origin,
            timestamp: chrono::Utc::now().to_rfc3339(),
            goal: previous.and_then(|c| c.goal.clone()).or_else(|| Some(input.to_owned())),
        };
        self.current = Some(context.clone());
        context
    }

    /// Annotate before persistence and exporter fanout so all consumers agree.
    pub fn annotate(&mut self, event: &mut ThreadEvent) {
        let now = chrono::Utc::now().to_rfc3339();
        match event {
            ThreadEvent::TurnStarted(e) => {
                if let Some(context) = e.context.as_deref() {
                    self.current = Some(context.clone());
                } else {
                    e.context = self.current.clone().map(Box::new);
                }
            }
            ThreadEvent::TurnCompleted(e) => {
                e.completed_at.get_or_insert_with(|| Box::new(now));
            }
            ThreadEvent::TurnFailed(e) => {
                e.completed_at.get_or_insert_with(|| Box::new(now));
            }
            ThreadEvent::ThreadCompleted(e) => {
                e.completed_at.get_or_insert(now);
            }
            ThreadEvent::TurnBlocked(e) => {
                e.completed_at.get_or_insert(now);
            }
            ThreadEvent::ItemStarted(e) => self.annotate_item(&mut e.item, now),
            ThreadEvent::ItemUpdated(e) => self.annotate_item(&mut e.item, now),
            ThreadEvent::ItemCompleted(e) => self.annotate_item(&mut e.item, now),
            _ => {}
        }
    }

    fn annotate_item(&mut self, item: &mut crate::exec::events::ThreadItem, timestamp: String) {
        let Some(c) = &self.current else {
            return;
        };
        let activity = match &item.details {
            ThreadItemDetails::ToolInvocation(t) => t
                .arguments
                .as_ref()
                .filter(|_| crate::tools::tool_intent::is_command_session_tool(&t.tool_name))
                .map(|args| classify_shell_activity(&t.tool_name, args)),
            ThreadItemDetails::CommandExecution(t) => {
                Some(classify_shell_activity("exec_command", &serde_json::json!({"cmd": t.command})))
            }
            _ => None,
        }
        .map(|a| match a {
            ShellActivity::Inspection => CommandActivity::Inspection,
            ShellActivity::Verification => CommandActivity::Verification,
            ShellActivity::Mutation => CommandActivity::Mutation,
        });
        item.context.get_or_insert_with(|| {
            Box::new(ItemContext {
                task_id: c.task_id.clone(),
                turn_id: c.turn_id.clone(),
                actor_id: c.actor_id.clone(),
                parent_actor_id: c.parent_actor_id.clone(),
                timestamp,
                activity,
            })
        });
        let ThreadItemDetails::ToolInvocation(invocation) = &item.details else {
            return;
        };
        let Some(args) = invocation.arguments.as_ref() else {
            return;
        };
        let Some(context) = item.context.as_ref() else { return };
        let forget_launch = |launches: &mut VecDeque<ExecSessionLaunch>| {
            launches.retain(|launch| {
                launch.call_item_id != item.id
                    || launch.context.task_id != context.task_id
                    || launch.context.actor_id != context.actor_id
            });
        };
        if invocation.status == crate::exec::events::ToolCallStatus::Failed {
            forget_launch(&mut self.exec_launches);
            forget_launch(&mut self.detached_launches);
            return;
        }
        let ids_within_bounds = item.id.len() <= MAX_EXEC_ID_BYTES
            && !invocation.tool_call_id.as_ref().is_some_and(|id| id.len() > MAX_EXEC_ID_BYTES)
            && [
                &context.task_id,
                &context.turn_id,
                &context.actor_id,
                &context.timestamp,
            ]
            .into_iter()
            .all(|id| id.len() <= MAX_EXEC_ID_BYTES)
            && !context.parent_actor_id.as_ref().is_some_and(|id| id.len() > MAX_EXEC_ID_BYTES);
        if !ids_within_bounds || !crate::tools::tool_intent::is_command_run_tool_call(&invocation.tool_name, args) {
            return;
        }
        // Detached observation follows every yielded command, whatever its
        // activity class; verifier result folding stays verification-only.
        track_exec_launch(&mut self.detached_launches, item.id.clone(), invocation.tool_call_id.clone(), context);
        if context.activity == Some(CommandActivity::Verification) {
            track_exec_launch(&mut self.exec_launches, item.id.clone(), invocation.tool_call_id.clone(), context);
        }
    }

    /// Link authoritative exec results to their original verifier invocation.
    /// Session identities, never repeated command text, own this association.
    pub fn exec_session_output_event(
        &mut self,
        call_item_id: &str,
        tool_name: &str,
        args: &serde_json::Value,
        output: &serde_json::Value,
    ) -> Option<ThreadEvent> {
        crate::tools::tool_intent::canonical_command_session_tool_name(tool_name)?;
        let current = self.current.as_ref()?;
        let is_launch = crate::tools::tool_intent::is_command_run_tool_call(tool_name, args);
        let response_session = crate::tools::command_args::session_id_text(output);
        let requested_session = crate::tools::command_args::session_id_text(args);
        if response_session.is_some_and(|id| id.len() > MAX_EXEC_ID_BYTES)
            || (!is_launch && response_session.is_some() && response_session != requested_session)
        {
            return None;
        }
        let code = |key: &str| {
            output
                .get(key)
                .and_then(serde_json::Value::as_i64)
                .and_then(|code| i32::try_from(code).ok())
        };
        let exit_code = code("exit_code");
        if exit_code.is_none()
            && output.get("success").and_then(serde_json::Value::as_bool) == Some(true)
            && crate::tools::tool_intent::command_session_action_is(args, "close")
        {
            return self.closed_session_event(requested_session?, code("process_exit_code"));
        }
        if is_launch {
            // Link the live session for detached observation in every activity
            // class. This emits no event, so non-verification commands do not
            // gain a duplicate `record_exec_session_output` row.
            let launch_position = self.detached_launches.iter().position(|launch| {
                launch.context.actor_id == current.actor_id
                    && launch.context.task_id == current.task_id
                    && launch.call_item_id == call_item_id
            });
            if let Some(position) = launch_position {
                if exit_code.is_some() || response_session.is_none() {
                    self.detached_launches.remove(position);
                } else {
                    self.detached_launches[position].session_id = response_session.map(str::to_owned);
                }
            }
        }
        let verifier_position = self.exec_launches.iter().position(|launch| {
            launch.context.actor_id == current.actor_id
                && if is_launch {
                    launch.context.task_id == current.task_id && launch.call_item_id == call_item_id
                } else {
                    requested_session.is_some() && launch.session_id.as_deref() == requested_session
                }
        });
        if exit_code == Some(0)
            && (output.get("success").and_then(serde_json::Value::as_bool) == Some(false)
                || output.get("error").is_some_and(|error| !error.is_null()))
        {
            return None;
        }
        if is_launch {
            let position = verifier_position?;
            if exit_code.is_some() || response_session.is_none() {
                self.exec_launches.remove(position);
                return None;
            }
            self.exec_launches.get_mut(position)?.session_id = response_session.map(str::to_owned);
        } else if verifier_position.is_none() && exit_code.is_none() {
            // Live progress for ordinary commands belongs to the detached
            // watcher; mapping it here would duplicate the same item update.
            return None;
        }
        let payload = super::tool_output_payload_from_value(output);
        if let Some(position) = verifier_position {
            if exit_code.is_some()
                && let Some(verifier) = self.exec_launches.get(position)
                && let Some(detached) = self.detached_launches.iter_mut().find(|launch| launch.is_same_call(verifier))
            {
                // This result ends the item that both lists follow.
                detached.running_output = None;
            }
            return Self::exec_session_completion_event(
                &mut self.exec_launches,
                position,
                exit_code,
                payload.spool_path.as_deref(),
                payload.aggregated_output,
            );
        }
        // An ordinary command never enters the verification-only result index.
        // Its `write_stdin` terminal result must still close the original card:
        // otherwise the detached notice is suppressed as an already-observed
        // duplicate and the card keeps reporting "running" forever.
        let requested_session = requested_session?;
        let detached_position = self.detached_launches.iter().position(|launch| {
            launch.context.actor_id == current.actor_id && launch.session_id.as_deref() == Some(requested_session)
        })?;
        Self::exec_session_completion_event(
            &mut self.detached_launches,
            detached_position,
            exit_code,
            payload.spool_path.as_deref(),
            payload.aggregated_output,
        )
    }

    /// End what still reports a closed session as running. Closing removes the
    /// session together with the watcher that would have done so. A command
    /// that was closed before it ended by itself did not complete.
    fn closed_session_event(&mut self, session_id: &str, process_exit_code: Option<i32>) -> Option<ThreadEvent> {
        let actor_id = self.current.as_ref()?.actor_id.clone();
        let is_closed = |launch: &ExecSessionLaunch| {
            launch.context.actor_id == actor_id && launch.session_id.as_deref() == Some(session_id)
        };
        let verifier = self.exec_launches.iter().position(is_closed);
        let verifier = verifier.and_then(|position| self.exec_launches.remove(position));
        // A launch that left this list was already reported as ended.
        let position = self.detached_launches.iter().position(is_closed)?;
        let launch = self.detached_launches.remove(position)?;
        let output = launch
            .running_output
            .clone()
            .or_else(|| verifier.and_then(|verifier| verifier.running_output))?;
        let status = match process_exit_code {
            Some(0) => crate::exec::events::ToolCallStatus::Completed,
            _ => crate::exec::events::ToolCallStatus::Failed,
        };
        Some(launch.output_event(status, process_exit_code, None, output))
    }

    /// Emit a live non-delta progress snapshot on `{call_item_id}:exec-session-output`
    /// for a detached/background session that is still running.
    pub fn detached_exec_progress_event(&mut self, session_id: &str, output: String) -> Option<ThreadEvent> {
        if session_id.is_empty() || session_id.len() > MAX_EXEC_ID_BYTES {
            return None;
        }
        let current = self.current.as_ref()?;
        let position = self.detached_launches.iter().position(|launch| {
            launch.context.actor_id == current.actor_id && launch.session_id.as_deref() == Some(session_id)
        })?;
        Self::exec_session_completion_event(&mut self.detached_launches, position, None, None, output)
    }

    /// Resolve raw subprocess completion facts through the same launch mapping.
    pub fn background_exec_output_event(&mut self, event: &mut ThreadEvent) -> Option<ThreadEvent> {
        self.background_exec_output_event_with_output(event, None, None)
    }

    /// Resolve raw subprocess completion facts through the same launch mapping,
    /// preferring captured command output and spool metadata when available.
    pub fn background_exec_output_event_with_output(
        &mut self,
        event: &mut ThreadEvent,
        output_override: Option<&str>,
        spool_path: Option<&str>,
    ) -> Option<ThreadEvent> {
        let ThreadEvent::ItemCompleted(completed) = event else {
            return None;
        };
        let ThreadItemDetails::Harness(harness) = &completed.item.details else {
            return None;
        };
        if harness.event != crate::exec::events::HarnessEventKind::BackgroundSubprocessCompleted {
            return None;
        }
        let session_id = harness.exec_session_id.as_deref()?;
        // Raw exec completions carry this exact runtime-owned identity. Managed
        // subagents use their own task/session identities and cannot alias it.
        if harness.task_id.as_deref() != Some(format!("exec:{session_id}").as_str())
            || harness.session_id.as_deref() != Some(session_id)
        {
            return None;
        }
        let current = self.current.as_ref()?;
        let position = self.detached_launches.iter().position(|launch| {
            launch.context.actor_id == current.actor_id && launch.session_id.as_deref() == Some(session_id)
        })?;
        let rendered_output = output_override
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| harness.message.clone().unwrap_or_default());
        let output = Self::exec_session_completion_event(
            &mut self.detached_launches,
            position,
            harness.exit_code,
            spool_path,
            rendered_output,
        )?;
        if let ThreadEvent::ItemCompleted(crate::exec::events::ItemCompletedEvent { item })
        | ThreadEvent::ItemUpdated(crate::exec::events::ItemUpdatedEvent { item }) = &output
        {
            completed.item.context = item.context.clone();
        }
        Some(output)
    }

    fn exec_session_completion_event(
        launches: &mut VecDeque<ExecSessionLaunch>,
        position: usize,
        exit_code: Option<i32>,
        spool_path: Option<&str>,
        output: String,
    ) -> Option<ThreadEvent> {
        let launch = launches.get_mut(position)?;
        let status = match exit_code {
            Some(0) => crate::exec::events::ToolCallStatus::Completed,
            Some(_) => crate::exec::events::ToolCallStatus::Failed,
            None => crate::exec::events::ToolCallStatus::InProgress,
        };
        launch.running_output = exit_code.is_none().then(|| output.clone());
        let event = launch.output_event(status, exit_code, spool_path, output);
        if exit_code.is_some() {
            launches.remove(position);
            return Some(event);
        }
        // Still running: a progress snapshot is `item.updated`. Emitting
        // `item.completed` with `in_progress` status repeated "completed" for
        // the same item on every poll (up to 6 per item in one session).
        match event {
            ThreadEvent::ItemCompleted(completed) => {
                Some(ThreadEvent::ItemUpdated(crate::exec::events::ItemUpdatedEvent { item: completed.item }))
            }
            other => Some(other),
        }
    }
}

struct DelegationFields {
    message: String,
    task_id: String,
    session_id: String,
    parent_thread_id: String,
    status: &'static str,
    timestamp: String,
}

/// Build one `DelegatedAgentStatus` harness item attributed to the child.
fn delegation_event(current: &ExecutionContext, item_id: String, fields: DelegationFields) -> Option<ThreadEvent> {
    use crate::exec::events::{HarnessEventItem, HarnessEventKind, ItemCompletedEvent, ThreadItem};
    if fields.session_id.is_empty() || fields.session_id.len() > MAX_EXEC_ID_BYTES {
        return None;
    }
    let item: HarnessEventItem = serde_json::from_value(serde_json::json!({
        "event": HarnessEventKind::DelegatedAgentStatus,
        "message": fields.message,
        "task_id": fields.task_id,
        "session_id": fields.session_id,
        "status": fields.status,
    }))
    .ok()?;
    Some(ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            id: item_id,
            context: Some(Box::new(ItemContext {
                task_id: current.task_id.clone(),
                turn_id: current.turn_id.clone(),
                actor_id: fields.session_id,
                parent_actor_id: Some(fields.parent_thread_id),
                timestamp: fields.timestamp,
                activity: None,
            })),
            details: ThreadItemDetails::Harness(Box::new(item)),
        },
    }))
}
