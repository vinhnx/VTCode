//! ACP `session/update` to VT Code `ThreadEvent` mapping.
//!
//! Streaming text, reasoning and tool items go through the shared
//! [`SharedLifecycleEmitter`] so item ids and started/updated/completed
//! semantics match the native runtime. Session metadata (title, mode, config
//! options, commands, context usage) is captured for the runtime to display.
//!
//! The v1 `SessionUpdate` enum has no catch-all variant, so an update that
//! fails typed parsing (an unknown `sessionUpdate`, or a malformed known one)
//! is logged at debug level and skipped; it never fails the turn.

use agent_client_protocol::schema::MaybeUndefined;
use agent_client_protocol::v1::schema::{
    AvailableCommand, ContentBlock, Plan, PlanEntryStatus, SessionConfigOption, SessionUpdate, ToolCall,
    ToolCallContent, ToolCallStatus as AcpToolCallStatus, ToolCallUpdate,
};
use serde_json::Value;
use vtcode_core::core::agent::events::{SharedLifecycleEmitter, tool_output_completed_event};
use vtcode_core::exec::events::{
    ItemCompletedEvent, PlanItem, ThreadEvent, ThreadItem, ThreadItemDetails, ToolCallStatus, ToolOutcome,
};

const LOG_TARGET: &str = "vtcode.external_acp.events";

/// Session metadata reported by the agent outside the transcript.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct SessionMetadata {
    pub(crate) title: Option<String>,
    pub(crate) current_mode: Option<String>,
    pub(crate) config_options: Vec<SessionConfigOption>,
    /// Latest snapshot; each `available_commands_update` replaces it.
    pub(crate) available_commands: Vec<AvailableCommand>,
    /// Context window usage as `(used, size)` tokens.
    pub(crate) context_usage: Option<(u64, u64)>,
}

/// Stateful mapper for one ACP session.
#[derive(Debug, Default)]
pub(crate) struct SessionUpdateMapper {
    lifecycle: SharedLifecycleEmitter,
    metadata: SessionMetadata,
    /// Drop transcript updates (but keep metadata) while an agent replays a
    /// loaded session whose history VT Code already shows from its archive.
    suppress_transcript: bool,
    /// Ordered output; lifecycle events are moved here before any event built
    /// outside the emitter so ordering is preserved.
    events: Vec<ThreadEvent>,
}

impl SessionUpdateMapper {
    #[must_use]
    pub(crate) fn metadata(&self) -> &SessionMetadata {
        &self.metadata
    }

    pub(crate) fn set_suppress_transcript(&mut self, suppress: bool) {
        self.suppress_transcript = suppress;
    }

    /// Record metadata returned by `session/new`, `session/load` or
    /// `session/resume`.
    pub(crate) fn seed_session_state(
        &mut self,
        current_mode: Option<String>,
        config_options: Option<Vec<SessionConfigOption>>,
    ) {
        if current_mode.is_some() {
            self.metadata.current_mode = current_mode;
        }
        if let Some(config_options) = config_options {
            self.metadata.config_options = config_options;
        }
    }

    /// Map the `update` object of one `session/update` notification.
    pub(crate) fn apply(&mut self, update: Value) -> Vec<ThreadEvent> {
        let tag = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or("<missing>")
            .to_string();
        let update = match serde_json::from_value::<SessionUpdate>(update) {
            Ok(update) => update,
            Err(error) => {
                tracing::debug!(target: LOG_TARGET, session_update = %tag, %error, "skipping unrecognized session update");
                return Vec::new();
            }
        };
        self.apply_typed(update);
        self.take_events()
    }

    /// Close every open item when the prompt turn ends. A cancelled or failed
    /// turn completes still-running tool calls as failed.
    pub(crate) fn finish_turn(&mut self, tools_succeeded: bool) -> Vec<ThreadEvent> {
        let status = if tools_succeeded {
            ToolCallStatus::Completed
        } else {
            ToolCallStatus::Failed
        };
        self.lifecycle.complete_open_items_with_tool_status(status);
        self.take_events()
    }

    fn take_events(&mut self) -> Vec<ThreadEvent> {
        self.events.extend(self.lifecycle.drain_events());
        std::mem::take(&mut self.events)
    }

    fn apply_typed(&mut self, update: SessionUpdate) {
        match update {
            SessionUpdate::AgentMessageChunk(chunk) if !self.suppress_transcript => {
                let _ = self.lifecycle.complete_reasoning_stream();
                if self.lifecycle.append_assistant_delta(&content_text(&chunk.content)) {
                    let _ = self.lifecycle.emit_assistant_snapshot(None);
                }
            }
            SessionUpdate::AgentThoughtChunk(chunk) if !self.suppress_transcript => {
                if self.lifecycle.append_reasoning_delta(&content_text(&chunk.content)) {
                    let _ = self.lifecycle.emit_reasoning_snapshot(None);
                }
            }
            SessionUpdate::ToolCall(call) if !self.suppress_transcript => self.start_tool(call),
            SessionUpdate::ToolCallUpdate(update) if !self.suppress_transcript => self.update_tool(update),
            SessionUpdate::Plan(plan) if !self.suppress_transcript => self.emit_plan(&plan),
            SessionUpdate::AvailableCommandsUpdate(update) => {
                self.metadata.available_commands = update.available_commands;
            }
            SessionUpdate::CurrentModeUpdate(update) => {
                self.metadata.current_mode = Some(update.current_mode_id.to_string());
            }
            SessionUpdate::ConfigOptionUpdate(update) => self.metadata.config_options = update.config_options,
            SessionUpdate::SessionInfoUpdate(update) => match update.title {
                MaybeUndefined::Value(title) => self.metadata.title = Some(title),
                MaybeUndefined::Null => self.metadata.title = None,
                MaybeUndefined::Undefined => {}
            },
            SessionUpdate::UsageUpdate(update) => self.metadata.context_usage = Some((update.used, update.size)),
            // Live user input is already on screen; replayed user chunks and
            // suppressed transcript updates are intentionally dropped.
            SessionUpdate::UserMessageChunk(_)
            | SessionUpdate::AgentMessageChunk(_)
            | SessionUpdate::AgentThoughtChunk(_)
            | SessionUpdate::ToolCall(_)
            | SessionUpdate::ToolCallUpdate(_)
            | SessionUpdate::Plan(_) => {}
            other => {
                tracing::debug!(target: LOG_TARGET, update = ?other, "ignoring session update without a v1 mapping");
            }
        }
    }

    fn start_tool(&mut self, call: ToolCall) {
        self.lifecycle.complete_open_text_items();
        let call_id = call.tool_call_id.to_string();
        let name = call.name.filter(|name| !name.trim().is_empty()).unwrap_or(call.title);
        let _ = self.lifecycle.start_tool_call(&call_id, Some(name), None);
        if let Some(input) = call.raw_input.as_ref() {
            let _ = self
                .lifecycle
                .sync_tool_call_arguments(&call_id, &input.to_string(), None, None);
        }
        self.finish_tool_if_terminal(&call_id, call.status, &call.content);
    }

    fn update_tool(&mut self, update: ToolCallUpdate) {
        let call_id = update.tool_call_id.to_string();
        let fields = update.fields;
        if self.lifecycle.tool_call_item_id(&call_id).is_none() {
            // An update for a call this mapper never saw started (for example
            // after suppressed replay): open it so its outcome is visible.
            self.lifecycle.complete_open_text_items();
            let name = fields
                .name
                .clone()
                .or_else(|| fields.title.clone())
                .unwrap_or_else(|| call_id.clone());
            let _ = self.lifecycle.start_tool_call(&call_id, Some(name), None);
        }
        if let Some(input) = fields.raw_input.as_ref() {
            let _ = self
                .lifecycle
                .sync_tool_call_arguments(&call_id, &input.to_string(), None, None);
        }
        if let Some(status) = fields.status {
            self.finish_tool_if_terminal(&call_id, status, fields.content.as_deref().unwrap_or_default());
        }
    }

    fn finish_tool_if_terminal(&mut self, call_id: &str, status: AcpToolCallStatus, content: &[ToolCallContent]) {
        let (status, outcome) = match status {
            AcpToolCallStatus::Completed => (ToolCallStatus::Completed, ToolOutcome::Success),
            AcpToolCallStatus::Failed => (ToolCallStatus::Failed, ToolOutcome::Error),
            _ => return,
        };
        let Some(item_id) = self.lifecycle.tool_call_item_id(call_id).map(str::to_owned) else {
            return;
        };
        let _ = self.lifecycle.complete_tool_call(call_id, status.clone(), Some(outcome));
        let output = tool_content_text(content);
        if !output.is_empty() {
            let event = tool_output_completed_event(item_id, Some(call_id), status, None, None, output, Vec::new());
            self.pending_extra(event);
        }
    }

    fn emit_plan(&mut self, plan: &Plan) {
        let text = plan
            .entries
            .iter()
            .map(|entry| {
                let mark = match entry.status {
                    PlanEntryStatus::Completed => "[x]",
                    PlanEntryStatus::InProgress => "[~]",
                    _ => "[ ]",
                };
                format!("{mark} {}", entry.content)
            })
            .collect::<Vec<_>>()
            .join("\n");
        let event = ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem {
                context: None,
                id: self.lifecycle.next_item_id(),
                details: ThreadItemDetails::Plan(PlanItem { text }),
            },
        });
        self.pending_extra(event);
    }

    /// Queue an event built outside the lifecycle emitter, after the events the
    /// emitter already holds, so ordering is preserved on drain.
    fn pending_extra(&mut self, event: ThreadEvent) {
        self.events.extend(self.lifecycle.drain_events());
        self.events.push(event);
    }
}

/// Render a content block as transcript text. Non-text blocks become a short
/// marker naming the resource rather than being dropped silently.
fn content_text(content: &ContentBlock) -> String {
    match content {
        ContentBlock::Text(text) => text.text.clone(),
        ContentBlock::ResourceLink(link) => format!("[{}]({})", link.name, link.uri),
        ContentBlock::Image(_) => "[image]".to_string(),
        ContentBlock::Audio(_) => "[audio]".to_string(),
        ContentBlock::Resource(_) => "[embedded resource]".to_string(),
        _ => "[unsupported content]".to_string(),
    }
}

fn tool_content_text(content: &[ToolCallContent]) -> String {
    content
        .iter()
        .map(|item| match item {
            ToolCallContent::Content(block) => content_text(&block.content),
            ToolCallContent::Diff(diff) => format!("edited {}", diff.path.display()),
            ToolCallContent::Terminal(terminal) => format!("[terminal {}]", terminal.terminal_id),
            _ => "[unsupported tool content]".to_string(),
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests;
