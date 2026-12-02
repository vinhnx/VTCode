//! Runtime item projection: ThreadItems into transcript rows, diff cards,
//! activity summaries, and bounded diff classification.

use super::*;
use vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH;
use vtcode_commons::formatting::collapse_whitespace;
use vtcode_commons::tool_headlines::{command_headline_single_line, command_text, relativize_to_workspace};

/// Spool directory marker shared with the runloop spooler
/// (`.vtcode/context/tool_outputs`).
const TOOL_OUTPUT_SPOOL_MARKER: [&str; 3] = [".vtcode", "context", "tool_outputs"];

/// Whether `path` names a file inside the tool-output spool directory.
/// Mirrors the spooler's component-exact matching (both separators, no `..`
/// escape) without depending on the runloop crate.
fn is_tool_output_spool_file_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    let mut components = Vec::new();
    for component in normalized.split('/') {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." {
            return false;
        }
        components.push(component);
    }
    let Some(directory_start) = components.len().checked_sub(TOOL_OUTPUT_SPOOL_MARKER.len() + 1) else {
        return false;
    };
    components[directory_start..directory_start + TOOL_OUTPUT_SPOOL_MARKER.len()] == TOOL_OUTPUT_SPOOL_MARKER
}

/// Whether a tool invocation is a spool read that must not disturb the
/// loading shimmer. Mirrors the CLI, which suppresses its progress spinner
/// for read-file-style spool reads (`should_show_loading_ui_for_tool_call`
/// only exempts `spool_chunk_read_path`, i.e. read-file calls — exec spool
/// pages still flip the shimmer to "Running tools", just without raw args).
fn is_spool_read_call(tool_name: &str, args: Option<&Value>) -> bool {
    let Some(args) = args else {
        return false;
    };
    match tool_name {
        "read_file" => ["path", "file_path", "filepath", "target_path", "file"]
            .iter()
            .filter_map(|key| args.get(*key).and_then(|value| value.as_str()))
            .any(|path| is_tool_output_spool_file_path(path.trim())),
        _ => false,
    }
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
    let mut output = String::with_capacity(previous.len() - previous_start + chunk.len());
    output.push_str(previous.get(previous_start..).unwrap_or_default());
    output.push_str(chunk);
    output
}

#[cfg(test)]
mod live_output_tests;

impl DesktopView {
    pub(super) fn restore_review_summaries(&mut self, events: &[vtcode_exec_events::VersionedThreadEvent]) {
        let mut completions: HashMap<&str, usize> = HashMap::new();
        let mut item_turns: HashMap<&str, Option<&str>> = HashMap::new();
        for event in events {
            match event.event() {
                vtcode_exec_events::ThreadEvent::TurnCompleted(completed) => {
                    if let Some(id) = completed.final_response_item_id.as_deref() {
                        *completions.entry(id.as_str()).or_default() += 1;
                    }
                }
                vtcode_exec_events::ThreadEvent::ItemCompleted(completed)
                    if matches!(completed.item.details, vtcode_exec_events::ThreadItemDetails::AgentMessage(_)) =>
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

    pub(super) fn finish_unverified_turn(&mut self, message: &str) {
        self.submissions.pending_submission = None;
        self.submissions.pending_first_submission = false;
        self.prune_attachment_thumbnails();
        self.running = false;
        self.ui_progress_active = false;
        self.turn_lifecycle.active_turn_id = None;
        self.turn_lifecycle.cancel_requested = false;
        self.turn_lifecycle.cancel_request_sent = false;
        self.status = rust_i18n::t!("app.transcript.turn_unverified").to_string();
        self.set_selected_session_completed(false);
        self.transcript.push(TranscriptItem::notice(
            format!("event-{}", uuid_like_id()),
            rust_i18n::t!("app.transcript.run_status").to_string().into(),
            message.to_string(),
            NoticeSeverity::Warning,
        ));
    }

    /// Keep the selected sidebar row current without rereading every archive.
    pub(super) fn set_selected_session_completed(&mut self, completed: bool) {
        let Some(session_id) = self.selected_session_id.as_deref() else {
            return;
        };
        if let Some(session) = self
            .session_list
            .sessions
            .iter_mut()
            .find(|session| session.session_id == session_id)
        {
            session.completed = completed;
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
            .map(|shared| vtcode_commons::ui_protocol::CommunicationStyle::parse(&shared.communication_style))
            .unwrap_or_default()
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
            && !harness_is_user_visible(&event.event)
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
            ThreadItemDetails::Plan(plan) => {
                let title = rust_i18n::t!(i18n::TRANSCRIPT_PLAN_TITLE).to_string();
                self.append_or_update_item(id, TranscriptRole::Assistant.as_str(), &title, &plan.text, false);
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
                        diagnostic.agent_details.clone(),
                        severity,
                    ));
                } else {
                    let title = rust_i18n::t!("app.transcript.planning_update").to_string();
                    self.append_or_update_item(id, TranscriptRole::Assistant.as_str(), &title, &reasoning.text, false);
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
                // Keep the human-projected output for the inspector's Output
                // tab; it updates in place as streaming events arrive.
                let output = activity_output_text(details).map(gpui_kit::SharedString::from);
                let command = match details {
                    ThreadItemDetails::ToolInvocation(tool)
                        if ToolCategory::from_details(details) == Some(ToolCategory::Run) =>
                    {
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
                if historical {
                    let turn_id = item.context.as_deref().map(|context| context.turn_id.clone().into());
                    let mut item =
                        TranscriptItem::new(id, TranscriptRole::Tool.as_str().to_string(), title.into(), text);
                    item.canonical_turn_id.clone_from(&turn_id);
                    item.turn_id = turn_id;
                    item.output = output;
                    item.app_previews = app_previews;
                    item.activity_category = ToolCategory::from_details(details);
                    item.tool_name = invocation_tool_name(details).map(Into::into);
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
                        row.activity_category = ToolCategory::from_details(details);
                        row.tool_name = Some(tool.tool_name.as_str().into());
                        let _survivor = self.transcript.upsert_session_poll(row, key);
                        return;
                    }
                    // Carry stamped edit totals across re-projections: the fresh
                    // gist never carries the suffix, so suffixing here cannot
                    // double-append.
                    let carried = self
                        .transcript
                        .position_by_id(&id)
                        .and_then(|index| self.transcript.get(index))
                        .and_then(|row| row.edit_totals);
                    let title = match carried {
                        Some(EditTotals { additions, deletions }) => {
                            Transcript::title_with_edit_stats(&title, additions, deletions)
                        }
                        None => title,
                    };
                    self.append_or_update_item(id.clone(), TranscriptRole::Tool.as_str(), &title, &text, true);
                    if let Some(command) = command.as_deref() {
                        self.transcript.set_command(&id, command);
                    }
                    if output.is_some() {
                        self.transcript.set_output(&id, output);
                    }
                    if !app_previews.is_empty() {
                        self.transcript.set_app_previews(&id, app_previews);
                    }
                    if let Some(category) = ToolCategory::from_details(details) {
                        self.transcript.set_activity_category(&id, category);
                    }
                    if let Some(tool_name) = invocation_tool_name(details) {
                        self.transcript.set_tool_name(&id, tool_name);
                    }
                    if ToolCategory::from_details(details) == Some(ToolCategory::Edit) {
                        self.sync_edit_path(&id);
                    }
                    if let Some(EditTotals { additions, deletions }) = carried {
                        self.transcript.set_edit_totals(&id, additions, deletions);
                    }
                }
            }
        }
    }

    pub(super) fn upsert_diff_card(&mut self, id: String, change: &vtcode_exec_events::FileChangeItem) {
        let previous_patch = self.selected_change_patch();
        self.replace_diff_card_row(id, change);
        self.rebuild_changes(previous_patch);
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
    }

    /// Project restored file-change snapshots after a session load. Rows are
    /// staged first and the inspector projection rebuilds once, instead of
    /// once per change-set (each rebuild re-parses every diff patch).
    pub(super) fn project_restored_review(&mut self, items: &[vtcode_exec_events::ThreadItem]) {
        let previous_patch = self.selected_change_patch();
        let mut projected = false;
        for item in items {
            let vtcode_exec_events::ThreadItemDetails::FileChange(change) = &item.details else {
                continue;
            };
            self.drop_superseded_restored_item(&item.id);
            self.replace_diff_card_row(item.id.clone(), change);
            if let Some(context) = item.context.as_deref() {
                self.transcript.set_item_turn(&item.id, &context.turn_id);
                self.transcript.set_item_canonical_turn(&item.id, &context.turn_id);
            }
            projected = true;
        }
        if projected {
            self.rebuild_changes(previous_patch);
        }
    }

    /// Stage one diff card row without rebuilding the inspector projection;
    /// the caller rebuilds once after staging a batch.
    fn replace_diff_card_row(&mut self, id: String, change: &vtcode_exec_events::FileChangeItem) {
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
        // New cards arrive collapsed: the header (files, +/− counts, apply
        // status) summarizes the change, and the patch expands on demand.
        // `upsert` preserves the user's toggle on later updates to the card.
        self.transcript.upsert(item);
    }

    /// Raw patch text behind the selected change, for viewer refresh detection.
    fn selected_change_patch(&self) -> Option<String> {
        if let Some(id) = &self.inspector.selected_change_source {
            return self
                .transcript
                .position_by_id(id)
                .and_then(|ix| self.transcript.get(ix))
                .and_then(|item| item.diff.as_ref())
                .map(|diff| diff.patch.clone());
        }
        self.inspector
            .selected_change
            .as_deref()
            .and_then(|path| self.inspector.changes.patch_for(&self.transcript, path))
    }

    /// Rebuild the inspector projection eagerly so renders never parse
    /// patches. Change-sets are rare; session loads stage rows first and call
    /// this once for the whole batch.
    fn rebuild_changes(&mut self, previous_patch: Option<String>) {
        self.inspector.changes = ChangesProjection::rebuild(&self.transcript);
        self.inspector.change_viewer_dirty |=
            self.inspector.selected_change.is_some() && self.selected_change_patch() != previous_patch;
    }

    /// Refresh only when the selected file's accepted patch changed, preserving its mode.
    pub(super) fn refresh_selected_change(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.inspector.change_viewer_dirty) {
            return;
        }
        let file = self.inspector.selected_change.as_deref().and_then(|path| {
            if self.inspector.selected_change_source.is_some() {
                self.selected_change_patch()
                    .and_then(|patch| gpui_kit::component::diff::DiffFile::parse(&patch).ok())
                    .and_then(|files| files.into_iter().find(|file| file.path() == path))
            } else {
                self.inspector.changes.select(path)
            }
        });
        if let (Some(viewer), Some(file)) = (self.inspector.change_viewer.as_ref(), file) {
            viewer.update(cx, |viewer, cx| viewer.set_files(vec![file], cx));
        } else {
            self.inspector.selected_change = None;
            self.inspector.selected_change_source = None;
            self.inspector.change_viewer = None;
            if self.review_screen.workspace_review.is_none() && self.current_route() == Route::Review {
                self.teardown_current_route();
                self.routes.route_history.dismiss_to_workspace();
            }
        }
    }

    /// Open one changed file in the inspector's syntax-highlighted diff view.
    pub(super) fn select_change(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(file) = self.inspector.changes.select(&path) else {
            return;
        };
        self.show_change(path, file, None, cx);
    }

    /// Jump to one file's diff in Changes, or the tab alone when the file
    /// has no preview. Shared by the turn-files card rows and their View
    /// changes CTA so the fallback cannot drift between them.
    pub(super) fn open_change_or_tab(&mut self, path: String, cx: &mut Context<Self>) {
        if self.inspector.changes.has_preview(&path) {
            self.select_change(path, cx);
        } else {
            self.open_inspector_tab(InspectorTab::Changes, cx);
        }
    }

    /// Open the exact patch captured by a transcript change card.
    pub(super) fn select_change_from_item(&mut self, item_id: &str, path: &str, cx: &mut Context<Self>) -> bool {
        let file = self
            .transcript
            .items_newest_first()
            .find(|item| item.id == item_id)
            .and_then(|item| item.diff.as_ref())
            .and_then(|diff| gpui_kit::component::diff::DiffFile::parse(&diff.patch).ok())
            .and_then(|files| files.into_iter().find(|file| file.path() == path));
        if let Some(file) = file {
            self.show_change(path.to_string(), file, Some(item_id.to_owned()), cx);
            true
        } else {
            false
        }
    }

    fn show_change(
        &mut self,
        path: String,
        file: gpui_kit::component::diff::DiffFile,
        source: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let filter = self.inspector.change_kind_filter;
        let position = self
            .inspector
            .changes
            .entries()
            .iter()
            .enumerate()
            .filter(|(_, entry)| filter.is_none_or(|kind| kind == entry.kind))
            .position(|(_, entry)| entry.path == path);
        if let Some(position) = position {
            self.inspector
                .change_list_scroll
                .scroll_to_item(position, gpui_kit::ScrollStrategy::Top);
        }
        let mode = self
            .inspector
            .change_viewer
            .as_ref()
            .map(|viewer| viewer.read(cx).mode())
            .unwrap_or_else(|| self.preferences.diff_mode());
        self.inspector.selected_change = Some(path);
        self.inspector.selected_change_source = source;
        self.inspector.change_viewer_dirty = false;
        self.inspector.change_viewer =
            Some(cx.new(|cx| diff_preferences::new_diff_state(vec![file], mode, &self.preferences.diff, cx)));
        self.open_inspector_tab(InspectorTab::Changes, cx);
    }

    /// Inspector diff layout toggle: updates the live viewer and records the
    /// shared viewer default so relaunches keep the user's choice.
    pub(super) fn set_inspector_diff_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        if let Some(viewer) = self.inspector.change_viewer.as_ref() {
            viewer.update(cx, |viewer, cx| viewer.set_mode(mode, cx));
        }
        self.preferences.set_diff_mode(mode);
        self.preferences.save();
        cx.notify();
    }

    pub(super) fn select_activity_output(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let capture_id = self
            .restored_history
            .restored_activity
            .iter()
            .chain(self.transcript.items())
            .find(|row| row.id == id)
            .filter(|row| row.session_poll.is_none())
            .and_then(|row| row.output_item_id.clone())
            .unwrap_or(id);
        self.inspector.selected_output_id = Some(capture_id);
        self.open_inspector_tab(InspectorTab::Output, cx);
        self.inspector.inspector_focus.focus(window, cx);
    }

    pub(super) fn navigate_change_file(&mut self, next: bool, cx: &mut Context<Self>) {
        let available = self
            .inspector
            .changes
            .entries()
            .iter()
            .filter(|entry| self.inspector.change_kind_filter.is_none_or(|kind| kind == entry.kind))
            .filter(|entry| self.inspector.changes.has_preview(&entry.path))
            .collect::<Vec<_>>();
        if available.len() < 2 {
            return;
        }
        let current = self
            .inspector
            .selected_change
            .as_deref()
            .and_then(|path| available.iter().position(|entry| entry.path.as_str() == path));
        let index = match current {
            Some(index) if next => (index + 1) % available.len(),
            Some(0) => available.len() - 1,
            Some(index) => index - 1,
            None => 0,
        };
        if let Some(entry) = available.get(index) {
            self.select_change(entry.path.clone(), cx);
        }
    }
}

/// Raw invoking tool name for rows that have one, kept verbatim for search
/// keywords. Executions and outputs carry no tool name of their own.
fn invocation_tool_name(details: &vtcode_exec_events::ThreadItemDetails) -> Option<&str> {
    match details {
        vtcode_exec_events::ThreadItemDetails::ToolInvocation(tool) => Some(tool.tool_name.as_str()),
        vtcode_exec_events::ThreadItemDetails::McpToolCall(call) => Some(call.tool_name.as_str()),
        _ => None,
    }
}

/// Short status label for a just-started runtime item, shown by the turn
/// activity shimmer until a newer event replaces it. `None` leaves the
/// current status untouched — output rows, messages, plan text, and other
/// items carry no distinct activity of their own (the transcript shows
/// their content right above the label, so it stays terse).
pub(super) fn turn_activity_status(details: &vtcode_exec_events::ThreadItemDetails) -> Option<String> {
    use vtcode_exec_events::ThreadItemDetails;
    let status = match details {
        ThreadItemDetails::Reasoning(_) => rust_i18n::t!("app.activity.thinking").to_string(),
        // Command executions are shell/PTY processes whose command line is
        // caller-supplied; the shimmer stays generic like every other tool
        // call. Detailed commands stay in transcript rows.
        ThreadItemDetails::CommandExecution(_) => rust_i18n::t!("app.activity.tools").to_string(),
        ThreadItemDetails::ToolInvocation(tool) => {
            // Loading shimmer mirrors CLI progress phases ("Running tools"):
            // never leak raw tool arguments (e.g. spool paging commands)
            // into the status line. Detailed headlines stay in transcript rows.
            // Spool reads leave the current status untouched, matching the CLI
            // spinner suppression for the same calls.
            if is_spool_read_call(&tool.tool_name, tool.arguments.as_ref()) {
                return None;
            }
            rust_i18n::t!("app.activity.tools").to_string()
        }
        ThreadItemDetails::McpToolCall(_) => {
            // Loading shimmer mirrors CLI progress phases ("Running tools"):
            // MCP names are open-ended and caller-chosen, so they never leak
            // into the status line. Detailed names stay in transcript rows.
            rust_i18n::t!("app.activity.tools").to_string()
        }
        ThreadItemDetails::WebSearch(_) => rust_i18n::t!("app.activity.web_search").to_string(),
        ThreadItemDetails::FileChange(_) => rust_i18n::t!("app.activity.file_change").to_string(),
        _ => return None,
    };
    Some(status)
}

/// Human title and lifecycle summary for a non-message activity item.
///
/// Titles render in a single-line slot, but agent commands, queries, and
/// messages routinely span lines — so the title collapses here, once, rather
/// than in each reader. (A multi-line title used to overflow its row,
/// clipping to a bare middle line with ghosted neighbors and hiding the
/// `Ran` prefix on its clipped first line.)
pub(super) fn describe_activity(
    details: &vtcode_exec_events::ThreadItemDetails,
    workspace_root: Option<&Path>,
) -> (String, String) {
    use vtcode_exec_events::ThreadItemDetails;
    let (title, status) = match details {
        ThreadItemDetails::ToolInvocation(tool) => {
            (tool_row_gist(tool, workspace_root), tool_status_label(&tool.status))
        }
        ThreadItemDetails::ToolOutput(output) => {
            let label = status_with_exit_code(tool_status_label(&output.status), output.exit_code);
            (rust_i18n::t!("app.transcript.tool_output_title").to_string(), label)
        }
        ThreadItemDetails::CommandExecution(command) => {
            let label = status_with_exit_code(command_status_label(&command.status), command.exit_code);
            // Blank commands are degenerate (real executions always name one);
            // fall back to the CLI's own placeholder instead of a "Ran " stub.
            // Non-blank commands preview like invocation gists so a pending
            // row and its completed row title identically.
            let title = if command.command.trim().is_empty() {
                "Ran command".to_string()
            } else {
                format!("Ran {}", command_headline_single_line(&command.command, RAN_COMMAND_FIRST_WIDTH))
            };
            (title, label)
        }
        ThreadItemDetails::McpToolCall(call) => {
            let label = match call.status {
                Some(vtcode_exec_events::McpToolCallStatus::Started) => tool_status::STARTED,
                Some(vtcode_exec_events::McpToolCallStatus::Completed) => tool_status::COMPLETED,
                Some(vtcode_exec_events::McpToolCallStatus::Failed) => tool_status::FAILED,
                None => tool_status::ACTIVITY,
            }
            .to_string();
            (format!("MCP · {}", call.tool_name), label)
        }
        ThreadItemDetails::WebSearch(search) => {
            let label = match search.provider.as_deref() {
                Some(provider) => rust_i18n::t!("app.transcript.web_search_via", provider = provider).to_string(),
                None => rust_i18n::t!("app.transcript.web_search").to_string(),
            };
            (search.query.clone(), label)
        }
        ThreadItemDetails::Harness(event) => {
            let label = event.message.clone().unwrap_or_else(|| "harness activity".to_string());
            // Verification commands title like execution rows (`Ran <program>
            // <file>`), never as the raw shell expression; artifact paths
            // relativize to the workspace. Blank commands fall through so the
            // row never titles empty.
            let title = event
                .command
                .as_deref()
                .filter(|command| !command.trim().is_empty())
                .map(|command| format!("Ran {}", command_headline_single_line(command, RAN_COMMAND_FIRST_WIDTH)))
                .or_else(|| {
                    event
                        .path
                        .as_deref()
                        .map(|path| relativize_to_workspace(path, workspace_root).into_owned())
                })
                .unwrap_or_else(|| "Harness".to_string());
            (title, label)
        }
        ThreadItemDetails::Error(error) => {
            (rust_i18n::t!("app.transcript.runtime_error").to_string(), error.message.clone())
        }
        ThreadItemDetails::AgentMessage(_)
        | ThreadItemDetails::Plan(_)
        | ThreadItemDetails::Reasoning(_)
        | ThreadItemDetails::Decision(_)
        | ThreadItemDetails::FileChange(_) => ("Activity".to_string(), tool_status::ACTIVITY.to_string()),
    };
    (collapse_whitespace(&title), status)
}

fn status_with_exit_code(status: String, exit_code: Option<i32>) -> String {
    if status == tool_status::FAILED
        && let Some(code) = exit_code
    {
        format!("{}{code})", tool_status::FAILED_EXIT_PREFIX)
    } else {
        status
    }
}

fn tool_status_label(status: &vtcode_exec_events::ToolCallStatus) -> String {
    match status {
        vtcode_exec_events::ToolCallStatus::Completed => tool_status::COMPLETED,
        vtcode_exec_events::ToolCallStatus::Failed => tool_status::FAILED,
        vtcode_exec_events::ToolCallStatus::InProgress => tool_status::IN_PROGRESS,
    }
    .to_string()
}

fn command_status_label(status: &vtcode_exec_events::CommandExecutionStatus) -> String {
    match status {
        vtcode_exec_events::CommandExecutionStatus::Completed => tool_status::COMPLETED,
        vtcode_exec_events::CommandExecutionStatus::Failed => tool_status::FAILED,
        vtcode_exec_events::CommandExecutionStatus::InProgress => tool_status::RUNNING,
    }
    .to_string()
}

mod diff_lines;
pub(super) use diff_lines::*;
