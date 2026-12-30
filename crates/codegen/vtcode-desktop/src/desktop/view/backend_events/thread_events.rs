//! Thread-event projection: notification matching and turn/matrix updates.

use super::*;
use crate::desktop::transcript::LiveTurn;

impl DesktopView {
    fn push_turn_notice(&mut self, mut item: TranscriptItem, turn_id: Option<&str>) {
        item.turn_id = turn_id.map(|id| id.to_owned().into());
        self.transcript.push(item);
    }

    /// Returns whether the displayed flag actually changed. The event drain
    /// uses this to avoid invalidating the window for a duplicate tick.
    pub(super) fn handle_ui_progress(&mut self, progress: Value, cx: &mut Context<Self>) -> bool {
        if !progress
            .get(keys::SESSION_ID)
            .and_then(Value::as_str)
            .is_some_and(|session_id| self.selected_session_id.as_deref() == Some(session_id))
        {
            return false;
        }
        let active = progress.get(keys::ACTIVE).and_then(Value::as_bool).unwrap_or(false);
        if self.ui_progress_active == active {
            return false;
        }
        self.ui_progress_active = active;
        cx.notify();
        true
    }

    pub(super) fn handle_turn_status(&mut self, status: Value) {
        if !status.get(keys::SESSION_ID).and_then(Value::as_str).is_some_and(|session_id| {
            self.notification_matches(session_id, status.get(keys::TURN_ID).and_then(Value::as_str))
        }) {
            return;
        }
        if status.get(keys::SETTLED).and_then(Value::as_bool) == Some(true) {
            self.finish_submission_without_turn(&status);
            return;
        }
        if let Some(label) = status.get(keys::STATUS).and_then(Value::as_str) {
            self.status = if label.eq_ignore_ascii_case(tool_status::RUNNING) {
                rust_i18n::t!("app.service.running").to_string()
            } else if label.eq_ignore_ascii_case(tool_status::FAILED)
                && status.get(keys::RESTARTED).and_then(Value::as_bool).unwrap_or(false)
            {
                rust_i18n::t!("app.service.turn_recovered").to_string()
            } else {
                label.to_string()
            };
            // A queued batch is dispatched by the service without a
            // `TURN_SUBMIT` ack, so without this the client never learns the
            // new turn id and cannot steer or stop a hung turn. The terminal
            // `TurnCompleted` projection already cleared the old id, and
            // `notification_matches` rejects a stale id, so this is safe.
            if label.eq_ignore_ascii_case(tool_status::RUNNING)
                && let Some(turn_id) = status.get(keys::TURN_ID).and_then(Value::as_str)
            {
                self.running = true;
                self.turn_lifecycle.active_turn_id = Some(turn_id.to_owned());
            }
            // A terminal turn end releases a stranded edit lock: the
            // runloop left the approval wait (stop, error) without a
            // re-show. Blocked turns still hold the wait, and a
            // recovered turn may still re-show, so both keep the lock.
            let terminal = label.eq_ignore_ascii_case(tool_status::COMPLETED)
                || (label.eq_ignore_ascii_case(tool_status::FAILED)
                    && !status.get(keys::RESTARTED).and_then(Value::as_bool).unwrap_or(false));
            let turn_matches = status.get(keys::TURN_ID).and_then(Value::as_str).is_some_and(|turn_id| {
                self.interaction_panel
                    .interaction
                    .as_ref()
                    .is_some_and(|interaction| interaction.turn_id == turn_id)
            });
            if terminal && self.interaction_panel.interaction_edit_pending && turn_matches {
                self.clear_pending_interaction();
            }
            // A turn normally ends with an event of its own, before this
            // status. The service cannot send one for a runtime that it had to
            // abort or that exited, so the status is all that ends the turn.
            let active = self.turn_lifecycle.active_turn_id.as_deref();
            if label.eq_ignore_ascii_case(tool_status::FAILED)
                && active.is_some()
                && active == status.get(keys::TURN_ID).and_then(Value::as_str)
            {
                self.turn_lifecycle.finished_turn_id = active.map(str::to_owned);
                self.end_live_turn();
                self.submissions.clear_sent();
                self.prune_attachment_thumbnails();
                self.running = false;
                self.ui_progress_active = false;
                self.turn_lifecycle.active_turn_started_at = None;
            }
        }
    }

    /// End a submission, such as a slash command, that started no turn, and
    /// show what it printed.
    fn finish_submission_without_turn(&mut self, status: &Value) {
        let flag = |key: &str| status.get(key).and_then(Value::as_bool) == Some(true);
        // The acknowledgement may arrive before or after this status.
        self.submissions.accept_pending();
        if flag(keys::RESTORE_DRAFT)
            && let Some(draft) = self.submissions.accepted_submission.take()
        {
            self.transcript.remove(&draft.echo_id);
            self.submissions.retain_refused(draft);
        }
        self.submissions.clear_sent();
        self.prune_attachment_thumbnails();
        self.running = false;
        self.ui_progress_active = false;
        self.turn_lifecycle.finished_turn_id = status.get(keys::TURN_ID).and_then(Value::as_str).map(str::to_owned);
        self.end_live_turn();
        self.turn_lifecycle.active_turn_started_at = None;
        self.turn_lifecycle.cancel_requested = false;
        self.turn_lifecycle.cancel_request_sent = false;
        self.status = rust_i18n::t!("app.service.completed_status").to_string();
        let output = status.get(keys::OUTPUT).and_then(Value::as_str).unwrap_or_default();
        if !output.is_empty() {
            self.transcript.push(TranscriptItem::notice(
                format!("event-{}", uuid_like_id()),
                "Command output".into(),
                output.to_owned(),
                if flag(keys::WARNING) {
                    NoticeSeverity::Warning
                } else {
                    NoticeSeverity::Info
                },
            ));
        }
    }

    pub(super) fn notification_matches(&self, session_id: &str, turn_id: Option<&str>) -> bool {
        if self.selected_session_id.as_deref() != Some(session_id) {
            return false;
        }
        if let Some(turn_id) = turn_id {
            if self
                .turn_lifecycle
                .active_turn_id
                .as_deref()
                .is_some_and(|active| active != turn_id)
            {
                return false;
            }
            if self.running && self.turn_lifecycle.finished_turn_id.as_deref() == Some(turn_id) {
                return false;
            }
        }
        true
    }

    pub(in super::super) fn handle_thread_event(&mut self, notification: ThreadEventNotification) {
        use vtcode_exec_events::ThreadEvent;
        let terminal_turn_id = matches!(
            notification.event.event(),
            ThreadEvent::TurnCompleted(_) | ThreadEvent::TurnFailed(_) | ThreadEvent::TurnBlocked(_)
        )
        .then(|| notification.turn_id.clone())
        .flatten();
        // Transcript mutations clear the pending row; lifecycle events leave it untouched.
        let produced_content = matches!(
            notification.event.event(),
            ThreadEvent::PlanDelta(_)
                | ThreadEvent::ItemStarted(_)
                | ThreadEvent::ItemUpdated(_)
                | ThreadEvent::ItemCompleted(_)
                | ThreadEvent::Error(_)
                | ThreadEvent::ThreadCompactBoundary(_)
                | ThreadEvent::ContextReset(_)
                | ThreadEvent::AppSandboxDenied(_)
        );
        match notification.event.event() {
            ThreadEvent::TurnStarted(event) => {
                let recorded_turn_id = event.context.as_deref().map(|context| context.turn_id.clone());
                // A turn whose end was never reported still hides its edits.
                if self.turn_lifecycle.recorded_turn_id != recorded_turn_id {
                    let ended = LiveTurn::new(None, self.turn_lifecycle.recorded_turn_id.as_deref());
                    self.transcript.end_request_turn(&ended);
                    self.transcript.settle_unanswered_turn(&ended);
                }
                self.transcript.begin_request_turn(event.context.as_deref().map(|context| {
                    let from_user = context.origin == vtcode_exec_events::InputOrigin::User;
                    (context.turn_id.as_str(), from_user)
                }));
                self.submissions.clear_sent();
                self.prune_attachment_thumbnails();
                self.running = true;
                self.turn_content_seen = false;
                self.turn_lifecycle.stop_notice = None;
                self.turn_lifecycle.active_turn_id = notification.turn_id;
                self.turn_lifecycle.recorded_turn_id = recorded_turn_id;
                self.turn_lifecycle.active_turn_started_at = Some(self.event_time());
                self.set_selected_session_completed(false);
                // The turn starts in the model phase; the shimmer mirrors the
                // CLI "Waiting for model" label until the first tool call.
                self.status = rust_i18n::t!("app.activity.model").to_string();
            }
            ThreadEvent::TurnCompleted(event) => {
                let turn = LiveTurn::new(
                    notification.turn_id.as_deref(),
                    self.turn_lifecycle.recorded_turn_id.take().as_deref(),
                );
                let preferred = event.final_response_item_id.as_deref().map(String::as_str);
                let resolved_final = self.transcript.resolve_turn_final(turn.clone(), preferred);
                if let Some(final_id) = resolved_final.as_deref() {
                    self.transcript.complete_turn_group(turn.clone(), final_id);
                }
                self.transcript.end_request_turn(&turn);
                self.transcript.settle_unanswered_turn(&turn);
                self.transcript.combine_request_cards(&LiveTurn::default(), false);
                let ended_at = self.event_time();
                let elapsed = self.turn_lifecycle.active_turn_started_at.take().map(|started| {
                    humanize_elapsed(ended_at.saturating_duration_since(started).as_secs().cast_signed())
                });
                if let (Some(turn_id), Some(final_id), Some(timestamp)) =
                    (notification.turn_id.as_deref(), resolved_final.as_deref(), &event.completed_at)
                    && let Ok(timestamp) = chrono::DateTime::parse_from_rfc3339(timestamp)
                {
                    let local_time = timestamp.with_timezone(&chrono::Local).format("%H:%M").to_string();
                    self.transcript
                        .set_completion_time(turn_id, final_id, local_time.into(), elapsed.map(Into::into));
                }
                self.submissions.clear_sent();
                self.prune_attachment_thumbnails();
                self.running = false;
                self.turn_lifecycle.active_turn_id = None;
                self.turn_lifecycle.cancel_requested = false;
                self.turn_lifecycle.cancel_request_sent = false;
                self.status = rust_i18n::t!("app.service.completed_status").to_string();
                self.last_usage = Some(event.usage.clone());
                self.set_selected_session_completed(true);
            }
            ThreadEvent::TurnFailed(event) => {
                self.finish_unverified_turn(&event.message, notification.turn_id.as_deref());
            }
            ThreadEvent::TurnBlocked(event) => {
                self.finish_unverified_turn(&event.message, notification.turn_id.as_deref());
            }
            ThreadEvent::PlanDelta(delta) => {
                if self
                    .transcript
                    .accepts_item_turn(&delta.item_id, notification.turn_id.as_deref())
                {
                    self.transcript.append_text(
                        delta.item_id.clone(),
                        TranscriptRole::Assistant.as_str(),
                        rust_i18n::t!(i18n::TRANSCRIPT_PLAN_TITLE).to_string().into(),
                        &delta.delta,
                    );
                    self.note_plan_row(&delta.item_id);
                    if let Some(turn_id) = notification.turn_id.as_deref() {
                        self.transcript.set_item_turn(&delta.item_id, turn_id);
                    }
                    self.transcript.set_item_canonical_turn(&delta.item_id, &delta.turn_id);
                } else {
                    // Conflicting turn identity: the stale update is dropped.
                }
            }
            ThreadEvent::ItemStarted(event) => {
                let row_id = self.runtime_output_row_id(&event.item);
                let accepted = self.accepts_runtime_item_turn(&event.item, &row_id, notification.turn_id.as_deref());
                self.update_runtime_item_for_turn(&event.item, notification.turn_id.as_deref());
                if accepted && matches!(event.item.details, vtcode_exec_events::ThreadItemDetails::ToolOutput(_)) {
                    self.mark_runtime_output_truncated(&row_id, &event.item.id, false);
                }
                // The turn activity shimmer names what the turn is doing
                // right now (thinking, running a command or tool, searching,
                // editing) instead of a flat "Running"; each started item
                // replaces the previous label until the turn ends. While an
                // interaction is pending the turn is parked on the user's
                // decision, so "Awaiting decision" (or "Editing plan") stays
                // up instead of being replaced by sibling item activity.
                if self.running
                    && self.interaction_panel.interaction.is_none()
                    && self.notification_matches(&notification.session_id, notification.turn_id.as_deref())
                    && let Some(status) = turn_activity_status(&event.item.details)
                {
                    self.status = status;
                }
            }
            ThreadEvent::ItemUpdated(event) => {
                let mut item = event.item.clone();
                let row_id = self.runtime_output_row_id(&item);
                let accepted = self.accepts_runtime_item_turn(&item, &row_id, notification.turn_id.as_deref());
                let mut truncated = None;
                if let vtcode_exec_events::ThreadItemDetails::ToolOutput(output) = &mut item.details
                    && output.is_delta == Some(true)
                {
                    let row = self
                        .transcript
                        .position_by_id(&row_id)
                        .and_then(|index| self.transcript.get(index));
                    let pending = row
                        .and_then(|row| row.pending_tool_output.as_ref())
                        .filter(|pending| pending.capture_id == item.id);
                    let row =
                        row.filter(|row| row.id == item.id || row.output_item_id.as_deref() == Some(item.id.as_str()));
                    let previous = pending
                        .map(|pending| pending.text.as_ref())
                        .or_else(|| row.and_then(|row| row.output.as_deref()))
                        .unwrap_or_default();
                    truncated = Some(
                        pending.is_some_and(|pending| pending.truncated)
                            || row.is_some_and(|row| row.output_truncated)
                            || previous.len().saturating_add(output.output.len()) > LIVE_OUTPUT_LIMIT,
                    );
                    output.output = bounded_output_chunk(previous, &output.output);
                } else if matches!(item.details, vtcode_exec_events::ThreadItemDetails::ToolOutput(_)) {
                    truncated = Some(false);
                }
                self.update_runtime_item_for_turn(&item, notification.turn_id.as_deref());
                if accepted && let Some(truncated) = truncated {
                    if let vtcode_exec_events::ThreadItemDetails::ToolOutput(output) = &item.details {
                        let keep_pending = output.is_delta == Some(true)
                            && !output.output.is_empty()
                            && output.output.trim().is_empty()
                            && self
                                .transcript
                                .position_by_id(&row_id)
                                .and_then(|index| self.transcript.get(index))
                                .is_some_and(|row| {
                                    row.session_poll.is_some()
                                        && row.output_item_id.as_deref().is_some_and(|id| id != item.id)
                                });
                        let pending = keep_pending.then(|| super::super::super::transcript::PendingToolOutput {
                            capture_id: item.id.clone(),
                            text: output.output.clone().into(),
                            truncated,
                        });
                        self.transcript.set_pending_tool_output(&row_id, pending);
                    }
                    self.mark_runtime_output_truncated(&row_id, &item.id, truncated);
                }
            }
            ThreadEvent::ItemCompleted(event) => {
                let row_id = self.runtime_output_row_id(&event.item);
                let accepted = self.accepts_runtime_item_turn(&event.item, &row_id, notification.turn_id.as_deref());
                self.update_runtime_item_for_turn(&event.item, notification.turn_id.as_deref());
                if accepted && matches!(event.item.details, vtcode_exec_events::ThreadItemDetails::ToolOutput(_)) {
                    self.transcript.set_pending_tool_output(&row_id, None);
                    self.mark_runtime_output_truncated(&row_id, &event.item.id, false);
                    if let vtcode_exec_events::ThreadItemDetails::ToolOutput(output) = &event.item.details {
                        let retained: HashSet<_> = self.transcript.items().map(|row| row.id.as_str()).collect();
                        self.session_load
                            .live_output_spools
                            .retain(|id, _| retained.contains(id.as_str()));
                        let row = self.transcript.position_by_id(&row_id).and_then(|i| self.transcript.get(i));
                        if row.is_some_and(|row| row.output_item_id.as_deref().is_none_or(|id| id == event.item.id)) {
                            if output.spool_path.is_some() {
                                let _previous =
                                    self.session_load.live_output_spools.insert(row_id, event.item.id.clone());
                            } else {
                                let _previous = self.session_load.live_output_spools.remove(&row_id);
                            }
                        }
                    }
                }
            }
            ThreadEvent::Error(event) => {
                self.transcript.push(TranscriptItem::notice(
                    format!("runtime-error-{}", uuid_like_id()),
                    rust_i18n::t!("app.transcript.error_title").to_string().into(),
                    event.message.clone(),
                    NoticeSeverity::Error,
                ));
            }
            ThreadEvent::ThreadCompactBoundary(event) => {
                // Pre-boundary usage no longer describes the live context; the
                // next completed turn reports fresh post-boundary usage.
                self.last_usage = None;
                self.context_usage = None;
                let mut notice = TranscriptItem::notice(
                    format!("compact-boundary-{}", uuid_like_id()),
                    rust_i18n::t!("app.transcript.compact_boundary_title").to_string().into(),
                    rust_i18n::t!(
                        "app.transcript.compact_boundary_body",
                        original = event.original_message_count,
                        compacted = event.compacted_message_count,
                        trigger = event.trigger.as_str(),
                        mode = event.mode.as_str()
                    )
                    .to_string(),
                    NoticeSeverity::Info,
                );
                notice.is_compaction = true;
                self.push_turn_notice(notice, notification.turn_id.as_deref());
            }
            ThreadEvent::ContextReset(event) => {
                self.last_usage = None;
                self.context_usage = None;
                let trigger = match event.trigger {
                    vtcode_exec_events::ContextResetTrigger::PlanApproval => "plan approval",
                    vtcode_exec_events::ContextResetTrigger::Unknown => "unknown",
                };
                self.push_turn_notice(
                    TranscriptItem::notice(
                        format!("context-reset-{}", uuid_like_id()),
                        rust_i18n::t!("app.transcript.context_reset_title").to_string().into(),
                        rust_i18n::t!(
                            "app.transcript.context_reset_body",
                            trigger = trigger,
                            previous = event.previous_context_usage_percent
                        )
                        .to_string(),
                        NoticeSeverity::Info,
                    ),
                    notification.turn_id.as_deref(),
                );
            }
            ThreadEvent::AppSandboxDenied(event) => {
                self.transcript.push(TranscriptItem::notice(
                    format!("app-sandbox-denied-{}", uuid_like_id()),
                    rust_i18n::t!("app.transcript.app_refused_title").to_string().into(),
                    rust_i18n::t!(
                        "app.transcript.app_refused_body",
                        tool = event.tool.as_str(),
                        tier = event.tier.as_str(),
                        uris = event.uris.join(", ")
                    )
                    .to_string(),
                    NoticeSeverity::Warning,
                ));
            }
            ThreadEvent::PermissionRequested(event) => {
                if let Some(call_id) = event.tool_call_id.as_deref() {
                    self.transcript.set_awaiting_approval(call_id, true);
                }
            }
            ThreadEvent::PermissionResolved(event) => {
                if let Some(call_id) = event.tool_call_id.as_deref() {
                    self.transcript.set_awaiting_approval(call_id, false);
                }
            }
            ThreadEvent::MatrixUpdated(snapshot) => {
                self.background_activity_count = event_signals::matrix_loading_count(snapshot);
            }
            ThreadEvent::TrackerUpdated(snapshot) => {
                self.tracker_snapshot = Some(snapshot.as_ref().clone());
            }
            ThreadEvent::GoalUpdated(event) => {
                // A byte-identical snapshot must not replace the stored one:
                // re-stamping would restart the live-elapsed label for an
                // Active goal. The per-turn producer flushes elapsed time
                // before emitting (`GoalTracker::account_elapsed`), so live
                // refreshes normally carry a larger `elapsed_ms`; this is a
                // defensive boundary guard, not a routine hot path. The
                // transition notice keeps its own state guard below.
                if self.goal_bar.goal_snapshot != event.goal {
                    self.set_goal_snapshot(event.goal.clone());
                }
                self.note_goal_transition(event.goal.as_ref());
            }
            _ => {}
        }
        if produced_content {
            self.turn_content_seen = true;
        }
        if let Some(turn_id) = terminal_turn_id {
            self.turn_lifecycle.finished_turn_id = Some(turn_id);
        }
    }
}
