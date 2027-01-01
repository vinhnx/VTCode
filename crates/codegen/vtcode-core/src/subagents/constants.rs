use crate::config::constants::tools;

pub(crate) const SUBAGENT_TRANSCRIPT_LINE_LIMIT: usize = 200;
pub(crate) const SUBAGENT_MEMORY_BYTES_LIMIT: usize = 25 * 1024;
pub(crate) const SUBAGENT_MEMORY_LINE_LIMIT: usize = 200;
pub(crate) const SUBAGENT_MEMORY_HIGHLIGHT_LIMIT: usize = 4;
pub(crate) const SUBAGENT_MIN_MAX_TURNS: usize = 2;
pub(crate) const SUBAGENT_MIN_BACKGROUND_MAX_TURNS: usize = 4;
pub(crate) const SUBAGENT_PREVIEW_LINES: usize = 24;

pub(crate) const VAGUE_SUBAGENT_PROMPTS: &[&str] = &[
    "analyze",
    "analyse",
    "check",
    "current state",
    "explore",
    "help",
    "inspect",
    "inspect current state",
    "look",
    "look around",
    "report",
    "report findings",
    "report status",
    "review",
    "status",
    "summarise",
    "summarize",
    "summary",
];

pub(crate) const SUBAGENT_TOOL_NAMES: &[&str] = &[
    tools::AGENT,
    tools::SPAWN_AGENT,
    tools::SPAWN_BACKGROUND_SUBPROCESS,
    tools::SEND_INPUT,
    tools::WAIT_AGENT,
    tools::RESUME_AGENT,
    tools::CLOSE_AGENT,
];

/// Subagent-internal tool names that are removed from a child's toolset even
/// when nested delegation is allowed: `spawn_background_subprocess` maps to a
/// dedicated controller guard (`managed_background_runtime`) because it is an
/// argument alias of the unified `agent` registration, not a separate tool.
pub(crate) const CHILD_BLOCKED_BACKGROUND_TOOL_NAMES: &[&str] = &[tools::SPAWN_BACKGROUND_SUBPROCESS];

pub(crate) const NON_MUTATING_TOOL_PREFIXES: &[&str] = &[
    tools::CODE_SEARCH,
    tools::READ_FILE,
    tools::LIST_FILES,
    tools::LIST_SKILLS,
    tools::LOAD_SKILL_RESOURCE,
];

/// Most children one `send_input` call may address.
pub(crate) const MAX_SEND_INPUT_TARGETS: usize = 16;
/// Largest message one `send_input` call may deliver, in bytes.
pub(crate) const MAX_SEND_INPUT_BYTES: usize = 32 * 1024;
/// Most inputs one child holds: queued plus everything steered into its
/// current run. Must stay below the runtime follow-up capacity
/// (`MAX_QUEUED_FOLLOW_UP_INTENTS`), which never releases applied intents
/// within a run.
pub(crate) const MAX_QUEUED_SUBAGENT_INPUTS: usize = 32;
/// How long an interrupted child may take to honor a graceful stop before its
/// run is aborted. Long tool calls only observe the stop at their boundary.
pub(crate) const SUBAGENT_INTERRUPT_GRACE: std::time::Duration = std::time::Duration::from_secs(10);
/// How often a running child's transcript is checkpointed to its archive, so
/// archive readers such as the desktop viewer see a run before it ends.
pub(crate) const SUBAGENT_PROGRESS_CHECKPOINT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);
/// Newest messages a checkpoint also keeps in its `progress.recent_messages`
/// tail; the full history is in `messages`. Matches the main session.
pub(crate) const SUBAGENT_PROGRESS_RECENT_MESSAGES: usize = 16;

const _: () = assert!(MAX_QUEUED_SUBAGENT_INPUTS < crate::core::agent::steering::MAX_QUEUED_FOLLOW_UP_INTENTS);
