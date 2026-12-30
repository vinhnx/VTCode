//! Known desktop JSON-RPC methods.
/// Initialize and negotiate protocol support.
pub const INITIALIZE: &str = "desktop/initialize";
/// Capture a bounded read-only Git preview, including valid unborn branches.
pub const WORKSPACE_REVIEW: &str = "workspace/review";
/// List the local branches and recent commits a review can compare with.
pub const WORKSPACE_REVIEW_REFS: &str = "workspace/review/refs";
/// List sessions in the selected workspace.
pub const SESSION_LIST: &str = "session/list";
/// Create a session.
pub const SESSION_CREATE: &str = "session/create";
/// Load a durable session.
pub const SESSION_LOAD: &str = "session/load";
/// Load one bounded earlier page from the selected durable session.
pub const SESSION_HISTORY: &str = "session/history";
/// List recent genuine user prompts across workspace sessions for history search.
pub const SESSION_RECENT_PROMPTS: &str = "session/recent-prompts";
/// Read one bounded page of archived tool output on demand.
pub const SESSION_OUTPUT_READ: &str = "session/output/read";
/// Read one bounded MCP app-resource body for static preview.
pub const MCP_APP_READ: &str = "mcp/app/read";
/// Read one retained computer-use screenshot body, or its expiry.
pub const COMPUTER_PREVIEW_READ: &str = "computer/preview/read";
/// Close the selected session after cleanup.
pub const SESSION_CLOSE: &str = "session/close";
/// Assess VT Code-owned unfinished work before an application quit.
pub const SESSION_QUIT_ASSESSMENT: &str = "session/quit-assessment";
/// Delete one session archive by identifier.
pub const SESSION_DELETE: &str = "session/delete";
/// Read on-disk usage broken down by owning store.
pub const STORAGE_SUMMARY: &str = "storage/summary";
/// List managed loop-isolation worktrees.
pub const WORKTREE_LIST: &str = "worktree/list";
/// Remove one managed worktree by name.
pub const WORKTREE_REMOVE: &str = "worktree/remove";
/// Submit a user turn.
pub const TURN_SUBMIT: &str = "turn/submit";
/// Cancel a running turn.
pub const TURN_CANCEL: &str = "turn/cancel";
/// Pop the newest queued message back for editing.
pub const TURN_QUEUE_TAKE_LATEST: &str = "turn/queue/take-latest";
/// Remove one queued message by entry id.
pub const TURN_QUEUE_REMOVE: &str = "turn/queue/remove";
/// Remove every queued message at once. An older service does not know it.
pub const TURN_QUEUE_CLEAR: &str = "turn/queue/clear";
/// Resume a queue that a plain stop paused.
pub const TURN_QUEUE_RESUME: &str = "turn/queue/resume";
/// Replace the prompt text of one queued message in place, keeping its FIFO
/// position and wire entry id.
pub const TURN_QUEUE_EDIT: &str = "turn/queue/edit";
/// Inject a prompt into the live turn as steering input instead of queueing it.
pub const TURN_STEER: &str = "turn/steer";
/// Terminal runtime acknowledgment for a `turn/steer` handoff.
pub const TURN_STEER_RESULT: &str = "turn/steer/result";
/// Execute a `/goal` command against the selected session's goal loop.
pub const GOAL_EXECUTE: &str = "goal/execute";

/// Reverse one completed turn's exact file changes.
pub const TURN_UNDO: &str = "turn/undo";

/// Force-terminate the selected session's foreground exec sessions.
pub const EXEC_FORCE_CANCEL: &str = "session/exec/force-cancel";
/// Move the selected session's foreground exec session to the background, now
/// and also during a turn. Answers with [`crate::ExecBackgroundResult`].
pub const EXEC_BACKGROUND: &str = "session/exec/background";
/// Respond to a pending interaction.
pub const INTERACTION_RESPOND: &str = "interaction/respond";
/// Discover active provider/model setup.
pub const CONFIG_DISCOVER: &str = "config/discover";
/// Change runtime session options while idle.
pub const CONFIG_OPTIONS: &str = "config/options";
/// Persist the selected built-in CLI theme.
pub const CONFIG_THEME: &str = "config/theme";
/// Read a bounded, credential-filtered CLI settings catalog.
pub const CONFIG_SETTINGS_READ: &str = "config/settings/read";
/// Persist one CLI setting through the shared configuration service.
pub const CONFIG_SETTINGS_WRITE: &str = "config/settings/write";
/// Grant or revoke workspace trust in the shared CLI trust store.
pub const WORKSPACE_TRUST_UPDATE: &str = "workspace/trust/update";
/// Open one layered config file in the platform default editor.
pub const CONFIG_OPEN_FILE: &str = "config/openFile";
/// Discover installed CLI skills and Agent Plugins.
pub const COMPOSER_RESOURCES: &str = "composer/resources";
/// List selectable models from the service's catalog.
pub const CONFIG_MODELS: &str = "config/models";
/// Tell the client that model discovery changed the catalog and `config/models`
/// has new rows.
pub const CONFIG_MODELS_CHANGED: &str = "config/modelsChanged";
/// Select the provider/model for the selected session. The service restarts
/// the session runtime under the same session id; the thread is preserved.
pub const CONFIG_SELECT: &str = "config/select";
/// Store a provider API key from the desktop client in secure storage.
/// The secret travels the local channel only and is never echoed back.
pub const CONFIG_SECRET_STORE: &str = "config/secret/store";
/// Shut down the local service after owned tasks finish.
pub const SHUTDOWN: &str = "desktop/shutdown";
/// Stream an authoritative runtime event.
pub const THREAD_EVENT: &str = "thread/event";
/// Append text to a streaming message without resending the whole message.
pub const ITEM_TEXT_DELTA: &str = "item/textDelta";
/// Ask the client to resolve a runtime interaction.
pub const INTERACTION_REQUESTED: &str = "interaction/requested";
/// Publish the active primary agent for a live session.
pub const PRIMARY_AGENT_CHANGED: &str = "session/primaryAgentChanged";
/// Publish how much of the model's context window a live session uses.
pub const CONTEXT_USAGE_CHANGED: &str = "session/contextUsageChanged";
/// Publish visible turn state. `settled` marks a submission, such as a slash
/// command, that ended without a turn; `output` then holds what it printed.
pub const TURN_STATUS: &str = "turn/status";
/// Publish the authoritative queued-message snapshot.
pub const TURN_QUEUE_STATUS: &str = "turn/queue-status";
/// Read bridge state and the non-secret configured origin list.
pub const WEBMCP_STATUS: &str = "webmcp/status";
/// Start or reuse the WebMCP bridge and issue an origin-bound pairing code.
pub const WEBMCP_PAIR: &str = "webmcp/pair";
/// Revoke the bridge's pairings and stop its listener.
pub const WEBMCP_STOP: &str = "webmcp/stop";
/// Read the cached updater status (current/latest version, no network I/O).
pub const UPDATE_STATUS: &str = "update/status";
/// Mark the running version's release notes as seen in the shared update
/// cache, so the CLI and desktop app never show the same release twice.
pub const UPDATE_ACKNOWLEDGE: &str = "update/acknowledge";
/// Re-run the update check against GitHub (network I/O) and return the
/// refreshed status, so a manual check observes a release the cache predates.
pub const UPDATE_CHECK: &str = "update/check";
/// Install the newest release. The response carries the starting install
/// state; `update/installProgress` notifications then stream the phases.
pub const UPDATE_INSTALL: &str = "update/install";
/// Publish in-app update install progress. Coalescable: only the newest
/// state matters, so a slow client never applies stale phases.
pub const UPDATE_INSTALL_PROGRESS: &str = "update/installProgress";

/// Transient UI progress for the active desktop session.
pub const UI_PROGRESS: &str = "session/ui_progress";
/// Publish the session's local agents (the CLI local-agents view). Coalescable:
/// each notification carries the full bounded list.
pub const SUBAGENTS_CHANGED: &str = "session/subagents";
/// Read a read-only page of a child subagent's transcript.
pub const SUBAGENT_HISTORY: &str = "session/subagent/history";
/// Send a follow-up message to one delegated child agent.
pub const SUBAGENT_MESSAGE: &str = "session/subagent/message";
/// Stop one background command or agent; the others keep running.
pub const TASK_STOP: &str = "session/task/stop";

/// List applicable setup repairs for the workspace (pure detection, no writes).
pub const DIAGNOSTICS_CHECKUP: &str = "diagnostics/checkup";
/// Apply one directly-appliable setup repair by id.
pub const DIAGNOSTICS_APPLY: &str = "diagnostics/apply";

/// Ask the app to look at, or act on, the page in its Browser tab.
pub const BROWSER_REQUEST: &str = "browser/request";
/// Answer one `browser/request`. A screenshot takes several answers.
pub const BROWSER_RESPOND: &str = "browser/respond";
