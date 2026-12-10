//! Runtime side of the ACP router: maps session updates to `ThreadEvent`s and
//! asks the user about permission requests.

use std::collections::HashMap;
use std::io::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agent_client_protocol::v1::schema::{PermissionOption, PermissionOptionId, RequestPermissionRequest};
use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::mpsc;
use vtcode_commons::sanitizer::sanitize_terminal_text;
use vtcode_core::exec::events::{PermissionDecision, PermissionRequestedEvent, PermissionResolvedEvent, ThreadEvent};

use super::console::ConsoleInput;
use crate::external_acp::events::{SessionMetadata, SessionUpdateMapper};
use crate::external_acp::permissions::{PermissionVerdict, ResolvedPermission};
use crate::external_acp::router::ClientHandler;

const LOG_TARGET: &str = "vtcode.external_acp.runtime";
/// Display cap for one agent-supplied line in a permission prompt.
const PROMPT_FIELD_MAX_CHARS: usize = 200;
/// Updates kept from before the session id is known; the agent sends only a
/// handful (commands, mode, usage) at that point.
const MAX_EARLY_UPDATES: usize = 64;
/// Locations listed in a permission prompt before the rest are counted.
const PROMPT_MAX_LOCATIONS: usize = 5;

/// Asks the user about permission requests on an interactive terminal.
pub(super) struct PermissionPrompter {
    console: Arc<ConsoleInput>,
    timeout: Duration,
    /// One question on screen at a time; concurrent requests queue here.
    asking: tokio::sync::Mutex<()>,
}

impl PermissionPrompter {
    pub(super) fn new(console: Arc<ConsoleInput>, timeout: Duration) -> Self {
        Self {
            console,
            timeout,
            asking: tokio::sync::Mutex::new(()),
        }
    }

    async fn ask(&self, agent_label: &str, request: &RequestPermissionRequest) -> PermissionVerdict {
        let _asking = self.asking.lock().await;
        eprint!("{}", render_permission_prompt(agent_label, request));
        let _ = std::io::stderr().flush();
        match tokio::time::timeout(self.timeout, self.console.fresh_line()).await {
            Ok(Some(line)) => match parse_permission_choice(&line, &request.options) {
                Some(option_id) => PermissionVerdict::Selected(option_id),
                None => PermissionVerdict::Denied,
            },
            Ok(None) => PermissionVerdict::Denied,
            Err(_) => {
                eprintln!("\nNo answer within {}s.", self.timeout.as_secs());
                PermissionVerdict::Denied
            }
        }
    }
}

/// [`ClientHandler`] for a runtime session. Mapped events go to `sink` in
/// arrival order; updates for any session other than the active one (an
/// agent's subagents, a stale session) are ignored.
pub(super) struct RuntimeHandler {
    agent_label: &'static str,
    sink: mpsc::UnboundedSender<ThreadEvent>,
    prompter: Option<PermissionPrompter>,
    state: Mutex<HandlerState>,
}

#[derive(Default)]
struct HandlerState {
    mapper: SessionUpdateMapper,
    active_session: Option<String>,
    /// Updates that arrived before any session was active, replayed for the
    /// session once it is known. An agent may send its first updates (for
    /// example `available_commands_update`) right after the `session/new`
    /// reply, before the runtime has recorded the new session id.
    early_updates: Vec<(String, Value)>,
    /// Permission requests shown, keyed by tool call id, for `wait_ms`.
    pending_permissions: HashMap<String, Instant>,
}

impl RuntimeHandler {
    /// `prompter: None` answers every permission request with a denial.
    pub(super) fn new(
        agent_label: &'static str,
        sink: mpsc::UnboundedSender<ThreadEvent>,
        prompter: Option<PermissionPrompter>,
    ) -> Self {
        Self {
            agent_label,
            sink,
            prompter,
            state: Mutex::new(HandlerState::default()),
        }
    }

    /// Route updates for `session_id` from now on.
    pub(super) fn set_active_session(&self, session_id: &str) {
        let mut state = self.state();
        state.active_session = Some(session_id.to_string());
        for (update_session, update) in std::mem::take(&mut state.early_updates) {
            if update_session == session_id {
                let events = state.mapper.apply(update);
                self.emit_all(events);
            }
        }
    }

    /// Forget the active session and everything mapped for it, so a session
    /// that replaces a failed restore starts clean: its early updates are
    /// buffered again instead of being dropped as belonging to another
    /// session, and metadata from a partial load replay does not leak in.
    pub(super) fn clear_active_session(&self) {
        let mut state = self.state();
        state.active_session = None;
        state.mapper = SessionUpdateMapper::default();
    }

    pub(super) fn set_suppress_transcript(&self, suppress: bool) {
        self.state().mapper.set_suppress_transcript(suppress);
    }

    pub(super) fn seed_session_state(
        &self,
        current_mode: Option<String>,
        config_options: Option<Vec<agent_client_protocol::v1::schema::SessionConfigOption>>,
    ) {
        self.state().mapper.seed_session_state(current_mode, config_options);
    }

    #[must_use]
    pub(super) fn metadata(&self) -> SessionMetadata {
        self.state().mapper.metadata().clone()
    }

    /// Close the turn's open items and emit them.
    pub(super) fn finish_turn(&self, tools_succeeded: bool) {
        let mut state = self.state();
        let events = state.mapper.finish_turn(tools_succeeded);
        self.emit_all(events);
    }

    /// Send mapped events. Callers hold the state lock, so events from
    /// concurrent paths (router, activation replay, turn end) keep the order
    /// in which they were mapped.
    fn emit_all(&self, events: Vec<ThreadEvent>) {
        for event in events {
            // The receiver lives as long as the session; a send error only
            // happens during teardown, when the events no longer matter.
            let _ = self.sink.send(event);
        }
    }

    fn state(&self) -> MutexGuard<'_, HandlerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl ClientHandler for RuntimeHandler {
    fn session_update(&self, session_id: &str, update: Value) {
        let mut state = self.state();
        match state.active_session.as_deref() {
            Some(active) if active == session_id => {
                let events = state.mapper.apply(update);
                self.emit_all(events);
            }
            None if state.early_updates.len() < MAX_EARLY_UPDATES => {
                state.early_updates.push((session_id.to_string(), update));
            }
            _ => tracing::debug!(target: LOG_TARGET, session_id, "ignoring update for an inactive session"),
        }
    }

    async fn request_permission(&self, request: &RequestPermissionRequest) -> PermissionVerdict {
        let tool_call_id = request.tool_call.tool_call_id.to_string();
        self.state().pending_permissions.insert(tool_call_id.clone(), Instant::now());
        let _ = self.sink.send(ThreadEvent::PermissionRequested(PermissionRequestedEvent {
            tool_name: permission_tool_name(request),
            tool_call_id: Some(tool_call_id),
        }));
        match &self.prompter {
            Some(prompter) => prompter.ask(self.agent_label, request).await,
            None => {
                eprintln!(
                    "{} asked for permission ({}); denied because this session cannot prompt.",
                    self.agent_label,
                    permission_tool_name(request)
                );
                PermissionVerdict::Denied
            }
        }
    }

    fn permission_resolved(&self, request: &RequestPermissionRequest, resolved: &ResolvedPermission) {
        let tool_call_id = request.tool_call.tool_call_id.to_string();
        let started = self.state().pending_permissions.remove(&tool_call_id);
        if started.is_none() {
            // Cancelled before the prompt ran: still pair every resolution
            // with a request for event consumers.
            let _ = self.sink.send(ThreadEvent::PermissionRequested(PermissionRequestedEvent {
                tool_name: permission_tool_name(request),
                tool_call_id: Some(tool_call_id.clone()),
            }));
        }
        let wait_ms = started.map_or(0, |started| u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
        match resolved.decision {
            PermissionDecision::Allow | PermissionDecision::Followup => {}
            PermissionDecision::Deny => eprintln!("Permission rejected."),
            PermissionDecision::Cancelled => eprintln!("Permission request cancelled with the turn."),
        }
        let _ = self.sink.send(ThreadEvent::PermissionResolved(PermissionResolvedEvent {
            tool_name: permission_tool_name(request),
            tool_call_id: Some(tool_call_id),
            decision: resolved.decision,
            wait_ms,
        }));
    }
}

/// Short single-line name for the permission subject.
fn permission_tool_name(request: &RequestPermissionRequest) -> String {
    let fields = &request.tool_call.fields;
    let name = fields
        .title
        .as_deref()
        .or(fields.name.as_deref())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("tool call");
    sanitize_terminal_text(name, PROMPT_FIELD_MAX_CHARS)
}

/// The prompt shown for a permission request. Every agent-supplied string is
/// neutralized: a hostile agent must not be able to restyle or rewrite the
/// question the user answers.
#[must_use]
pub(super) fn render_permission_prompt(agent_label: &str, request: &RequestPermissionRequest) -> String {
    let mut prompt = format!("\n{agent_label} requests permission: {}\n", permission_tool_name(request));
    let fields = &request.tool_call.fields;
    if let Some(kind) = fields.kind.and_then(|kind| serde_json::to_value(kind).ok()) {
        if let Some(kind) = kind.as_str() {
            prompt.push_str(&format!("  kind: {}\n", sanitize_terminal_text(kind, PROMPT_FIELD_MAX_CHARS)));
        }
    }
    if let Some(locations) = fields.locations.as_deref().filter(|locations| !locations.is_empty()) {
        let shown: Vec<String> = locations
            .iter()
            .take(PROMPT_MAX_LOCATIONS)
            .map(|location| sanitize_terminal_text(&location.path.to_string_lossy(), PROMPT_FIELD_MAX_CHARS))
            .collect();
        prompt.push_str(&format!("  paths: {}", shown.join(", ")));
        if locations.len() > PROMPT_MAX_LOCATIONS {
            prompt.push_str(&format!(" (+{} more)", locations.len() - PROMPT_MAX_LOCATIONS));
        }
        prompt.push('\n');
    }
    for (index, option) in request.options.iter().enumerate() {
        prompt.push_str(&format!(
            "  {}) {}\n",
            index + 1,
            sanitize_terminal_text(&option.name, PROMPT_FIELD_MAX_CHARS)
        ));
    }
    prompt.push_str(&format!("Choose 1-{} (anything else rejects): ", request.options.len()));
    prompt
}

/// The option a typed answer selects: its 1-based number. Anything else,
/// including an empty line, selects nothing and so resolves as a rejection.
#[must_use]
pub(super) fn parse_permission_choice(line: &str, options: &[PermissionOption]) -> Option<PermissionOptionId> {
    let index = line.trim().parse::<usize>().ok()?.checked_sub(1)?;
    options.get(index).map(|option| option.option_id.clone())
}
