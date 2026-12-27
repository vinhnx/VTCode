use crate::acp;
use std::collections::BTreeSet;
use std::mem::discriminant;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use tokio::time::Instant;
use vtcode_core::config::types::ReasoningEffortLevel;
use vtcode_core::core::threads::ThreadRuntimeHandle;

use super::constants::{PLAN_STEP_ANALYZE, PLAN_STEP_GATHER_CONTEXT, PLAN_STEP_RESPOND};

pub(crate) enum ToolRuntime {
    Enabled,
    Disabled,
}

pub(crate) struct PlanProgress {
    entries: Vec<acp::PlanEntry>,
    analyze_index: usize,
    gather_index: Option<usize>,
    respond_index: usize,
}

impl PlanProgress {
    pub(crate) fn new(include_context_step: bool) -> Self {
        let mut entries = Vec::with_capacity(3);

        let analyze_index = entries.len();
        entries.push(acp::PlanEntry::new(
            PLAN_STEP_ANALYZE,
            acp::PlanEntryPriority::High,
            acp::PlanEntryStatus::InProgress,
        ));

        let gather_index = if include_context_step {
            let index = entries.len();
            entries.push(acp::PlanEntry::new(
                PLAN_STEP_GATHER_CONTEXT,
                acp::PlanEntryPriority::Medium,
                acp::PlanEntryStatus::Pending,
            ));
            Some(index)
        } else {
            None
        };

        let respond_index = entries.len();
        entries.push(acp::PlanEntry::new(
            PLAN_STEP_RESPOND,
            acp::PlanEntryPriority::High,
            acp::PlanEntryStatus::Pending,
        ));

        Self {
            entries,
            analyze_index,
            gather_index,
            respond_index,
        }
    }

    pub(crate) fn has_entries(&self) -> bool {
        !self.entries.is_empty()
    }

    fn has_status(&self, index: usize, status: &acp::PlanEntryStatus) -> bool {
        self.entries
            .get(index)
            .is_some_and(|entry| discriminant(&entry.status) == discriminant(status))
    }

    fn update_status(&mut self, index: usize, status: acp::PlanEntryStatus) -> bool {
        let Some(entry) = self.entries.get_mut(index) else {
            return false;
        };
        if discriminant(&entry.status) == discriminant(&status) {
            return false;
        }

        entry.status = status;
        true
    }

    pub(crate) fn complete_analysis(&mut self) -> bool {
        if !self.has_status(self.analyze_index, &acp::PlanEntryStatus::Completed) {
            return self.update_status(self.analyze_index, acp::PlanEntryStatus::Completed);
        }
        false
    }

    pub(crate) fn start_context(&mut self) -> bool {
        if let Some(index) = self.gather_index
            && self.has_status(index, &acp::PlanEntryStatus::Pending)
        {
            return self.update_status(index, acp::PlanEntryStatus::InProgress);
        }
        false
    }

    pub(crate) fn complete_context(&mut self) -> bool {
        if let Some(index) = self.gather_index
            && !self.has_status(index, &acp::PlanEntryStatus::Completed)
        {
            return self.update_status(index, acp::PlanEntryStatus::Completed);
        }
        false
    }

    pub(crate) fn has_context_step(&self) -> bool {
        self.gather_index.is_some()
    }

    pub(crate) fn context_completed(&self) -> bool {
        self.gather_index
            .map(|index| self.has_status(index, &acp::PlanEntryStatus::Completed))
            .unwrap_or(true)
    }

    pub(crate) fn start_response(&mut self) -> bool {
        if self.has_status(self.respond_index, &acp::PlanEntryStatus::Pending) {
            return self.update_status(self.respond_index, acp::PlanEntryStatus::InProgress);
        }
        false
    }

    pub(crate) fn complete_response(&mut self) -> bool {
        if !self.has_status(self.respond_index, &acp::PlanEntryStatus::Completed) {
            return self.update_status(self.respond_index, acp::PlanEntryStatus::Completed);
        }
        false
    }

    pub(crate) fn to_plan(&self) -> acp::Plan {
        acp::Plan::new(self.entries.clone())
    }
}

pub(crate) struct ToolCallResult {
    pub(crate) tool_call_id: String,
    pub(crate) llm_response: String,
}

/// Per-session handle. `Arc`-shared so the agent can hand a clone to a
/// spawned task that drives the prompt loop. The data is `Send + Sync`
/// (backed by `Mutex`/[`CancelSignal`]) so it can travel across the
/// `LocalSet`-less task boundary that SACP's `cx.spawn` enforces.
#[derive(Clone)]
pub(crate) struct SessionHandle {
    pub(crate) data: Arc<Mutex<SessionData>>,
    pub(crate) cancel: CancelSignal,
    /// Ids of the command sessions this prompt started or waited for. All
    /// sessions share one tool registry, so a cancel needs them to leave the
    /// commands of other prompts running.
    pub(crate) commands: Arc<Mutex<BTreeSet<String>>>,
}

impl SessionHandle {
    /// The handle one prompt works through. Cancels sent before this call do not
    /// affect it; every later one does.
    pub(crate) fn begin_prompt(mut self) -> Self {
        self.cancel.seen = *self.cancel.count.borrow();
        self.commands = Arc::default();
        self
    }
}

/// Session cancellation that a waiting task can observe.
///
/// A plain flag is only seen between steps, so a cancel would wait for the
/// model to answer. [`CancelSignal::race`] drops the pending work instead.
///
/// The session counts its cancels, and each prompt compares that count with the
/// one it started from. A flag that the next prompt clears would lose a cancel
/// the previous prompt has not observed yet.
#[derive(Clone)]
pub(crate) struct CancelSignal {
    count: Arc<watch::Sender<u64>>,
    seen: u64,
}

impl CancelSignal {
    pub(crate) fn new() -> Self {
        Self { count: Arc::new(watch::Sender::new(0)), seen: 0 }
    }

    pub(crate) fn cancel(&self) {
        self.count.send_modify(|count| *count += 1);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        *self.count.borrow() != self.seen
    }

    /// Run `work` until it finishes or the prompt is cancelled. `None` means
    /// cancelled; `work` is dropped, which aborts an in-flight request.
    pub(crate) async fn race<F: Future>(&self, work: F) -> Option<F::Output> {
        let mut receiver = self.count.subscribe();
        tokio::select! {
            biased;
            _ = receiver.wait_for(|count| *count != self.seen) => None,
            output = work => Some(output),
        }
    }
}

pub(crate) struct SessionData {
    pub(crate) _session_id: acp::SessionId,
    pub(crate) thread: ThreadRuntimeHandle,
    pub(crate) primary_agent: String,
    pub(crate) reasoning_effort: ReasoningEffortLevel,
    pub(crate) provider: String,
    pub(crate) model: String,
    pub(crate) last_tool_call_at: Option<Instant>,
}

#[cfg(test)]
mod tests {
    use super::CancelSignal;
    use std::future::{pending, ready};
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    async fn cancel_interrupts_pending_work() {
        let signal = CancelSignal::new();
        let waiting = signal.clone();
        let task = tokio::spawn(async move { waiting.race(pending::<()>()).await });
        tokio::task::yield_now().await;
        signal.cancel();
        let outcome = timeout(Duration::from_secs(5), task).await.expect("cancel must wake the task");
        assert_eq!(outcome.expect("task"), None);
    }

    #[tokio::test]
    async fn cancel_wins_over_work_that_is_already_done() {
        let signal = CancelSignal::new();
        assert_eq!(signal.race(ready(7)).await, Some(7));
        signal.cancel();
        assert!(signal.is_cancelled());
        assert_eq!(signal.race(ready(7)).await, None);
    }
}
