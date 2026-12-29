//! Projection behind the Activity tab: commands and agents as one task list.
//!
//! View-free. Commands come from transcript rows and agents from the service's
//! `session/subagents` list. Reads, searches and edits stay in the transcript;
//! listing them here would rebuild the raw tool log this tab replaces.

use std::collections::{HashMap, HashSet};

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

impl TaskRow {
    /// What `session/task/stop` needs to end this task alone. `None` when it
    /// has ended, or waits for approval and so has not started.
    pub(super) fn stop_target(&self) -> Option<(&str, SubagentKind)> {
        match &self.source {
            TaskSource::Service { id, kind } if self.state.is_live() => Some((id, *kind)),
            // The service finds a command by the call that started it.
            TaskSource::Command { row_id, .. } if self.state == TaskState::Running => {
                Some((row_id, SubagentKind::ExecSession))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TaskState {
    Queued,
    Running,
    /// Paused until a follow-up or an approval arrives; still live.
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
            ActivityState::Running if row.awaiting_approval => Self::Waiting,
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

    pub(super) fn from_service(entry: &SubagentSummary) -> Self {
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
    /// How many of those failed.
    pub(super) failed_total: usize,
}

impl ActivityTasks {
    pub(super) fn is_empty(&self) -> bool {
        self.running.is_empty() && self.finished.is_empty()
    }

    /// Row ids of the commands that run in the foreground. One that waits for
    /// approval has not started.
    pub(super) fn foreground_commands(&self) -> impl Iterator<Item = &str> {
        self.running.iter().filter_map(|task| match &task.source {
            TaskSource::Command { row_id, detached: false } if task.state == TaskState::Running => {
                Some(row_id.as_str())
            }
            _ => None,
        })
    }

    pub(super) fn has_foreground_command(&self) -> bool {
        self.foreground_commands().next().is_some()
    }

    /// Running work that goes on beside the conversation.
    pub(super) fn background_running(&self) -> usize {
        self.running
            .iter()
            .filter(|task| !matches!(task.source, TaskSource::Command { detached: false, .. }))
            .count()
    }

    /// Build the list, leaving out finished tasks in `cleared`.
    pub(super) fn project<'a>(
        rows: impl DoubleEndedIterator<Item = &'a TranscriptItem>,
        entries: &[SubagentSummary],
        cleared: &HashSet<String>,
    ) -> Self {
        let (running, mut finished) = Self::split(rows, entries);
        finished.retain(|task| !cleared.contains(&task.key));
        let finished_total = finished.len();
        let failed_total = finished
            .iter()
            .filter(|task| matches!(task.state, TaskState::Failed { .. }))
            .count();
        finished.truncate(MAX_FINISHED_TASKS);
        Self { running, finished, finished_total, failed_total }
    }

    /// Keys of every finished task, listed or beyond the cap.
    pub(super) fn finished_keys<'a>(
        rows: impl DoubleEndedIterator<Item = &'a TranscriptItem>,
        entries: &[SubagentSummary],
    ) -> impl Iterator<Item = String> {
        Self::split(rows, entries).1.into_iter().map(|task| task.key)
    }

    /// Running and finished work. `rows` runs oldest first, restored rows before live
    /// ones.
    ///
    /// A background command appears both as its launch row and as a service
    /// entry, and no identifier on the wire joins the two. Ownership by phase
    /// keeps it to one row: the service lists it while it runs, and the launch
    /// row records how it ended. That row learns of the end only between
    /// turns; until then the service's entry stands in, see [`unreported_ends`].
    fn split<'a>(
        rows: impl DoubleEndedIterator<Item = &'a TranscriptItem>,
        entries: &[SubagentSummary],
    ) -> (Vec<TaskRow>, Vec<TaskRow>) {
        let is_command_entry = |entry: &SubagentSummary| entry.kind == SubagentKind::ExecSession;
        let service_runs_commands = entries
            .iter()
            .any(|entry| is_command_entry(entry) && TaskState::from_service(entry).is_live());
        let mut seen = HashSet::new();
        // A poll row waits on a command that already has its own row.
        let rows: Vec<_> = rows
            .rev()
            .filter(|row| {
                row.is_tool() && row.is_command_run_row() && row.session_poll.is_none() && seen.insert(&row.id)
            })
            .map(|row| (row, TaskState::from_row(row), row.captures_detached_command()))
            .collect();
        let any_detached = rows.iter().any(|(_, _, detached)| *detached);
        let mut services: Vec<&SubagentSummary> = entries.iter().collect();
        services.sort_by_key(|entry| std::cmp::Reverse(entry.updated_at_ms));

        let mut entries_to_show = unreported_ends(&rows, entries);
        let mut rows_to_hide = entries_to_show.clone();
        services.retain(|entry| {
            !is_command_entry(entry)
                || TaskState::from_service(entry).is_live()
                || !any_detached
                || take_one(&mut entries_to_show, &entry.display_label)
        });
        let mut commands = Vec::new();
        for (row, state, detached) in rows {
            if detached
                && state.is_live()
                && (service_runs_commands
                    || row
                        .command
                        .as_deref()
                        .is_some_and(|command| take_one(&mut rows_to_hide, command)))
            {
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
        let services = services.into_iter().map(|entry| TaskRow {
            key: format!("service-{}", entry.id),
            source: TaskSource::Service { id: entry.id.clone(), kind: entry.kind },
            title: entry.display_label.clone().into(),
            state: TaskState::from_service(entry),
        });
        services.chain(commands).partition(|task| task.state.is_live())
    }
}

/// How many runs of each background command ended without their launch row
/// knowing yet.
///
/// The service keeps ended commands on its list, so an entry proves such an end
/// only beyond the runs whose rows already ended. Counting per command text
/// keeps an earlier run from answering for a new one. When the counts leave
/// doubt, the launch row stays.
fn unreported_ends<'a>(
    rows: &[(&'a TranscriptItem, TaskState, bool)],
    entries: &'a [SubagentSummary],
) -> HashMap<&'a str, usize> {
    #[derive(Default)]
    struct Runs {
        live: usize,
        ended: usize,
    }
    impl Runs {
        fn add(&mut self, state: TaskState) {
            *(if state.is_live() {
                &mut self.live
            } else {
                &mut self.ended
            }) += 1;
        }
    }
    let mut launched: HashMap<&str, Runs> = HashMap::new();
    for (row, state, detached) in rows {
        if let (true, Some(command)) = (*detached, row.command.as_deref()) {
            launched.entry(command).or_default().add(*state);
        }
    }
    let mut listed: HashMap<&str, Runs> = HashMap::new();
    for entry in entries.iter().filter(|entry| entry.kind == SubagentKind::ExecSession) {
        listed
            .entry(&entry.display_label)
            .or_default()
            .add(TaskState::from_service(entry));
    }
    launched
        .into_iter()
        .filter_map(|(command, rows)| {
            let entries = listed.get(command)?;
            let not_running = rows.live.saturating_sub(entries.live);
            Some((command, not_running.min(entries.ended.saturating_sub(rows.ended))))
        })
        .collect()
}

/// Use up one of `command`'s runs. Returns whether there was one.
fn take_one(runs: &mut HashMap<&str, usize>, command: &str) -> bool {
    match runs.get_mut(command) {
        Some(count) if *count > 0 => {
            *count -= 1;
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project<'a>(
        rows: impl DoubleEndedIterator<Item = &'a TranscriptItem>,
        entries: &[SubagentSummary],
    ) -> ActivityTasks {
        ActivityTasks::project(rows, entries, &HashSet::new())
    }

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
            started_at_ms: None,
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
        let tasks = project(rows.iter(), &[]);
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
        let tasks = project(running.iter(), &live);
        assert_eq!(keys(&tasks.running), ["service-run-1"]);
        assert!(tasks.finished.is_empty());
        assert!(!tasks.has_foreground_command(), "the foreground stop cannot reach it");

        let ended = [detached("launch", "completed")];
        let exited = [entry("run-1", SubagentKind::ExecSession, SubagentRunState::Exited, 2)];
        let tasks = project(ended.iter(), &exited);
        assert!(tasks.running.is_empty());
        assert_eq!(keys(&tasks.finished), ["command-launch"]);

        // Either side can be missing: a pruned list, or a launch this window
        // never saw.
        assert_eq!(keys(&project(running.iter(), &[]).running), ["command-launch"]);
        assert_eq!(keys(&project([].iter(), &exited).finished), ["service-run-1"]);
    }

    fn exec_entry(id: &str, command: &str, state: SubagentRunState, updated_at_ms: i64) -> SubagentSummary {
        let mut entry = entry(id, SubagentKind::ExecSession, state, updated_at_ms);
        entry.display_label = command.into();
        entry
    }

    /// The launch row hears about the end only between turns.
    #[test]
    fn a_background_command_that_ends_during_a_turn_stops_running_at_once() {
        use SubagentRunState::{Exited, Running};
        let rows = [detached("build", "in progress"), detached("serve", "in progress")];
        let one_left = [
            exec_entry("b", "run build", Running, 1),
            exec_entry("s", "run serve", Exited, 2),
        ];
        let tasks = project(rows.iter(), &one_left);
        assert_eq!(keys(&tasks.running), ["service-b"]);
        assert_eq!(keys(&tasks.finished), ["service-s"]);

        let mut stopped = one_left;
        stopped[0].state = Exited;
        stopped[0].exit_code = Some(-1);
        let tasks = project(rows.iter(), &stopped);
        assert!(tasks.running.is_empty());
        assert_eq!(tasks.background_running(), 0);
        assert_eq!(keys(&tasks.finished), ["service-s", "service-b"]);
        assert_eq!(tasks.finished[1].state, TaskState::Failed { exit_code: Some(-1) });

        // Between turns the launch rows take over again.
        let reported = [detached("build", "failed (exit -1)"), detached("serve", "completed")];
        assert_eq!(keys(&project(reported.iter(), &stopped).finished), ["command-serve", "command-build"]);
    }

    /// Ended sessions stay on the service's list, so an earlier run must not
    /// answer for a new one that the list does not have yet.
    #[test]
    fn an_earlier_run_does_not_end_a_new_run_of_the_same_command() {
        use SubagentRunState::{Exited, Running};
        let again = |id: &str, status: &str| {
            let mut row = detached(id, status);
            row.command = Some("make test".into());
            row
        };
        let rows = [again("first", "completed"), again("second", "in progress")];
        let first = exec_entry("1", "make test", Exited, 1);
        let tasks = project(rows.iter(), std::slice::from_ref(&first));
        assert_eq!(keys(&tasks.running), ["command-second"]);
        assert_eq!(keys(&tasks.finished), ["command-first"]);

        let tasks = project(rows.iter(), &[first.clone(), exec_entry("2", "make test", Running, 2)]);
        assert_eq!(keys(&tasks.running), ["service-2"]);
        assert_eq!(keys(&tasks.finished), ["command-first"]);

        let tasks = project(rows.iter(), &[first, exec_entry("2", "make test", Exited, 3)]);
        assert!(tasks.running.is_empty());
        assert_eq!(keys(&tasks.finished), ["service-2", "command-first"]);
    }

    #[test]
    fn a_foreground_command_stays_listed_beside_a_background_one() {
        let rows = [command("foreground", "in progress")];
        let live = [entry("run-1", SubagentKind::ExecSession, SubagentRunState::Running, 1)];
        let tasks = project(rows.iter(), &live);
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
        let tasks = project([].iter(), &entries);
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
        let tasks = project(rows.iter(), &[]);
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
        let tasks = project(rows.iter(), &[]);
        assert!(tasks.running.is_empty());
        assert_eq!(keys(&tasks.finished), ["command-same"], "the newer row wins");
    }

    #[test]
    fn clearing_hides_every_finished_task_and_counts_only_what_is_left() {
        let mut rows: Vec<_> = (0..MAX_FINISHED_TASKS + 5)
            .map(|index| command(&index.to_string(), "failed (exit 1)"))
            .collect();
        rows.push(command("live", "in progress"));
        assert_eq!(project(rows.iter(), &[]).failed_total, MAX_FINISHED_TASKS + 5);
        let cleared: HashSet<_> = ActivityTasks::finished_keys(rows.iter(), &[]).collect();
        rows.push(command("later", "completed"));
        let tasks = ActivityTasks::project(rows.iter(), &[], &cleared);
        assert_eq!(keys(&tasks.finished), ["command-later"], "older tasks do not move up into view");
        assert_eq!((tasks.finished_total, tasks.failed_total), (1, 0));
        assert_eq!(keys(&tasks.running), ["command-live"]);
    }

    #[test]
    fn only_work_beside_the_conversation_counts_as_background() {
        let rows = [command("foreground", "in progress")];
        let live = [
            entry("run-1", SubagentKind::ExecSession, SubagentRunState::Running, 1),
            entry("agent-1", SubagentKind::Delegated, SubagentRunState::Waiting, 1),
        ];
        assert_eq!(project(rows.iter(), &live).background_running(), 2);
        assert_eq!(project(rows.iter(), &[]).background_running(), 0);
    }
}
