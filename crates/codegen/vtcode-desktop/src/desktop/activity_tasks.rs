//! Projection behind the Activity tab: commands and agents as one task list.
//!
//! View-free. Commands come from transcript rows and agents from the service's
//! `session/subagents` list. Reads, searches and edits stay in the transcript;
//! listing them here would rebuild the raw tool log this tab replaces.

use std::collections::HashSet;

use gpui_kit::SharedString;
use vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH;
use vtcode_commons::tool_headlines::command_headline_single_line;
use vtcode_desktop_protocol::{SubagentKind, SubagentRunState, SubagentSummary};

use super::transcript::{ActivityState, TranscriptItem, status};

/// Finished tasks listed at once; older ones stay in the transcript.
pub(super) const MAX_FINISHED_TASKS: usize = 100;

/// Where a task's details live. Rows hold only the identity, so streaming
/// output never invalidates the projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TaskSource {
    /// Transcript row id. `detached` commands outlive their tool call, so the
    /// foreground stop does not reach them.
    Command { row_id: String, detached: bool },
    /// Entry id in the service's list.
    Service { id: String, kind: SubagentKind },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TaskRow {
    /// Stable element and disclosure identity, unique across both sources.
    pub(super) key: String,
    pub(super) source: TaskSource,
    pub(super) title: SharedString,
    pub(super) state: TaskState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TaskState {
    Queued,
    Running,
    /// Paused until a follow-up arrives; still live.
    Waiting,
    Done,
    Failed {
        exit_code: Option<i32>,
    },
    Interrupted,
    /// Reported by a newer service in terms this build does not know.
    Unknown,
}

impl TaskState {
    pub(super) const fn is_live(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Waiting)
    }

    fn from_row(row: &TranscriptItem) -> Self {
        let label = row.text.lines().next().unwrap_or_default();
        match ActivityState::from_status(label) {
            ActivityState::Running => Self::Running,
            ActivityState::Completed => Self::Done,
            ActivityState::Interrupted => Self::Interrupted,
            ActivityState::Failed => Self::Failed {
                exit_code: label
                    .strip_prefix(status::FAILED_EXIT_PREFIX)
                    .and_then(|rest| rest.trim_end_matches(')').parse().ok()),
            },
            ActivityState::Other => Self::Unknown,
        }
    }

    fn from_service(entry: &SubagentSummary) -> Self {
        match entry.state {
            SubagentRunState::Queued => Self::Queued,
            SubagentRunState::Starting | SubagentRunState::Running => Self::Running,
            SubagentRunState::Waiting => Self::Waiting,
            SubagentRunState::Completed => Self::Done,
            SubagentRunState::Failed | SubagentRunState::Error => Self::Failed { exit_code: None },
            SubagentRunState::Closed | SubagentRunState::Stopped => Self::Interrupted,
            SubagentRunState::Exited => match entry.exit_code {
                Some(0) => Self::Done,
                Some(code) => Self::Failed { exit_code: Some(code) },
                None => Self::Unknown,
            },
            SubagentRunState::Unknown => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ActivityTasks {
    pub(super) running: Vec<TaskRow>,
    /// Newest first within each source, agents before commands, capped at
    /// [`MAX_FINISHED_TASKS`].
    pub(super) finished: Vec<TaskRow>,
    /// Finished tasks before the cap.
    pub(super) finished_total: usize,
}

impl ActivityTasks {
    pub(super) fn is_empty(&self) -> bool {
        self.running.is_empty() && self.finished.is_empty()
    }

    /// Whether the session-wide foreground stop would reach anything listed.
    pub(super) fn has_foreground_command(&self) -> bool {
        self.running
            .iter()
            .any(|task| matches!(task.source, TaskSource::Command { detached: false, .. }))
    }

    /// Build the list. `rows` runs oldest first, restored rows before live
    /// ones.
    ///
    /// A background command appears both as its launch row and as a service
    /// entry, and no identifier on the wire joins the two. Ownership by phase
    /// keeps it to one row without comparing titles: the service lists it
    /// while it runs, and the launch row records how it ended.
    pub(super) fn project<'a>(
        rows: impl DoubleEndedIterator<Item = &'a TranscriptItem>,
        entries: &[SubagentSummary],
    ) -> Self {
        let is_command_entry = |entry: &SubagentSummary| entry.kind == SubagentKind::ExecSession;
        let service_runs_commands = entries
            .iter()
            .any(|entry| is_command_entry(entry) && TaskState::from_service(entry).is_live());
        let mut seen = HashSet::new();
        let mut any_detached = false;
        let mut commands = Vec::new();
        for row in rows.rev() {
            // A poll row waits on a command that already has its own row.
            if !row.is_tool() || !row.is_command_run_row() || row.session_poll.is_some() || !seen.insert(&row.id) {
                continue;
            }
            let state = TaskState::from_row(row);
            let detached = row.captures_detached_command();
            any_detached |= detached;
            if detached && state.is_live() && service_runs_commands {
                continue;
            }
            commands.push(TaskRow {
                key: format!("command-{}", row.id),
                source: TaskSource::Command { row_id: row.id.clone(), detached },
                title: row
                    .command
                    .as_deref()
                    .map(|command| command_headline_single_line(command, RAN_COMMAND_FIRST_WIDTH))
                    .filter(|title| !title.is_empty())
                    .map_or_else(|| row.title.clone(), SharedString::from),
                state,
            });
        }
        let mut services: Vec<&SubagentSummary> = entries
            .iter()
            .filter(|entry| !is_command_entry(entry) || TaskState::from_service(entry).is_live() || !any_detached)
            .collect();
        services.sort_by_key(|entry| std::cmp::Reverse(entry.updated_at_ms));
        let services = services.into_iter().map(|entry| TaskRow {
            key: format!("service-{}", entry.id),
            source: TaskSource::Service { id: entry.id.clone(), kind: entry.kind },
            title: entry.display_label.clone().into(),
            state: TaskState::from_service(entry),
        });
        let (running, mut finished): (Vec<_>, Vec<_>) = services.chain(commands).partition(|task| task.state.is_live());
        let finished_total = finished.len();
        finished.truncate(MAX_FINISHED_TASKS);
        Self { running, finished, finished_total }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(id: &str, status: &str) -> TranscriptItem {
        let mut item = TranscriptItem::new(id.into(), "tool".into(), format!("Ran {id}").into(), status.into());
        item.command = Some(format!("run {id}").into());
        item
    }

    fn detached(id: &str, status: &str) -> TranscriptItem {
        let mut item = command(id, status);
        item.output_item_id = Some(format!("{id}{}", vtcode_exec_events::EXEC_SESSION_OUTPUT_ITEM_SUFFIX));
        item
    }

    fn entry(id: &str, kind: SubagentKind, state: SubagentRunState, updated_at_ms: i64) -> SubagentSummary {
        SubagentSummary {
            id: id.into(),
            session_id: None,
            display_label: format!("label {id}"),
            agent_name: "agent".into(),
            color: None,
            kind,
            state,
            exit_code: None,
            summary: None,
            preview: String::new(),
            updated_at_ms,
        }
    }

    fn keys(tasks: &[TaskRow]) -> Vec<&str> {
        tasks.iter().map(|task| task.key.as_str()).collect()
    }

    #[test]
    fn commands_split_by_state_and_list_newest_first() {
        let read = TranscriptItem::new("read".into(), "tool".into(), "Read file".into(), "completed".into());
        let rows = [
            command("one", "completed"),
            command("two", "failed (exit 101)"),
            read,
            command("three", "in progress"),
            command("four", "interrupted"),
        ];
        let tasks = ActivityTasks::project(rows.iter(), &[]);
        assert_eq!(keys(&tasks.running), ["command-three"]);
        assert_eq!(keys(&tasks.finished), ["command-four", "command-two", "command-one"]);
        assert_eq!(tasks.finished[1].state, TaskState::Failed { exit_code: Some(101) });
        assert_eq!(tasks.running[0].title.as_ref(), "run three");
        assert!(tasks.has_foreground_command());
    }

    #[test]
    fn a_background_command_is_listed_once_in_every_phase() {
        let running = [detached("launch", "in progress")];
        let live = [entry("run-1", SubagentKind::ExecSession, SubagentRunState::Running, 1)];
        let tasks = ActivityTasks::project(running.iter(), &live);
        assert_eq!(keys(&tasks.running), ["service-run-1"]);
        assert!(tasks.finished.is_empty());
        assert!(!tasks.has_foreground_command(), "the foreground stop cannot reach it");

        let ended = [detached("launch", "completed")];
        let exited = [entry("run-1", SubagentKind::ExecSession, SubagentRunState::Exited, 2)];
        let tasks = ActivityTasks::project(ended.iter(), &exited);
        assert!(tasks.running.is_empty());
        assert_eq!(keys(&tasks.finished), ["command-launch"]);

        // Either side can be missing: a pruned list, or a launch this window
        // never saw.
        assert_eq!(keys(&ActivityTasks::project(running.iter(), &[]).running), ["command-launch"]);
        assert_eq!(keys(&ActivityTasks::project([].iter(), &exited).finished), ["service-run-1"]);
    }

    #[test]
    fn a_foreground_command_stays_listed_beside_a_background_one() {
        let rows = [command("foreground", "in progress")];
        let live = [entry("run-1", SubagentKind::ExecSession, SubagentRunState::Running, 1)];
        let tasks = ActivityTasks::project(rows.iter(), &live);
        assert_eq!(keys(&tasks.running), ["service-run-1", "command-foreground"]);
        assert!(tasks.has_foreground_command());
    }

    #[test]
    fn agents_map_every_state_and_order_by_recency() {
        let mut failed = entry("exit", SubagentKind::ExecSession, SubagentRunState::Exited, 9);
        failed.exit_code = Some(3);
        let entries = [
            entry("old", SubagentKind::Delegated, SubagentRunState::Completed, 1),
            entry("new", SubagentKind::Background, SubagentRunState::Error, 5),
            entry("wait", SubagentKind::Delegated, SubagentRunState::Waiting, 2),
            entry("stopped", SubagentKind::Background, SubagentRunState::Stopped, 3),
            failed,
        ];
        let tasks = ActivityTasks::project([].iter(), &entries);
        assert_eq!(keys(&tasks.running), ["service-wait"]);
        assert_eq!(keys(&tasks.finished), ["service-exit", "service-new", "service-stopped", "service-old"]);
        assert_eq!(tasks.finished[0].state, TaskState::Failed { exit_code: Some(3) });
        assert_eq!(tasks.finished[2].state, TaskState::Interrupted);
    }

    #[test]
    fn finished_tasks_are_capped_with_the_true_total_kept() {
        let rows: Vec<_> = (0..MAX_FINISHED_TASKS + 5)
            .map(|index| command(&index.to_string(), "completed"))
            .collect();
        let tasks = ActivityTasks::project(rows.iter(), &[]);
        assert_eq!(tasks.finished.len(), MAX_FINISHED_TASKS);
        assert_eq!(tasks.finished_total, MAX_FINISHED_TASKS + 5);
        assert_eq!(tasks.finished[0].key, format!("command-{}", MAX_FINISHED_TASKS + 4));
    }

    #[test]
    fn repeated_row_ids_and_poll_rows_add_no_task() {
        let mut poll = command("poll", "in progress");
        poll.session_poll = Some(super::super::transcript::SessionPollRun {
            session_id: "run-1".into(),
            base_title: "Waiting".into(),
            count: 1,
            latest_call_id: "poll".into(),
        });
        let rows = [command("same", "in progress"), command("same", "completed"), poll];
        let tasks = ActivityTasks::project(rows.iter(), &[]);
        assert!(tasks.running.is_empty());
        assert_eq!(keys(&tasks.finished), ["command-same"], "the newer row wins");
    }
}
