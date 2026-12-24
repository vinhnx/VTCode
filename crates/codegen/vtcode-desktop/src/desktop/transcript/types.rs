//! Shared transcript row types: layout changes, notices, roles, activity, and diff cards.

use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(in crate::desktop) enum TranscriptLayoutChange {
    Reset(usize),
    Prepend(usize),
    Splice { range: Range<usize>, count: usize },
    Remeasure,
    RemeasureItems(Range<usize>),
    PauseFollowingTail,
    FollowLatest,
}

/// Severity for `notice` rows (runtime errors, compaction/reset notices,
/// run status). Other roles leave the default untouched. Declaration order is
/// ascending severity, so a folded stack can take the loudest level with `max`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::desktop) enum NoticeSeverity {
    #[default]
    Info,
    Warning,
    Error,
}

/// An ephemeral notice folded into a consecutive notice stack. Only plain
/// notices (which are appended with a fresh id and never updated in place) are
/// foldable, so a payload never needs id-based lookup after it is absorbed.
#[derive(Clone, Debug)]
pub(in crate::desktop) struct NoticePayload {
    pub(in crate::desktop) id: String,
    pub(in crate::desktop) title: SharedString,
    pub(in crate::desktop) text: SharedString,
    pub(in crate::desktop) severity: NoticeSeverity,
    /// Goal notices carry Markdown objectives; folded entries keep that
    /// treatment so raw markers never surface in the expanded stack.
    pub(in crate::desktop) markdown: bool,
}

/// Canonical activity-status labels.
///
/// Producers (the view's `describe_activity` family) write these as the first
/// line of tool-row text; [`ActivityState::from_status`] is the single
/// parser. Keep both sides on these consts: a label renamed in one place and
/// not the other misclassifies silently.
pub(in crate::desktop) mod status {
    pub const RUNNING: &str = "running";
    pub const IN_PROGRESS: &str = "in progress";
    pub const STARTED: &str = "started";
    pub const COMPLETED: &str = "completed";
    pub const FAILED: &str = "failed";
    /// Prefix (with trailing space) of exit-code failures such as `failed (exit 17)`.
    pub const FAILED_EXIT_PREFIX: &str = "failed (exit ";
    pub const INTERRUPTED: &str = "interrupted";
    pub const ACTIVITY: &str = "activity";
}

/// Known transcript-row roles.
///
/// Stored as [`TranscriptItem::role`] strings because history rows arrive
/// from the service; compare via the [`TranscriptItem::is_tool`] family or
/// match on [`TranscriptRole::from_str`] instead of repeating literals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum TranscriptRole {
    User,
    Assistant,
    Reasoning,
    Tool,
    Diff,
    Notice,
    System,
}

impl TranscriptRole {
    pub(super) const ALL: [Self; 7] = [
        Self::User,
        Self::Assistant,
        Self::Reasoning,
        Self::Tool,
        Self::Diff,
        Self::Notice,
        Self::System,
    ];

    pub(in crate::desktop) const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Reasoning => "reasoning",
            Self::Tool => "tool",
            Self::Diff => "diff",
            Self::Notice => "notice",
            Self::System => "system",
        }
    }

    /// Parse a stored role. Case-sensitive: unknown roles stay unclassified
    /// so new service-side roles keep rendering instead of vanishing.
    pub(in crate::desktop) fn from_str(role: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|known| role == known.as_str())
    }

    /// Roles whose message text is searchable conversation content.
    /// Reasoning summaries stay out: palette search surfaces what was said
    /// and done, not the model's thought summaries.
    pub(in crate::desktop) const fn is_searchable_conversation(self) -> bool {
        matches!(self, Self::User | Self::Assistant | Self::Tool)
    }
}

/// Service-supplied phase of an archived assistant row.
///
/// `TranscriptItem::archived_phase` keeps the raw value from history so an
/// unknown future phase still renders; these are the two phases the desktop
/// grouping needs to distinguish. Parse once here instead of repeating the
/// wire spellings at each grouping site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum ArchivedPhase {
    Commentary,
    FinalAnswer,
}

impl ArchivedPhase {
    const COMMENTARY: &str = "commentary";
    const FINAL_ANSWER: &str = "final_answer";

    pub(in crate::desktop) fn from_phase(phase: Option<&str>) -> Option<Self> {
        match phase {
            Some(Self::COMMENTARY) => Some(Self::Commentary),
            Some(Self::FINAL_ANSWER) => Some(Self::FinalAnswer),
            _ => None,
        }
    }
}

/// Lifecycle classification of a tool-row status line.
///
/// [`from_status`](Self::from_status) is the single parser shared by the
/// transcript group summaries and status styling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum ActivityState {
    Running,
    Completed,
    Failed,
    Interrupted,
    Other,
}

impl ActivityState {
    pub(in crate::desktop) fn from_status(label: &str) -> Self {
        match label {
            status::RUNNING | status::IN_PROGRESS | status::STARTED => Self::Running,
            status::COMPLETED => Self::Completed,
            status::INTERRUPTED => Self::Interrupted,
            other if other == status::FAILED || other.starts_with(status::FAILED_EXIT_PREFIX) => Self::Failed,
            _ => Self::Other,
        }
    }
}

/// Client-side stopwatch for running work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct RunClock {
    started: std::time::Instant,
    settled: Option<std::time::Duration>,
}

impl RunClock {
    pub(in crate::desktop) fn start() -> Self {
        Self::running_for(std::time::Duration::ZERO)
    }

    /// Time work that already runs for `age`.
    pub(in crate::desktop) fn running_for(age: std::time::Duration) -> Self {
        let now = std::time::Instant::now();
        Self {
            started: now.checked_sub(age).unwrap_or(now),
            settled: None,
        }
    }

    /// Follow a state change. A task that resumes keeps its original start.
    pub(in crate::desktop) fn observe(mut self, running: bool) -> Self {
        self.settled = if running {
            None
        } else {
            self.settled.or_else(|| Some(self.started.elapsed()))
        };
        self
    }

    pub(in crate::desktop) fn elapsed(self, running: bool) -> Option<std::time::Duration> {
        self.settled.or_else(|| running.then(|| self.started.elapsed()))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct ActivityGroupSummary {
    pub total: u16,
    pub running: u16,
    pub failed: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ToolActivityStatus {
    pub(super) running: bool,
    pub(super) failed: bool,
}

impl ActivityGroupSummary {
    pub(crate) fn for_status(status: ToolActivityStatus) -> Self {
        Self {
            total: 1,
            running: u16::from(status.running),
            failed: u16::from(status.failed),
        }
    }

    pub(super) fn add_status(&mut self, status: ToolActivityStatus) {
        self.total += 1;
        self.running += u16::from(status.running);
        self.failed += u16::from(status.failed);
    }

    pub(super) fn remove_status(&mut self, status: ToolActivityStatus) {
        debug_assert!(self.total > 0, "a group summary cannot remove a missing tool row");
        debug_assert!(!status.running || self.running > 0, "running group count must include the removed row");
        debug_assert!(!status.failed || self.failed > 0, "failed group count must include the removed row");
        self.total -= 1;
        self.running -= u16::from(status.running);
        self.failed -= u16::from(status.failed);
    }

    pub(super) fn replace_status(&mut self, previous: ToolActivityStatus, next: ToolActivityStatus) {
        debug_assert!(!previous.running || self.running > 0, "running group count must include the replaced row");
        debug_assert!(!previous.failed || self.failed > 0, "failed group count must include the replaced row");
        self.running = self.running - u16::from(previous.running) + u16::from(next.running);
        self.failed = self.failed - u16::from(previous.failed) + u16::from(next.failed);
    }
}

impl ToolActivityStatus {
    pub(crate) fn from_text(text: &str) -> Self {
        let state = ActivityState::from_status(text.lines().next().unwrap_or_default());
        Self {
            running: state == ActivityState::Running,
            failed: state == ActivityState::Failed,
        }
    }
}

/// Structured payload for a file-change activity row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct DiffCard {
    pub files: Vec<DiffFile>,
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub incomplete: bool,
    pub failed: bool,
    pub patch: String,
}

/// One file inside a [`DiffCard`], with its change kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct DiffFile {
    pub path: String,
    pub kind: DiffFileKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct TurnFile {
    pub file: DiffFile,
    pub counts: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum DiffFileKind {
    Add,
    Delete,
    Update,
}

impl DiffFileKind {
    /// Git's status letter for a file that was added or deleted. A plain edit
    /// is the common case and shows none.
    pub(in crate::desktop) const fn marker(self) -> Option<&'static str> {
        match self {
            Self::Add => Some("A"),
            Self::Delete => Some("D"),
            Self::Update => None,
        }
    }
}
