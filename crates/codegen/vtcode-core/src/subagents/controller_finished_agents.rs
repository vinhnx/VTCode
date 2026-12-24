//! Delegated agents that finished while nobody was waiting for them.
//!
//! The parent run loop collects these when it is idle and resumes the parent
//! with them. A result the parent reads itself, through `wait` or `close`, is
//! dropped here, so it never causes a second turn.

use super::*;
use std::collections::{BTreeMap, HashSet};

/// Which results of finished delegated agents the parent has.
#[derive(Default)]
pub(super) struct FinishedAgents {
    /// Published results that the parent has not read.
    unread: BTreeMap<String, BackgroundCompletionEvent>,
    /// Agents whose latest result the parent read. `wait` returns as soon as
    /// the status is terminal, which is before stop hooks finish and the result
    /// is published, so the publication has to find this mark.
    read: HashSet<String>,
}

impl FinishedAgents {
    /// A new run makes a new result; whatever was read belongs to the last one.
    pub(super) fn start_run(&mut self, id: &str) {
        let _ = self.unread.remove(id);
        let _ = self.read.remove(id);
    }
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
            // A closed agent was stopped on purpose.
            let status = match record.status {
                SubagentStatus::Completed => BackgroundSubprocessStatus::Stopped,
                SubagentStatus::Failed => BackgroundSubprocessStatus::Error,
                _ => return,
            };
            if record.closing {
                return;
            }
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
        };
        {
            let mut finished = self.finished_agents.lock();
            if finished.read.contains(child_id) {
                return;
            }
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
    pub fn acknowledge_finished_agent(&self, target: &str) {
        let mut finished = self.finished_agents.lock();
        let _ = finished.unread.remove(target);
        let _ = finished.read.insert(target.to_string());
    }

    /// Delegated agents the parent still has to hear from: running ones, and
    /// finished ones whose result it has not received.
    pub async fn agents_awaited(&self) -> usize {
        // Read the queue first. An agent leaves it only when its result is
        // delivered, so one that finishes in between is still counted.
        let (unread, read) = {
            let finished = self.finished_agents.lock();
            (finished.unread.keys().cloned().collect::<Vec<_>>(), finished.read.clone())
        };
        let live = self.live_work().await.delegated_agents;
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

    /// Split `targets` into ids this controller owns and ids it does not know.
    pub async fn partition_known_targets(&self, targets: Vec<String>) -> (Vec<String>, Vec<String>) {
        let state = self.state.read().await;
        targets
            .into_iter()
            .partition(|id| state.children.contains_key(id) || state.background_children.contains_key(id))
    }

    /// Ids that `wait` accepts, sorted.
    pub async fn known_target_ids(&self) -> Vec<String> {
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
