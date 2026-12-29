//! The viewer's rows for a delegated subagent: its task, what it said, and each
//! tool call with its arguments and output.
//!
//! The child publishes its history before every request and every tool call, so a
//! call without a result is the one that runs now. Only text that still streams
//! has to come from the child's events.

use std::hash::{Hash, Hasher};
use std::path::Path;

use anyhow::Result;
use hashbrown::{HashMap, HashSet};
use serde_json::Value;
use vtcode_commons::formatting::compact_reasoning_text;
use vtcode_commons::preview::{excerpt_text_lines_with_limit, format_hidden_lines_summary, truncate_with_ellipsis};
use vtcode_core::llm::provider as uni;
use vtcode_core::subagents::{SubagentController, SubagentStatus};
use vtcode_core::utils::style_helpers::{ColorPalette, render_styled};
use vtcode_core::{ThreadEvent, ThreadItemDetails};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

use super::super::resume_render::is_persisted_request_context;
use super::process::{readable_output, redacted};
use super::render_note;
use crate::agent::runloop::tool_output::push_tree_prefix;
use crate::agent::runloop::unified::tool_summary::{ToolSummaryRenderContext, render_expanded_tool_call_summary};

/// Newest history messages rendered. Older ones collapse into one notice so a
/// long child never makes each refresh re-render its whole history.
pub(super) const MAX_VIEWER_MESSAGES: usize = 400;
/// Rows of one tool result, and how many of them come from its start.
const MAX_OUTPUT_ROWS: usize = 12;
const OUTPUT_HEAD_ROWS: usize = 5;
/// Widest output row kept, so one minified line cannot fill the viewer.
const MAX_OUTPUT_WIDTH: usize = 400;

pub(super) struct ChildView {
    pub(super) status: SubagentStatus,
    pub(super) messages: Vec<uni::Message>,
    pub(super) streaming: Vec<Streaming>,
    pub(super) error: Option<String>,
}

/// Text the child is still writing.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) enum Streaming {
    Reasoning(String),
    Reply(String),
}

/// What a re-render depends on. History only grows or is replaced as a whole, so
/// its length and its last message stand for it.
impl Hash for ChildView {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(&self.status).hash(state);
        self.messages.len().hash(state);
        if let Some(last) = self.messages.last() {
            last.content.as_text().hash(state);
            last.tool_calls.as_ref().map(Vec::len).hash(state);
        }
        self.streaming.hash(state);
        self.error.hash(state);
    }
}

impl ChildView {
    pub(super) async fn load(controller: &SubagentController, id: &str) -> Result<Self> {
        let entry = controller.status_for(id).await?;
        // A child has no thread to read until it starts.
        let thread = controller.snapshot_for_thread(id).await.ok();
        let (messages, streaming) = thread
            .map(|thread| (thread.snapshot.messages, streaming_text(&thread.recent_events)))
            .unwrap_or_default();
        Ok(Self {
            status: entry.status,
            messages,
            streaming: if entry.status.is_terminal() {
                Vec::new()
            } else {
                streaming
            },
            error: entry.error,
        })
    }

    pub(super) fn is_closed(&self) -> bool {
        self.status == SubagentStatus::Closed
    }

    pub(super) fn is_live(&self) -> bool {
        !self.status.is_terminal()
    }

    pub(super) fn render(&self, renderer: &mut AnsiRenderer, workspace: &Path) -> Result<()> {
        let hidden = self.messages.len().saturating_sub(MAX_VIEWER_MESSAGES);
        if hidden > 0 {
            render_note(renderer, &format!("{hidden} earlier messages are not shown."))?;
        }
        let messages = &self.messages[hidden..];
        let results: HashMap<&str, &uni::Message> = messages
            .iter()
            .filter(|message| message.role == uni::MessageRole::Tool)
            .filter_map(|message| Some((message.tool_call_id.as_deref()?, message)))
            .collect();
        let mut shown_calls = HashSet::new();

        for message in messages.iter().filter(|message| !is_persisted_request_context(message)) {
            let text = message.content.as_text();
            let text = text.trim();
            match message.role {
                uni::MessageRole::User => render_block(renderer, MessageStyle::User, text)?,
                uni::MessageRole::System => {}
                uni::MessageRole::Assistant => {
                    render_reasoning(renderer, message.reasoning.as_deref().unwrap_or_default())?;
                    render_block(renderer, MessageStyle::Response, text)?;
                    for call in message.tool_calls.iter().flatten() {
                        shown_calls.insert(call.id.as_str());
                        let result = results.get(call.id.as_str()).copied();
                        self.render_call(renderer, workspace, call, result)?;
                    }
                }
                // Its call rendered it, unless that call is among the hidden
                // or compacted messages.
                uni::MessageRole::Tool => {
                    if message.tool_call_id.as_deref().is_none_or(|id| !shown_calls.contains(id)) {
                        render_output(renderer, &ToolResult::parse(text).text)?;
                    }
                }
            }
        }

        for item in &self.streaming {
            match item {
                Streaming::Reasoning(text) => render_reasoning(renderer, text)?,
                Streaming::Reply(text) => render_block(renderer, MessageStyle::Response, text)?,
            }
        }
        if self.messages.is_empty() && self.streaming.is_empty() && self.is_live() {
            render_note(renderer, "Starting…")?;
        }
        if let Some(error) = self.error.as_deref().map(str::trim).filter(|error| !error.is_empty()) {
            render_note(renderer, "")?;
            render_note(renderer, &format!("Failed: {}", redacted(error)))?;
        }
        Ok(())
    }

    fn render_call(
        &self,
        renderer: &mut AnsiRenderer,
        workspace: &Path,
        call: &uni::ToolCall,
        result: Option<&uni::Message>,
    ) -> Result<()> {
        let palette = ColorPalette::default();
        let (name, arguments) = call
            .function
            .as_ref()
            .map_or(("tool", ""), |function| (function.name.as_str(), function.arguments.as_str()));
        let arguments = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let result = result.map(|message| ToolResult::parse(message.content.as_text().trim()));
        let color = match &result {
            Some(result) if result.failed => palette.error,
            Some(_) => palette.success,
            None => palette.info,
        };
        let context = ToolSummaryRenderContext { workspace_root: Some(workspace) };
        render_expanded_tool_call_summary(renderer, name, &arguments, None, &context, color)?;
        match result {
            Some(result) => render_output(renderer, &result.text),
            None if self.is_live() => render_output(renderer, "running…"),
            None => render_output(renderer, "stopped before it finished"),
        }
    }
}

/// The readable part of a tool result. Tools answer with JSON whose fields hold
/// the output, or with plain text.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ToolResult {
    pub(super) text: String,
    pub(super) failed: bool,
}

impl ToolResult {
    pub(super) fn parse(content: &str) -> Self {
        let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(content) else {
            return Self { text: readable_output(content), failed: false };
        };
        let field = |name: &str| fields.get(name).and_then(Value::as_str).filter(|text| !text.trim().is_empty());
        let error = field("error").or_else(|| {
            fields
                .get("error")
                .and_then(|error| error.get("message"))
                .and_then(Value::as_str)
        });
        let exit_code = fields.get("exit_code").and_then(Value::as_i64).filter(|code| *code != 0);

        let mut parts = Vec::new();
        parts.extend(error.map(|error| format!("Error: {error}")));
        parts.extend(
            ["output", "stdout", "stderr", "content", "message"]
                .into_iter()
                .filter_map(field)
                .map(String::from),
        );
        if parts.is_empty() && exit_code.is_none() && !fields.contains_key("exit_code") {
            // An unknown shape is still the tool's answer.
            parts.push(serde_json::to_string_pretty(&fields).unwrap_or_else(|_| content.to_string()));
        }
        parts.extend(exit_code.map(|code| format!("Exit code: {code}")));
        Self {
            text: readable_output(&parts.join("\n")),
            failed: error.is_some() || exit_code.is_some(),
        }
    }
}

fn render_block(renderer: &mut AnsiRenderer, style: MessageStyle, text: &str) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    renderer.line(style, text)?;
    renderer.line(MessageStyle::Info, "")
}

fn render_reasoning(renderer: &mut AnsiRenderer, text: &str) -> Result<()> {
    render_block(renderer, MessageStyle::Reasoning, compact_reasoning_text(text).trim())
}

/// Output rows below their call: the first ones and the last ones.
fn render_output(renderer: &mut AnsiRenderer, text: &str) -> Result<()> {
    let excerpt = excerpt_text_lines_with_limit(text, MAX_OUTPUT_ROWS, OUTPUT_HEAD_ROWS);
    let hidden = (excerpt.hidden_count > 0).then(|| format_hidden_lines_summary(excerpt.hidden_count));
    let rows = excerpt
        .head
        .iter()
        .copied()
        .chain(hidden.as_deref())
        .chain(excerpt.tail.iter().copied());

    let palette = ColorPalette::default();
    for (index, row) in rows.enumerate() {
        let mut line = String::new();
        if index == 0 {
            push_tree_prefix(&mut line, &palette);
        } else {
            line.push_str("    ");
        }
        line.push_str(&render_styled(&truncate_with_ellipsis(row, MAX_OUTPUT_WIDTH, "…"), palette.muted, None));
        renderer.line(MessageStyle::Info, &line)?;
    }
    Ok(())
}

/// The reply and reasoning items that started and did not complete.
pub(super) fn streaming_text(events: &[ThreadEvent]) -> Vec<Streaming> {
    let mut open: Vec<(&str, Streaming)> = Vec::new();
    for event in events {
        let (item, completed) = match event {
            ThreadEvent::ItemStarted(event) => (&event.item, false),
            ThreadEvent::ItemUpdated(event) => (&event.item, false),
            ThreadEvent::ItemCompleted(event) => (&event.item, true),
            _ => continue,
        };
        let text = match &item.details {
            ThreadItemDetails::AgentMessage(message) => Streaming::Reply(message.text.trim().to_string()),
            ThreadItemDetails::Reasoning(reasoning) if reasoning.diagnostic.is_none() => {
                Streaming::Reasoning(reasoning.text.trim().to_string())
            }
            _ => continue,
        };
        let position = open.iter().position(|(id, _)| *id == item.id);
        match (position, completed) {
            (Some(position), true) => {
                open.remove(position);
            }
            (Some(position), false) => open[position].1 = text,
            (None, true) => {}
            (None, false) => open.push((&item.id, text)),
        }
    }
    open.into_iter().map(|(_, text)| text).collect()
}
