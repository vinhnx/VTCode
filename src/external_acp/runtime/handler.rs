//! Runtime side of the ACP router: maps session updates to `ThreadEvent`s and
//! asks the user about permission requests.

use std::collections::HashMap;
use std::io::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agent_client_protocol::v1::schema::{PermissionOption, PermissionOptionId, RequestPermissionRequest};
use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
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

/// A permission question handed to the UI host that owns the screen. The
/// host answers on `reply`; dropping it unanswered rejects the request, and
/// the host sees `reply` close when the turn is cancelled first.
pub(super) struct HostPermissionRequest {
    pub(super) agent_label: &'static str,
    pub(super) request: RequestPermissionRequest,
    pub(super) reply: oneshot::Sender<PermissionVerdict>,
}

/// Asks the user about permission requests: on the terminal in line mode, or
/// through the UI host (TUI overlay, desktop interaction). Either way an
/// unanswered question resolves as a rejection after `timeout`.
pub(super) struct PermissionPrompter {
    timeout: Duration,
    backend: PromptBackend,
}

enum PromptBackend {
    Console {
        console: Arc<ConsoleInput>,
        /// One question on screen at a time; concurrent requests queue here.
        asking: tokio::sync::Mutex<()>,
    },
    Host(mpsc::UnboundedSender<HostPermissionRequest>),
}

impl PermissionPrompter {
    pub(super) fn new(console: Arc<ConsoleInput>, timeout: Duration) -> Self {
        Self {
            timeout,
            backend: PromptBackend::Console { console, asking: tokio::sync::Mutex::new(()) },
        }
    }

    pub(super) fn host(requests: mpsc::UnboundedSender<HostPermissionRequest>, timeout: Duration) -> Self {
        Self { timeout, backend: PromptBackend::Host(requests) }
    }

    /// Whether outcomes are reported on the terminal; a UI host shows them
    /// from the permission events instead.
    fn reports_on_terminal(&self) -> bool {
        matches!(self.backend, PromptBackend::Console { .. })
    }

    async fn ask(&self, agent_label: &'static str, request: &RequestPermissionRequest) -> PermissionVerdict {
        match &self.backend {
            PromptBackend::Console { console, asking } => {
                let _asking = asking.lock().await;
                eprint!("{}", render_permission_prompt(agent_label, request));
                let _ = std::io::stderr().flush();
                match tokio::time::timeout(self.timeout, console.fresh_line()).await {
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
            PromptBackend::Host(requests) => {
                let (reply, answer) = oneshot::channel();
                let question = HostPermissionRequest { agent_label, request: request.clone(), reply };
                if requests.send(question).is_err() {
                    return PermissionVerdict::Denied;
                }
                // A host that goes away or never answers rejects the request.
                match tokio::time::timeout(self.timeout, answer).await {
                    Ok(Ok(verdict)) => verdict,
                    Ok(Err(_)) | Err(_) => PermissionVerdict::Denied,
                }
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
        if self.prompter.as_ref().is_none_or(PermissionPrompter::reports_on_terminal) {
            match resolved.decision {
                PermissionDecision::Allow | PermissionDecision::Followup => {}
                PermissionDecision::Deny => eprintln!("Permission rejected."),
                PermissionDecision::Cancelled => eprintln!("Permission request cancelled with the turn."),
            }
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
#[must_use]
pub(super) fn permission_tool_name(request: &RequestPermissionRequest) -> String {
    let fields = &request.tool_call.fields;
    let name = fields
        .title
        .as_deref()
        .or(fields.name.as_deref())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("tool call");
    sanitize_terminal_text(name, PROMPT_FIELD_MAX_CHARS)
}

/// Detail lines for a permission request (its kind and the paths it
/// touches), neutralized for display. Shared by the terminal prompt and the
/// TUI overlay so both show the user the same facts.
#[must_use]
pub(super) fn permission_detail_lines(request: &RequestPermissionRequest) -> Vec<String> {
    let mut lines = Vec::new();
    let fields = &request.tool_call.fields;
    if let Some(kind) = fields.kind.and_then(|kind| serde_json::to_value(kind).ok())
        && let Some(kind) = kind.as_str()
    {
        lines.push(format!("kind: {}", sanitize_terminal_text(kind, PROMPT_FIELD_MAX_CHARS)));
    }
    if let Some(locations) = fields.locations.as_deref().filter(|locations| !locations.is_empty()) {
        let shown: Vec<String> = locations
            .iter()
            .take(PROMPT_MAX_LOCATIONS)
            .map(|location| sanitize_terminal_text(&location.path.to_string_lossy(), PROMPT_FIELD_MAX_CHARS))
            .collect();
        let mut line = format!("paths: {}", shown.join(", "));
        if locations.len() > PROMPT_MAX_LOCATIONS {
            line.push_str(&format!(" (+{} more)", locations.len() - PROMPT_MAX_LOCATIONS));
        }
        lines.push(line);
    }
    lines
}

/// An agent-supplied option label, neutralized for display.
#[must_use]
pub(super) fn permission_option_label(option: &PermissionOption) -> String {
    sanitize_terminal_text(&option.name, PROMPT_FIELD_MAX_CHARS)
}

/// The prompt shown for a permission request. Every agent-supplied string is
/// neutralized: a hostile agent must not be able to restyle or rewrite the
/// question the user answers.
#[must_use]
pub(super) fn render_permission_prompt(agent_label: &str, request: &RequestPermissionRequest) -> String {
    let mut prompt = format!("\n{agent_label} requests permission: {}\n", permission_tool_name(request));
    for line in permission_detail_lines(request) {
        prompt.push_str(&format!("  {line}\n"));
    }
    for (index, option) in request.options.iter().enumerate() {
        prompt.push_str(&format!("  {}) {}\n", index + 1, permission_option_label(option)));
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
