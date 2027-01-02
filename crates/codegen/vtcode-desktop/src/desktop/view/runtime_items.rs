//! Runtime item projection: ThreadItems into transcript rows, diff cards,
//! and activity summaries.

use super::*;
use vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH;
use vtcode_commons::formatting::collapse_whitespace;
use vtcode_commons::tool_headlines::{command_headline_single_line, command_text, relativize_to_workspace};

/// Whether a tool invocation pages a tool-output spool. The CLI and the desktop
/// both leave the loading label alone for these reads.
fn is_spool_read_call(tool_name: &str, args: Option<&Value>) -> bool {
    args.is_some_and(|args| vtcode_commons::tool_intent::spool_chunk_read_path(tool_name, args).is_some())
}

/// Retain a bounded, UTF-8-safe tail of live deltas. Completion replaces this
/// preview with the runtime's final snapshot, which can include a spool path.
pub(super) const LIVE_OUTPUT_LIMIT: usize = 64 * 1024;

fn edit_path_for_change(row: &TranscriptItem, diff: &DiffCard) -> Option<String> {
    if row.activity_category != Some(ToolCategory::Edit) || diff.failed || diff.patch.is_empty() {
        return None;
    }
    let mut matches = diff.files.iter().filter(|file| {
        let name = file.path.rsplit(['/', '\\']).next().unwrap_or(&file.path);
        let base = format!("Edited {name}");
        row.title.as_str() == base
            || row.edit_totals.is_some_and(|totals| {
                row.title.as_str() == Transcript::title_with_edit_stats(&base, totals.additions, totals.deletions)
            })
    });
    let path = matches.next()?.path.clone();
    matches.next().is_none().then_some(path)
}

pub(super) fn bounded_output_chunk(previous: &str, chunk: &str) -> String {
    let chunk_start = chunk.ceil_char_boundary(chunk.len().saturating_sub(LIVE_OUTPUT_LIMIT));
    let chunk = chunk.get(chunk_start..).unwrap_or_default();
    let previous_start = previous.ceil_char_boundary(previous.len().saturating_sub(LIVE_OUTPUT_LIMIT - chunk.len()));
    let previous_tail = previous.get(previous_start..).unwrap_or_default();
    if previous_tail.is_empty() {
        return chunk.to_owned();
    }
    if chunk.is_empty() {
        return previous_tail.to_owned();
    }
    // Append-only fast path: nothing is trimmed, so extend the previous
    // tail in place instead of copying it again. The copy was O(tail) per
    // delta — a 64 KiB tail re-copied for every PTY chunk.
    if previous_start == 0 {
        let mut output = String::with_capacity(previous.len() + chunk.len());
        output.push_str(previous);
        output.push_str(chunk);
        return output;
    }
    let mut output = String::with_capacity(previous_tail.len() + chunk.len());
    output.push_str(previous_tail);
    output.push_str(chunk);
    output
}

#[cfg(test)]
mod live_output_tests;

/// Diagnostic evidence as text a person can scan. Producers attach either
/// prose, which stays as written, or one JSON object, which becomes a line per
/// field.
fn readable_evidence(details: &str) -> String {
    let Ok(Value::Object(fields)) = serde_json::from_str(details) else {
        return details.to_owned();
    };
    let lines: Vec<String> = fields
        .iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(name, value)| {
            let mut label = name.replace('_', " ");
            if let Some(first) = label.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            match value.as_str() {
                Some(text) => format!("{label}: {text}"),
                None => format!("{label}: {value}"),
            }
        })
        .collect();
    lines.join("\n\n")
}

impl DesktopView {
    pub(super) fn restore_review_summaries(&mut self, events: &[vtcode_exec_events::VersionedThreadEvent]) {
        let mut completions: HashMap<&str, usize> = HashMap::new();
        let mut item_turns: HashMap<&str, Option<&str>> = HashMap::new();
        // Turns in the order they ran, and the request each one worked on.
        let mut turn_order: HashMap<&str, usize> = HashMap::new();
        let mut turn_requests: HashMap<&str, &str> = HashMap::new();
        let mut request = None;
        for event in events {
            match event.event() {
                vtcode_exec_events::ThreadEvent::TurnStarted(started) => {
                    request = started.context.as_deref().map(|context| {
                        let turn = context.turn_id.as_str();
                        let from_user = context.origin == vtcode_exec_events::InputOrigin::User;
                        let request = request.filter(|_| !from_user).unwrap_or(turn);
                        let next = turn_order.len();
                        let _position = turn_order.entry(turn).or_insert(next);
                        let _previous = turn_requests.insert(turn, request);
                        request
                    });
                }
                vtcode_exec_events::ThreadEvent::TurnCompleted(completed) => {
                    if let Some(id) = completed.final_response_item_id.as_deref() {
                        *completions.entry(id.as_str()).or_default() += 1;
                    }
                }
                vtcode_exec_events::ThreadEvent::ItemCompleted(completed)
                    if matches!(
                        completed.item.details,
                        vtcode_exec_events::ThreadItemDetails::AgentMessage(_)
                            | vtcode_exec_events::ThreadItemDetails::UserMessage(_)
                    ) =>
                {
                    use std::collections::hash_map::Entry;
                    let turn = completed
                        .item
                        .context
                        .as_deref()
                        .map(|context| context.turn_id.as_str())
                        .filter(|id| !id.is_empty());
                    match item_turns.entry(&completed.item.id) {
                        Entry::Vacant(entry) => {
                            let _stored = entry.insert(turn);
                        }
                        Entry::Occupied(mut entry) => {
                            let _previous = entry.insert(None);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut occurrences: HashMap<&str, usize> = HashMap::new();
        for item in self.transcript.items() {
            if let Some(id) = item.canonical_item_id.as_deref() {
                *occurrences.entry(id).or_default() += 1;
            }
        }
        let matches: Vec<_> = self
            .transcript
            .items()
            .filter_map(|item| {
                let id = item.canonical_item_id.as_deref()?;
                let turn = (*item_turns.get(id)?)?;
                (occurrences.get(id) == Some(&1) && completions.get(id) == Some(&1))
                    .then(|| (item.id.clone(), id.to_owned(), turn.to_owned()))
            })
            .collect();
        for (row_id, item_id, turn_id) in matches {
            self.transcript.restore_archived_turn_files(
                &row_id,
                &item_id,
                &turn_id,
                self.restored_history.restored_review_history_incomplete,
            );
        }
        // Restored edits follow the loaded messages, so those of a turn before
        // the newest loaded one are out of place.
        let position = |turn: &str| turn_order.get(turn).copied();
        let newest_loaded = self
            .transcript
            .items()
            .filter_map(|item| position((*item_turns.get(item.canonical_item_id.as_deref()?)?)?))
            .max();
        let displaced: HashSet<&str> = self
            .restored_history
            .restored_change_turns
            .iter()
            .map(String::as_str)
            .filter(|turn| newest_loaded.is_some_and(|newest| position(turn).is_none_or(|turn| turn < newest)))
            .collect();
        let running_turn = self.turn_lifecycle.live_turn();
        let incomplete = self.restored_history.restored_review_history_incomplete;
        self.transcript.restore_requests(&turn_requests, request);
        self.transcript
            .share_unanswered_change_cards(&running_turn, &displaced, incomplete);
        self.transcript.combine_request_cards(&running_turn, incomplete);
    }

    pub(super) fn restore_completion_times(&mut self, events: &[vtcode_exec_events::VersionedThreadEvent]) {
        // Each final row's wall-clock label plus, when the timeline records a
        // parseable start stamp, the humanized turn duration beside it.
        let mut times: HashMap<&str, (Option<String>, Option<String>)> = HashMap::new();
        let mut turn_started_at: Option<i64> = None;
        for event in events {
            match event.event() {
                vtcode_exec_events::ThreadEvent::TurnStarted(started) => {
                    turn_started_at = started
                        .context
                        .as_ref()
                        .and_then(|context| chrono::DateTime::parse_from_rfc3339(&context.timestamp).ok())
                        .map(|timestamp| timestamp.timestamp());
                }
                vtcode_exec_events::ThreadEvent::TurnCompleted(completed) => {
                    if let Some(id) = &completed.final_response_item_id {
                        use std::collections::hash_map::Entry;
                        let stamp = completed
                            .completed_at
                            .as_deref()
                            .and_then(|timestamp| chrono::DateTime::parse_from_rfc3339(timestamp).ok());
                        let time =
                            stamp.map(|timestamp| timestamp.with_timezone(&chrono::Local).format("%H:%M").to_string());
                        let elapsed = stamp
                            .zip(turn_started_at)
                            .map(|(stamp, started)| humanize_elapsed(stamp.timestamp() - started));
                        turn_started_at = None;
                        match times.entry(id.as_str()) {
                            Entry::Vacant(entry) => {
                                let _stored = entry.insert((time, elapsed));
                            }
                            Entry::Occupied(mut entry) => {
                                let _previous = entry.insert((None, None));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let mut occurrences: HashMap<&str, usize> = HashMap::new();
        for item in self.transcript.items() {
            if let Some(id) = item.canonical_item_id.as_deref() {
                *occurrences.entry(id).or_default() += 1;
            }
        }
        let matches: Vec<_> = self
            .transcript
            .items()
            .filter_map(|item| {
                let id = item.canonical_item_id.as_deref()?;
                let (time, elapsed) = times.get(id)?;
                let time = time.as_ref()?;
                (occurrences.get(id) == Some(&1))
                    .then(|| (item.id.clone(), id.to_owned(), time.clone(), elapsed.clone()))
            })
            .collect();
        for (row_id, item_id, time, elapsed) in matches {
            self.transcript
                .set_archived_completion_time(&row_id, &item_id, time.into(), elapsed.map(Into::into));
        }
    }

    /// Seed the Tasks viewer from the newest `tracker.updated` checkpoint in
    /// the restored timeline. Later live updates replace it; sessions without
    /// tracker activity keep the empty state.
    pub(super) fn restore_tracker_snapshot(&mut self, events: &[vtcode_exec_events::VersionedThreadEvent]) {
        self.tracker_snapshot = events.iter().rev().find_map(|event| match event.event() {
            vtcode_exec_events::ThreadEvent::TrackerUpdated(snapshot) => Some(snapshot.as_ref().clone()),
            _ => None,
        });
    }

    /// The running turn ended without an answer that sums up its edits: they
    /// share a card instead, since none showed while it ran.
    pub(super) fn end_live_turn(&mut self) {
        let turn = self.turn_lifecycle.live_turn();
        self.turn_lifecycle.active_turn_id = None;
        self.turn_lifecycle.recorded_turn_id = None;
        self.transcript.end_request_turn(&turn);
        self.transcript.settle_unanswered_turn(&turn);
    }

    pub(super) fn finish_unverified_turn(&mut self, message: &str, turn_id: Option<&str>) {
        self.submissions.clear_sent();
        self.prune_attachment_thumbnails();
        self.running = false;
        self.ui_progress_active = false;
        self.end_live_turn();
        self.turn_lifecycle.cancel_requested = false;
        self.turn_lifecycle.cancel_request_sent = false;
        self.status = rust_i18n::t!("app.transcript.turn_unverified").to_string();
        self.set_selected_session_completed(false);
        // The error that ended the turn is a diagnostic of its own, right
        // above. Saying it again would read as a second failure.
        let already_reported = self
            .transcript
            .items_newest_first()
            .take_while(|item| item.is_notice())
            .any(|item| {
                item.notice_severity == NoticeSeverity::Error
                    && (item.text.trim() == message.trim() || item.title.trim() == message.trim())
            });
        if already_reported {
            return;
        }
        // A blocked turn ends with `turn.failed` and then `turn.blocked`, which
        // carries the reason. Both describe one stop, so the second updates
        // the notice of the first.
        let notice_id = match &self.turn_lifecycle.stop_notice {
            Some((stopped, notice_id)) if stopped.as_deref() == turn_id => notice_id.clone(),
            _ => format!("event-{}", uuid_like_id()),
        };
        self.turn_lifecycle.stop_notice = Some((turn_id.map(str::to_owned), notice_id.clone()));
        self.transcript.upsert(TranscriptItem::notice(
            notice_id,
            rust_i18n::t!("app.transcript.run_status").to_string().into(),
            message.to_string(),
            NoticeSeverity::Warning,
        ));
    }

    /// Keep the selected sidebar row current without rereading every archive.
    pub(super) fn set_selected_session_completed(&mut self, completed: bool) {
        if let Some(session_id) = self.selected_session_id.clone() {
            self.set_session_completed(&session_id, completed);
        }
    }

    pub(super) fn set_session_completed(&mut self, session_id: &str, completed: bool) {
        if let Some(session) = self
            .session_list
            .sessions
            .iter_mut()
            .find(|session| session.session_id == session_id)
        {
            session.completed = completed;
            // The same moment dates the row, which orders the list and shows
            // its age. The service leaves the time of a new thread unknown.
            session.updated_at = Some(browser::now_unix_secs());
        }
    }

    #[cfg(test)]
    pub(super) fn update_runtime_item(&mut self, item: &vtcode_exec_events::ThreadItem) {
        self.drop_superseded_restored_item(&item.id);
        self.project_runtime_item_with_turn(item, false, None);
    }

    /// Effective CLI communication style for diagnostic projection. Older
    /// services omit the projection; those fall back to `Balanced`, matching
    /// the CLI default. Unknown future values resolve the same way.
    fn communication_style(&self) -> vtcode_commons::ui_protocol::CommunicationStyle {
        self.configuration
            .as_ref()
            .and_then(|configuration| configuration.shared_ui.as_ref())
            .map_or_default(|shared| {
                vtcode_commons::ui_protocol::CommunicationStyle::parse(&shared.communication_style)
            })
            .resolve()
    }

    pub(super) fn update_runtime_item_for_turn(
        &mut self,
        item: &vtcode_exec_events::ThreadItem,
        turn_id: Option<&str>,
    ) {
        let context_turn = item
            .context
            .as_deref()
            .map(|context| context.turn_id.as_str())
            .filter(|id| !id.is_empty());
        let row_id = self.runtime_output_row_id(item);
        if !self.accepts_runtime_item_turn(item, &row_id, turn_id) {
            return;
        }
        self.drop_superseded_restored_item(&item.id);
        self.project_runtime_item_with_turn(item, false, turn_id);
        if let Some(turn_id) = turn_id {
            self.transcript.set_item_turn(&row_id, turn_id);
        }
        if let Some(context_turn) = context_turn {
            self.transcript.set_item_canonical_turn(&row_id, context_turn);
        }
        self.transcript.settle_late_change(&row_id, &self.turn_lifecycle.live_turn());
    }

    /// Drop restored projections superseded by a newer item with the same
    /// identity: its historical activity row, output cursors/pages, and any
    /// pending output page. Shared by live updates and session-load batches.
    fn drop_superseded_restored_item(&mut self, item_id: &str) {
        let capture_ids: Vec<String> = self
            .restored_history
            .restored_activity
            .iter()
            .filter(|row| row.id == item_id || row.output_item_id.as_deref() == Some(item_id))
            .filter_map(|row| row.output_item_id.clone())
            .collect();
        self.retain_restored_activity(|restored| {
            restored.id.as_str() != item_id && restored.output_item_id.as_deref() != Some(item_id)
        });
        let _cursor = self.session_load.restored_output_cursors.remove(item_id);
        let _pages = self.session_load.restored_output_pages.remove(item_id);
        for capture_id in &capture_ids {
            let _cursor = self.session_load.restored_output_cursors.remove(capture_id);
            let _pages = self.session_load.restored_output_pages.remove(capture_id);
        }
        if self
            .session_load
            .output_page_pending
            .as_ref()
            .is_some_and(|pending| pending.item_id == item_id || capture_ids.contains(&pending.item_id))
        {
            self.session_load.output_page_pending = None;
            self.session_load.output_page_task = None;
            self.session_load.output_page_error = None;
        }
    }

    pub(super) fn project_runtime_item(&mut self, item: &vtcode_exec_events::ThreadItem, historical: bool) {
        self.project_runtime_item_with_turn(item, historical, None);
    }

    fn project_runtime_item_with_turn(
        &mut self,
        item: &vtcode_exec_events::ThreadItem,
        historical: bool,
        turn_id: Option<&str>,
    ) {
        use vtcode_exec_events::ThreadItemDetails;
        // Routine harness telemetry never reaches the transcript (live or
        // restored): latency records and lifecycle chatter would drown the
        // conversation. Failures and blocks stay visible; see the policy.
        if let ThreadItemDetails::Harness(event) = &item.details
            && (!harness_is_user_visible(&event.event)
                // Live, the stop notice already states the reason. A restored
                // thread has only this item, so it keeps the row.
                || (!historical && event.event == vtcode_exec_events::HarnessEventKind::TurnBlocked))
        {
            return;
        }
        if let ThreadItemDetails::ToolOutput(output) = &item.details
            && self.merge_runtime_tool_output(item, output, historical)
        {
            return;
        }
        let id = item.id.clone();
        match &item.details {
            ThreadItemDetails::AgentMessage(message) => {
                self.append_or_update_item(id, TranscriptRole::Assistant.as_str(), app::NAME, &message.text, false);
            }
            // A `message_user` post is the conversation itself, not an activity row.
            ThreadItemDetails::UserMessage(message) => {
                self.append_or_update_item(id, TranscriptRole::Assistant.as_str(), app::NAME, &message.text, false);
            }
            ThreadItemDetails::Plan(plan) => {
                let title = rust_i18n::t!(i18n::TRANSCRIPT_PLAN_TITLE).to_string();
                self.append_or_update_item(id, TranscriptRole::Assistant.as_str(), &title, &plan.text, false);
                self.note_plan_row(&item.id);
            }
            ThreadItemDetails::Reasoning(reasoning) => {
                if let Some(diagnostic) = reasoning.diagnostic.as_deref() {
                    // Routine agent-internal failures stay out of the desktop
                    // transcript under the default style; the canonical event
                    // still carries the complete evidence for forensics. A
                    // silent update also clears a stale visible row so an
                    // incident can never linger after its class goes silent.
                    if !vtcode_commons::diagnostics::diagnostic_is_user_visible(
                        self.communication_style(),
                        &diagnostic.code,
                    ) {
                        self.transcript.remove(&item.id);
                        return;
                    }
                    let severity = match diagnostic.severity {
                        vtcode_exec_events::DiagnosticSeverity::Error => NoticeSeverity::Error,
                        vtcode_exec_events::DiagnosticSeverity::Warning => NoticeSeverity::Warning,
                        vtcode_exec_events::DiagnosticSeverity::Info => NoticeSeverity::Info,
                    };
                    self.transcript.upsert(TranscriptItem::diagnostic_notice(
                        id,
                        diagnostic.summary.as_str().into(),
                        readable_evidence(&diagnostic.agent_details),
                        severity,
                    ));
                } else {
                    let title = rust_i18n::t!("app.transcript.planning_update").to_string();
                    // Reasoning keeps its own role so it renders (and groups)
                    // as subordinate thought content, not assistant prose.
                    self.append_or_update_item(id, TranscriptRole::Reasoning.as_str(), &title, &reasoning.text, true);
                }
            }
            ThreadItemDetails::Decision(decision) => {
                let title = rust_i18n::t!("app.transcript.decision_title").to_string();
                self.append_or_update_item(id, TranscriptRole::Assistant.as_str(), &title, &decision.summary, false);
            }
            ThreadItemDetails::FileChange(change) => {
                let edit_id = id.strip_suffix(":changes").map(str::to_owned);
                // The emitter ids this `{call_id}:changes`: stamp per-call edit
                // stats onto the sibling invocation row when counts are present.
                let stamp = match (change.additions, change.deletions) {
                    (Some(additions), Some(deletions)) => {
                        id.strip_suffix(":changes").map(|stem| (stem.to_string(), additions, deletions))
                    }
                    _ => None,
                };
                self.upsert_diff_card(id, change);
                if let Some((stem, additions, deletions)) = stamp {
                    self.transcript.stamp_edit_totals(&stem, additions, deletions);
                }
                if let Some(stem) = edit_id {
                    self.sync_edit_path(&stem);
                }
            }
            details => {
                let (title, mut status) = describe_activity(details, self.workspace.as_deref());
                if historical && ActivityState::from_status(&status) == ActivityState::Running {
                    status = tool_status::INTERRUPTED.to_string();
                }
                let payload = activity_details_summary(details, self.workspace.as_deref());
                let text = activity_text(&status, &payload);
                // Keep the human-projected output for the output viewer;
                // it updates in place as streaming events arrive.
                let output = activity_output_text(details).map(gpui_kit::SharedString::from);
                let category = tool_category(details);
                let command = match details {
                    ThreadItemDetails::ToolInvocation(tool) if category == Some(ToolCategory::Run) => {
                        tool.arguments.as_ref().and_then(command_text)
                    }
                    ThreadItemDetails::CommandExecution(command) if !command.command.trim().is_empty() => {
                        Some(command.command.clone())
                    }
                    _ => None,
                };
                let app_previews = match details {
                    ThreadItemDetails::ToolOutput(tool_output) => tool_output.app_previews.clone(),
                    _ => Vec::new(),
                };
                let subagent_ids = match details {
                    ThreadItemDetails::ToolOutput(tool_output) => tool_output.subagent_ids.as_slice(),
                    _ => &[],
                };
                if historical {
                    let turn_id = item.context.as_deref().map(|context| context.turn_id.clone().into());
                    let mut item =
                        TranscriptItem::new(id, TranscriptRole::Tool.as_str().to_string(), title.into(), text);
                    item.canonical_turn_id.clone_from(&turn_id);
                    item.turn_id = turn_id;
                    item.output = output;
                    item.app_previews = app_previews;
                    item.subagent_ids = subagent_ids.to_vec();
                    item.activity_category = category;
                    item.tool_name = invocation_tool_name(details).map(Into::into);
                    item.read_path = read_file_path(details, self.workspace.as_deref()).map(Into::into);
                    item.edit_target = edit_target(details, self.workspace.as_deref()).map(Into::into);
                    item.command = command.map(Into::into);
                    let change_id = format!("{}:changes", item.id);
                    item.edit_path = self.transcript.position_by_id(&change_id)
                        .and_then(|ix| self.transcript.get(ix))
                        .filter(|change| !matches!((item.canonical_turn_id.as_deref(), change.canonical_turn_id.as_deref()), (Some(a), Some(b)) if a != b))
                        .and_then(|change| change.diff.as_ref())
                        .and_then(|diff| edit_path_for_change(&item, diff))
                        .map(Into::into);
                    if let ThreadItemDetails::ToolInvocation(tool) = details
                        && let Some(key) = session_poll_key(&tool.tool_name, tool.arguments.as_ref())
                    {
                        self.push_restored_session_poll(item, key);
                    } else {
                        self.push_restored_activity(item);
                    }
                } else {
                    // Consecutive session polls/waiting for one session share a
                    // single row (`×N`) instead of one row per round-trip.
                    if let ThreadItemDetails::ToolInvocation(tool) = details
                        && let Some(key) = session_poll_key(&tool.tool_name, tool.arguments.as_ref())
                    {
                        let mut row =
                            TranscriptItem::new(id, TranscriptRole::Tool.as_str().to_string(), title.into(), text);
                        row.turn_id = turn_id.map(Into::into);
                        row.canonical_turn_id = item
                            .context
                            .as_deref()
                            .map(|context| context.turn_id.as_str())
                            .filter(|id| !id.is_empty())
                            .map(Into::into);
                        row.activity_category = tool_category(details);
                        row.tool_name = Some(tool.tool_name.as_str().into());
                        let _survivor = self.transcript.upsert_session_poll(row, key);
                        return;
                    }
                    let canonical_turn = item
                        .context
                        .as_deref()
                        .map(|context| context.turn_id.as_str())
                        .filter(|id| !id.is_empty());
                    self.upsert_live_tool_row(
                        &id,
                        &title,
                        &text,
                        command.as_deref(),
                        category,
                        turn_id,
                        canonical_turn,
                    );
                    if output.is_some() {
                        self.transcript.set_output(&id, output);
                    }
                    if !app_previews.is_empty() {
                        self.transcript.set_app_previews(&id, app_previews);
                    }
                    if !subagent_ids.is_empty() {
                        self.transcript.set_subagent_ids(&id, subagent_ids);
                    }
                    if let Some(tool_name) = invocation_tool_name(details) {
                        self.transcript.set_tool_name(&id, tool_name);
                    }
                    if let ThreadItemDetails::ToolInvocation(tool) = details
                        && let Some(call_id) = tool.tool_call_id.as_deref()
                    {
                        self.transcript.set_tool_call_id(&id, call_id);
                    }
                    if let Some(path) = read_file_path(details, self.workspace.as_deref()) {
                        self.transcript.set_read_path(&id, path);
                    }
                    if let Some(path) = edit_target(details, self.workspace.as_deref()) {
                        self.transcript.set_edit_target(&id, path);
                    }
                    if category == Some(ToolCategory::Edit) {
                        self.sync_edit_path(&id);
                    }
                }
            }
        }
    }

    pub(super) fn upsert_diff_card(&mut self, id: String, change: &vtcode_exec_events::FileChangeItem) {
        // The turn's edits share one card once it ends.
        let covered = !self.turn_lifecycle.live_turn().is_none();
        self.replace_diff_card_row(id, change, covered);
    }

    fn sync_edit_path(&mut self, id: &str) {
        let path = self
            .transcript
            .position_by_id(id)
            .and_then(|ix| self.transcript.get(ix))
            .and_then(|row| {
                let change_id = format!("{id}:changes");
                let diff = self
                    .transcript
                    .position_by_id(&change_id)
                    .and_then(|ix| self.transcript.get(ix))?
                    .diff
                    .as_ref()?;
                edit_path_for_change(row, diff)
            });
        self.transcript.set_edit_path(id, path.as_deref());
        let running = !self.turn_lifecycle.live_turn().is_none();
        self.transcript
            .set_change_linked(&format!("{id}:changes"), path.is_some(), running);
    }

    /// Project restored file-change snapshots after a session load.
    pub(super) fn project_restored_review(&mut self, items: &[vtcode_exec_events::ThreadItem]) {
        for item in items {
            let vtcode_exec_events::ThreadItemDetails::FileChange(change) = &item.details else {
                continue;
            };
            self.drop_superseded_restored_item(&item.id);
            self.replace_diff_card_row(item.id.clone(), change, false);
            if let Some(context) = item.context.as_deref() {
                self.transcript.set_item_turn(&item.id, &context.turn_id);
                self.transcript.set_item_canonical_turn(&item.id, &context.turn_id);
                let _new = self.restored_history.restored_change_turns.insert(context.turn_id.clone());
            }
        }
    }

    /// Stage one diff card row. `covered` applies to a row that is new.
    fn replace_diff_card_row(&mut self, id: String, change: &vtcode_exec_events::FileChangeItem, covered: bool) {
        let files = change
            .changes
            .iter()
            .map(|file| DiffFile {
                path: file.path.clone(),
                kind: match file.kind {
                    vtcode_exec_events::PatchChangeKind::Add => DiffFileKind::Add,
                    vtcode_exec_events::PatchChangeKind::Delete => DiffFileKind::Delete,
                    vtcode_exec_events::PatchChangeKind::Update => DiffFileKind::Update,
                },
            })
            .collect();
        let card = DiffCard {
            files,
            additions: change.additions,
            deletions: change.deletions,
            incomplete: change.diff_incomplete.unwrap_or(false),
            failed: change.status == vtcode_exec_events::PatchApplyStatus::Failed,
            patch: change.unified_diff.clone().unwrap_or_default(),
        };
        let mut item = TranscriptItem::new(
            id,
            TranscriptRole::Diff.as_str().to_string(),
            rust_i18n::t!("app.transcript.file_changes_title").to_string().into(),
            card.patch.clone(),
        );
        item.diff = Some(card);
        item.change_covered = covered;
        self.mark_recorded_changes_stale();
        self.transcript.upsert(item);
    }
}

mod activity;
use activity::invocation_tool_name;
pub(super) use activity::{describe_activity, turn_activity_status};

impl DesktopView {
    pub(super) fn push_restored_activity(&mut self, item: TranscriptItem) {
        self.restored_history.restored_activity.push(item);
        self.restored_history.bump_activity_revision();
    }

    /// Append a restored session poll/wait row, merging it into the trailing
    /// survivor when the previous restored row polls the same session.
    ///
    /// Restored counterpart of [`Transcript::upsert_session_poll`]: the
    /// transcript shows one `×N` row per run instead of one row per
    /// round-trip.
    pub(super) fn push_restored_session_poll(&mut self, mut item: TranscriptItem, key: SessionPollKey) {
        let row_id = self.restored_history.restored_poll_redirects.get(&item.id).unwrap_or(&item.id);
        if let Some(existing) = self.restored_history.restored_activity.iter_mut().find(|row| &row.id == row_id) {
            if existing.canonical_turn_id != item.canonical_turn_id
                || existing.session_poll.as_ref().is_some_and(|run| run.latest_call_id != item.id)
            {
                return;
            }
            // Repeated projection of a known row (started → completed
            // snapshots): refresh status text without growing the run.
            existing.text = item.text;
            return;
        }
        let run_count = self
            .restored_history
            .restored_activity
            .last()
            .filter(|row| row.is_tool() && row.canonical_turn_id == item.canonical_turn_id)
            .and_then(|row| row.session_poll.as_ref())
            .filter(|run| run.session_id == key.session_id && run.base_title == key.base_title)
            .map(|run| run.count);
        if let Some(count) = run_count
            && self.restored_history.restored_poll_redirects.len() < super::super::transcript::MAX_TRANSCRIPT_ITEMS
        {
            let count = count.saturating_add(1);
            let absorbed_id = item.id.clone();
            if let Some(last) = self.restored_history.restored_activity.last_mut() {
                let survivor_id = last.id.clone();
                last.title = title_with_poll_count(&key.base_title, count).into();
                // The latest status and wait deadline win; output stays: the
                // invocation carries none, and the survivor may already hold a
                // merged capture from its own output event.
                last.text = item.text.clone();
                last.session_poll = Some(SessionPollRun {
                    session_id: key.session_id,
                    base_title: key.base_title,
                    count,
                    latest_call_id: absorbed_id.clone(),
                });
                if absorbed_id != survivor_id {
                    let _previous = self
                        .restored_history
                        .restored_poll_redirects
                        .insert(absorbed_id, survivor_id.clone());
                }
                return;
            }
        }
        item.title = title_with_poll_count(&key.base_title, 1).into();
        item.session_poll = Some(SessionPollRun {
            session_id: key.session_id,
            base_title: key.base_title,
            count: 1,
            latest_call_id: item.id.clone(),
        });
        self.push_restored_activity(item);
    }

    pub(super) fn retain_restored_activity(&mut self, mut keep: impl FnMut(&TranscriptItem) -> bool) {
        let before = self.restored_history.restored_activity.len();
        self.restored_history.restored_activity.retain(|item| keep(item));
        if self.restored_history.restored_activity.len() != before {
            self.restored_history.bump_activity_revision();
            if !self.restored_history.restored_poll_redirects.is_empty() {
                let remaining: HashSet<&str> = self
                    .restored_history
                    .restored_activity
                    .iter()
                    .map(|row| row.id.as_str())
                    .collect();
                self.restored_history
                    .restored_poll_redirects
                    .retain(|_, survivor| remaining.contains(survivor.as_str()));
            }
        }
    }

    pub(super) fn clear_restored_activity(&mut self) {
        self.restored_history.restored_activity.clear();
        self.restored_history.bump_activity_revision();
        self.restored_history.restored_poll_redirects.clear();
    }
}
