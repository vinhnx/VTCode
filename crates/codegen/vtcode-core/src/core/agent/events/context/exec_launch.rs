//! Command launches whose sessions can outlive the call that started them.

use crate::exec::events::{ItemContext, ThreadEvent};
use std::collections::VecDeque;

pub(super) const MAX_TRACKED_EXEC_LAUNCHES: usize = 256;

/// One launch call and the session it started.
pub(super) struct ExecSessionLaunch {
    pub(super) session_id: Option<String>,
    pub(super) call_item_id: String,
    pub(super) tool_call_id: Option<String>,
    pub(super) context: Box<ItemContext>,
    /// Output of the item that says this command runs, which has to be ended.
    pub(super) running_output: Option<String>,
}

impl ExecSessionLaunch {
    pub(super) fn is_same_call(&self, other: &Self) -> bool {
        self.call_item_id == other.call_item_id
            && self.context.task_id == other.context.task_id
            && self.context.actor_id == other.context.actor_id
    }

    /// The state of this command's output item, as a completed event.
    pub(super) fn output_event(
        &self,
        status: crate::exec::events::ToolCallStatus,
        exit_code: Option<i32>,
        spool_path: Option<&str>,
        output: String,
    ) -> ThreadEvent {
        let mut event = super::super::tool_output_completed_event(
            self.call_item_id.clone(),
            self.tool_call_id.as_deref(),
            status,
            exit_code,
            spool_path,
            output,
            Vec::new(),
        );
        if let ThreadEvent::ItemCompleted(completed) = &mut event {
            completed.item.id =
                format!("{}{}", self.call_item_id, crate::exec::events::EXEC_SESSION_OUTPUT_ITEM_SUFFIX);
            let mut context = self.context.clone();
            context.timestamp = chrono::Utc::now().to_rfc3339();
            completed.item.context = Some(context);
        }
        event
    }
}

/// Append a launch identity to one bounded index, deduplicating by call item
/// and task/actor so re-annotated events cannot create a second mapping.
pub(super) fn track_exec_launch(
    launches: &mut VecDeque<ExecSessionLaunch>,
    call_item_id: String,
    tool_call_id: Option<String>,
    context: &ItemContext,
) {
    if launches.iter().any(|launch| {
        launch.call_item_id == call_item_id
            && launch.context.task_id == context.task_id
            && launch.context.actor_id == context.actor_id
    }) {
        return;
    }
    if launches.len() == MAX_TRACKED_EXEC_LAUNCHES {
        launches.pop_front();
    }
    launches.push_back(ExecSessionLaunch {
        session_id: None,
        call_item_id,
        tool_call_id,
        context: Box::new(context.clone()),
        running_output: None,
    });
}
