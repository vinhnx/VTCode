//! Delegated agents that finished while nobody was waiting for them.
//!
//! The parent run loop collects these when it is idle and resumes the parent
//! with them. A result the parent reads itself, through `wait` or `close`, is
//! dropped here, so it never causes a second turn.

use super::*;
use std::collections::{BTreeMap, HashSet};

/// Longest agent result, in bytes, that a completion note repeats.
pub const AGENT_NOTE_RESULT_MAX_BYTES: usize = 512;

/// One line of `value` for a model-bound note: no control characters, no
/// secrets, at most `max_bytes`.
#[must_use]
pub fn bounded_note_field(value: &str, max_bytes: usize) -> String {
    let without_controls: String = value
        .chars()
        .map(|character| if character.is_control() { ' ' } else { character })
        .collect();
    let collapsed = vtcode_commons::formatting::collapse_whitespace(&without_controls);
    let redacted = vtcode_commons::sanitizer::redact_secrets(collapsed);
    if redacted.len() <= max_bytes {
        return redacted;
    }
    vtcode_commons::formatting::truncate_byte_budget(&redacted, max_bytes.saturating_sub(3), "...")
}

impl BackgroundCompletionEvent {
    /// How a delegated agent ended. "stopped" means that the user stopped it.
    #[must_use]
    pub const fn agent_status_label(&self) -> &'static str {
        match self.status {
            _ if self.termination_requested => "stopped",
            BackgroundSubprocessStatus::Error => "failed",
            _ => "completed",
        }
    }

    /// The line that tells the parent about this delegated agent. The result
    /// is cut to `max_result_bytes`; `wait` returns all of it at once.
    #[must_use]
    pub fn agent_note_line(&self, max_result_bytes: usize) -> String {
        let result = self
            .error
            .as_deref()
            .or(self.summary.as_deref())
            .unwrap_or("no summary recorded");
        let full_result = if self.termination_requested {
            ""
        } else {
            "; full result: agent action=wait with this id (returns immediately)"
        };
        format!(
            "- agent_id={}, status={}; result={}{full_result}\n",
            bounded_note_field(&self.task_id, AGENT_NOTE_RESULT_MAX_BYTES),
            self.agent_status_label(),
            bounded_note_field(result, max_result_bytes),
        )
    }
}

/// Which results of finished delegated agents the parent has.
#[derive(Default)]
pub(super) struct FinishedAgents {
    /// Published results that the parent has not read.
    unread: BTreeMap<String, BackgroundCompletionEvent>,
    /// Agents whose latest result the parent read. `wait` returns as soon as
    /// the status is terminal, which is before stop hooks finish and the result
    /// is published, so the publication has to find this mark.
    read: HashSet<String>,
    /// Agents whose latest run was queued in `unread`, also after it was taken.
    published: HashSet<String>,
    /// Runs of managed subprocesses whose end the parent read through `wait`
    /// or `close`. The run is part of the identity, because a subprocess keeps
    /// its id when it starts again.
    read_subprocess_runs: HashSet<String>,
    /// The runs above that the parent run loop has not collected yet.
    uncollected_subprocess_runs: Vec<String>,
}

/// Matches the completion identity of a managed subprocess run.
fn subprocess_run(entry: &BackgroundSubprocessEntry) -> String {
    format!("{}:{}", entry.id, entry.exec_session_id)
}

impl FinishedAgents {
    /// A new run makes a new result; whatever was read belongs to the last one.
    pub(super) fn start_run(&mut self, id: &str) {
        let _ = self.unread.remove(id);
        let _ = self.read.remove(id);
        let _ = self.published.remove(id);
    }
}

fn finished_agent_event(record: &ChildRecord, status: BackgroundSubprocessStatus) -> BackgroundCompletionEvent {
    BackgroundCompletionEvent {
        task_id: record.id.clone(),
        status,
        summary: record.summary.clone(),
        error: record.error.clone(),
        session_id: record.session_id.clone(),
        exec_session_id: String::new(),
        archive_path: record.archive_path.clone(),
        transcript_path: record.transcript_path.clone(),
        exit_code: None,
        termination_requested: false,
        foreground_detached: false,
        delegated_agent: Some(record.display_label.clone()),
        output_preview: None,
        spool_path: None,
    }
}

/// What the agent reported at its own end. A closed agent was stopped on purpose.
fn finished_agent_result(record: &ChildRecord, status: SubagentStatus) -> Option<BackgroundCompletionEvent> {
    let status = match status {
        SubagentStatus::Completed => BackgroundSubprocessStatus::Stopped,
        SubagentStatus::Failed => BackgroundSubprocessStatus::Error,
        _ => return None,
    };
    Some(finished_agent_event(record, status))
}

impl SubagentController {
    /// Queue the terminal result of `child_id` for the parent and wake it.
    pub(super) async fn publish_finished_agent(&self, child_id: &str) {
        if self.shutdown_requested.load(Ordering::Acquire) || self.closing.load(Ordering::Acquire) {
            return;
        }
        let event = {
            let state = self.state.read().await;
            let Some(record) = state.children.get(child_id) else {
                return;
            };
            match finished_agent_result(record, record.status) {
                Some(event) if !record.closing => event,
                _ => return,
            }
        };
        self.queue_finished_agent(child_id, event);
    }

    /// Stop `child_id` because the user asked for it, not the parent.
    ///
    /// The parent did not make this call, so it is told: it may have ended its
    /// turn to wait for this agent. The notice does not start a turn.
    pub async fn stop_by_user(&self, child_id: &str) -> Result<SubagentStatusEntry> {
        let entry = self.close(child_id).await?;
        let event = {
            let state = self.state.read().await;
            let Some(record) = state
                .children
                .get(child_id)
                .filter(|record| record.status == SubagentStatus::Closed)
            else {
                return Ok(entry);
            };
            // A finished agent publishes its result after its stop hooks and its
            // worktree settle. Closing it before that must not lose the result.
            record
                .closed_from
                .and_then(|status| finished_agent_result(record, status))
                .unwrap_or_else(|| {
                    let mut event = finished_agent_event(record, BackgroundSubprocessStatus::Stopped);
                    event.termination_requested = true;
                    event.error = None;
                    event.summary = Some("the user stopped this agent before it finished".to_string());
                    event
                })
        };
        if !self.finished_agents.lock().published.contains(child_id) {
            self.queue_finished_agent(child_id, event);
        }
        Ok(entry)
    }

    fn queue_finished_agent(&self, child_id: &str, event: BackgroundCompletionEvent) {
        {
            let mut finished = self.finished_agents.lock();
            if finished.read.contains(child_id) {
                return;
            }
            let _ = finished.published.insert(child_id.to_string());
            let _ = finished.unread.insert(child_id.to_string(), event);
        }
        self.background_completion_notify.notify_one();
    }

    /// Take up to `limit` finished agents that the parent has not read yet.
    pub fn take_finished_agents(&self, limit: usize) -> Vec<BackgroundCompletionEvent> {
        let mut finished = self.finished_agents.lock();
        std::iter::from_fn(|| finished.unread.pop_first().map(|(_, event)| event))
            .take(limit)
            .collect()
    }

    /// The parent has the latest result of `target`.
    pub(crate) fn acknowledge_finished_agent(&self, target: &str) {
        let mut finished = self.finished_agents.lock();
        let _ = finished.unread.remove(target);
        let _ = finished.read.insert(target.to_string());
    }

    /// The parent knows how this run of a managed subprocess ended.
    pub(crate) fn acknowledge_subprocess_end(&self, entry: &BackgroundSubprocessEntry) {
        let run = subprocess_run(entry);
        let mut finished = self.finished_agents.lock();
        if finished.read_subprocess_runs.insert(run.clone()) {
            finished.uncollected_subprocess_runs.push(run);
        }
    }

    /// Identities of the subprocess runs acknowledged since the last call. The
    /// run loop does not resume the parent for them.
    pub fn take_acknowledged_subprocess_runs(&self) -> Vec<String> {
        std::mem::take(&mut self.finished_agents.lock().uncollected_subprocess_runs)
    }

    /// The `targets` whose latest result the parent has not read, in order:
    /// everything still running, and everything finished but unread.
    pub(crate) async fn unread_targets(&self, targets: &[String]) -> Vec<String> {
        let state = self.state.read().await;
        let finished = self.finished_agents.lock();
        let was_read = |id: &String| {
            let agent = state
                .children
                .get(id)
                .is_some_and(|record| record.status.is_terminal() && finished.read.contains(id));
            let subprocess = state.background_children.get(id).is_some_and(|record| {
                !record.status.is_active()
                    && finished
                        .read_subprocess_runs
                        .contains(&subprocess_run(&record.build_status_entry()))
            });
            agent || subprocess
        };
        targets.iter().filter(|id| !was_read(id)).cloned().collect()
    }

    /// Whether `target` names a managed subprocess.
    pub(crate) async fn is_managed_subprocess(&self, target: &str) -> bool {
        self.state.read().await.background_children.contains_key(target)
    }

    /// Delegated agents the parent still has to hear from: running ones, and
    /// finished ones whose result it has not received.
    pub async fn agents_awaited(&self) -> usize {
        // Count running agents first. An agent queues its result before its
        // task ends, so one that finishes in between is in the queue below. The
        // reverse order misses it. Counting it twice for a moment is harmless.
        let live = self.live_work().await.delegated_agents;
        let (unread, read) = {
            let finished = self.finished_agents.lock();
            (finished.unread.keys().cloned().collect::<Vec<_>>(), finished.read.clone())
        };
        let state = self.state.read().await;
        let unread_terminal = unread
            .iter()
            .filter(|id| state.children.get(*id).is_none_or(|record| record.status.is_terminal()))
            .count();
        // An agent whose result was read can still be running its stop hooks.
        let read_settling = read
            .iter()
            .filter_map(|id| state.children.get(id))
            .filter(|record| {
                record.status.is_terminal() && record.handle.as_ref().is_some_and(|handle| !handle.is_finished())
            })
            .count();
        live.saturating_sub(read_settling) + unread_terminal
    }

    /// Tells the parent, next to a finished result, that others are still due.
    /// Without it the parent reports those agents as having no result.
    pub async fn awaited_agents_note(&self) -> Option<String> {
        match self.agents_awaited().await {
            0 => None,
            count => Some(format!(
                "Agents still at work: {count}. Each result is delivered to you when it is ready, so do not call it missing and do not start the work again.\n"
            )),
        }
    }

    /// Split `targets` into ids this controller owns and ids it does not know.
    pub(crate) async fn partition_known_targets(&self, targets: Vec<String>) -> (Vec<String>, Vec<String>) {
        let state = self.state.read().await;
        targets
            .into_iter()
            .partition(|id| state.children.contains_key(id) || state.background_children.contains_key(id))
    }

    /// Ids that `wait` accepts, sorted.
    pub(crate) async fn known_target_ids(&self) -> Vec<String> {
        let state = self.state.read().await;
        state
            .children
            .keys()
            .chain(state.background_children.keys())
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
impl SubagentController {
    /// Track a running explorer without a launch, for tests of its parent.
    pub(crate) async fn insert_running_test_child(&self, id: &str) {
        let spec = vtcode_config::builtin_subagents()
            .into_iter()
            .find(|spec| spec.name == "explorer")
            .expect("explorer");
        let record =
            tests::test_child_record(id, &format!("session-{id}"), "parent", &spec, SubagentStatus::Running, 1, None);
        let _ = self.state.write().await.children.insert(id.to_string(), record);
    }

    /// Finish the child above the way its launch task does.
    pub(crate) async fn finish_test_child(&self, id: &str, summary: &str) {
        if let Some(record) = self.state.write().await.children.get_mut(id) {
            record.status = SubagentStatus::Completed;
            record.summary = Some(summary.to_string());
            record.notify.notify_waiters();
        }
        self.publish_finished_agent(id).await;
    }

    /// Finish `record` and queue its result while the caller holds the state.
    pub(super) fn publish_test_child(&self, record: &mut ChildRecord) {
        record.status = SubagentStatus::Completed;
        if let Some(event) = finished_agent_result(record, record.status) {
            self.queue_finished_agent(&record.id, event);
        }
    }
}
