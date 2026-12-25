//! Paints an external agent's `ThreadEvent`s into the inline transcript and
//! forwards the same events to a desktop live stream, so the TUI, VT Code
//! Desktop and the session log read one contract.
//!
//! Agent text is untrusted: it is neutralized (`sanitize_terminal_block`)
//! before the markdown renderer sees it, the renderer strips any remaining
//! ANSI, and nothing here opens links or renders images.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use vtcode_commons::sanitizer::{sanitize_terminal_block, sanitize_terminal_text};
use vtcode_core::exec::events::{
    PermissionDecision, ThreadEvent, ThreadItemDetails, ToolCallStatus, VersionedThreadEvent,
};
use vtcode_desktop_protocol::LiveEventSender;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineHandle;

use crate::agent::runloop::unified::HarnessEventEmitter;

use super::super::render::tool_output_lines;
use super::super::turn::TurnObserver;

const NAME_MAX_CHARS: usize = 120;

/// How much of one streamed agent message is on screen.
#[derive(Debug, Default, Clone, Copy)]
struct MessageStream {
    /// Bytes of the message text already committed above the live block.
    committed: usize,
    /// Bytes of the message text seen so far.
    seen: usize,
    /// Transcript lines the live block occupies.
    lines: usize,
}

/// Message text that must accumulate before the log records it again.
const LOG_MIN_GROWTH_BYTES: usize = 1024;
/// A recorded message must also grow by one part in this many.
const LOG_GROWTH_DIVISOR: usize = 8;

/// Decides which growing-message snapshots the session event log records.
///
/// An agent sends one update per chunk and each event repeats the whole
/// message, so recording them all writes quadratic bytes. Recording follows
/// the same growth rule as VT Code's own streams, and the completed item
/// always records the full text.
#[derive(Debug, Default)]
struct LogCadence {
    /// Recorded text length by item id.
    recorded: HashMap<String, usize>,
}

impl LogCadence {
    fn should_record(&mut self, event: &ThreadEvent) -> bool {
        match event {
            ThreadEvent::ItemUpdated(updated) => {
                let length = match &updated.item.details {
                    ThreadItemDetails::AgentMessage(message) => message.text.len(),
                    ThreadItemDetails::Reasoning(reasoning) => reasoning.text.len(),
                    _ => return true,
                };
                let recorded = self.recorded.entry(updated.item.id.clone()).or_default();
                let step = LOG_MIN_GROWTH_BYTES.max(*recorded / LOG_GROWTH_DIVISOR);
                let due = length.saturating_sub(*recorded) >= step;
                if due {
                    *recorded = length;
                }
                due
            }
            ThreadEvent::ItemCompleted(completed) => {
                let _finished = self.recorded.remove(&completed.item.id);
                true
            }
            _ => true,
        }
    }
}

/// Item lifecycle stage of an event.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Started,
    Updated,
    Completed,
}

pub(super) struct Painter {
    renderer: AnsiRenderer,
    live: Option<LiveEventSender>,
    /// Canonical session event log sink. Set once the session exists; events
    /// are recorded before they reach the desktop stream, in the same order
    /// the unified runloop persists them, at the pace `log_cadence` allows.
    log: Option<HarnessEventEmitter>,
    log_cadence: LogCadence,
    /// Open agent messages by item id.
    streams: HashMap<String, MessageStream>,
}

impl Painter {
    pub(super) fn new(handle: InlineHandle, live: Option<LiveEventSender>) -> Self {
        Self {
            renderer: AnsiRenderer::with_inline_ui(handle, Default::default()),
            live,
            log: None,
            log_cadence: LogCadence::default(),
            streams: HashMap::new(),
        }
    }

    /// Start recording published events into the session event log.
    pub(super) fn set_log_emitter(&mut self, emitter: HarnessEventEmitter) {
        self.log = Some(emitter);
    }

    /// Take the event log sink back for finalization at session end.
    pub(super) fn take_log_emitter(&mut self) -> Option<HarnessEventEmitter> {
        self.log.take()
    }

    /// Paint `event` and forward it to the live stream.
    pub(super) fn event(&mut self, event: &ThreadEvent) {
        self.publish(event);
        self.paint(event);
    }

    /// Record an event in the session event log and forward it to the live
    /// stream. A log failure is reported but does not fail the vendor turn:
    /// the archive and transcript still carry the conversation.
    pub(super) fn publish(&mut self, event: &ThreadEvent) {
        if let Some(log) = &self.log
            && self.log_cadence.should_record(event)
            && let Err(error) = log.emit(event.clone())
        {
            tracing::warn!(target: "vtcode.external_acp.host", %error, "failed to record event in session event log");
        }
        if let Some(live) = &self.live
            && live.publish(VersionedThreadEvent::new(event.clone())).is_err()
        {
            tracing::debug!(target: "vtcode.external_acp.host", "desktop live stream closed");
        }
    }

    /// One entry for the user; it may span several lines. Errors and
    /// warnings become diagnostics (first line as the summary).
    pub(super) fn line(&mut self, style: MessageStyle, text: &str) {
        self.seal_streams();
        if let Err(error) = self.renderer.line(style, text) {
            tracing::debug!(target: "vtcode.external_acp.host", %error, "failed to paint a transcript line");
        }
    }

    fn paint(&mut self, event: &ThreadEvent) {
        match event {
            ThreadEvent::ItemStarted(started) => {
                self.paint_item(&started.item.id, &started.item.details, Stage::Started);
            }
            ThreadEvent::ItemUpdated(updated) => {
                self.paint_item(&updated.item.id, &updated.item.details, Stage::Updated);
            }
            ThreadEvent::ItemCompleted(completed) => {
                self.paint_item(&completed.item.id, &completed.item.details, Stage::Completed);
            }
            ThreadEvent::PermissionResolved(resolved) => match resolved.decision {
                PermissionDecision::Deny => self.line(MessageStyle::Info, "Permission rejected."),
                PermissionDecision::Cancelled => {
                    self.line(MessageStyle::Info, "Permission request cancelled with the turn.");
                }
                PermissionDecision::Allow | PermissionDecision::Followup => {}
            },
            _ => {}
        }
    }

    fn paint_item(&mut self, id: &str, details: &ThreadItemDetails, stage: Stage) {
        let completed = stage == Stage::Completed;
        match details {
            ThreadItemDetails::AgentMessage(message) => self.stream_message(id, &message.text, completed),
            ThreadItemDetails::ToolInvocation(invocation) => {
                let name = sanitize_terminal_text(&invocation.tool_name, NAME_MAX_CHARS);
                match stage {
                    Stage::Started => self.line(MessageStyle::Tool, &name),
                    Stage::Completed if invocation.status == ToolCallStatus::Failed => {
                        self.line(MessageStyle::ToolError, &format!("{name} failed"));
                    }
                    Stage::Updated | Stage::Completed => {}
                }
            }
            ThreadItemDetails::ToolOutput(output) if completed => {
                // One block: the renderer fences each call as its own code block.
                let excerpt = tool_output_lines(&output.output).join("\n");
                if !excerpt.is_empty() {
                    self.line(MessageStyle::ToolOutput, &excerpt);
                }
            }
            ThreadItemDetails::Plan(plan) if completed => {
                self.line(MessageStyle::Info, &format!("Plan:\n{}", sanitize_terminal_block(&plan.text)));
            }
            ThreadItemDetails::Error(error) if completed => {
                self.line(MessageStyle::Error, &sanitize_terminal_block(&error.message));
            }
            _ => {}
        }
    }

    /// Re-render the live block of a growing message. Text another line
    /// interrupted stays committed above; only the rest is re-rendered.
    fn stream_message(&mut self, id: &str, text: &str, completed: bool) {
        let mut stream = self.streams.get(id).copied().unwrap_or_default();
        if text.len() >= stream.committed && text.is_char_boundary(stream.committed) {
            let block = sanitize_terminal_block(&text[stream.committed..]);
            if !block.trim().is_empty() || stream.lines > 0 {
                match self.renderer.stream_markdown_response(&block, stream.lines) {
                    Ok(lines) => stream.lines = lines,
                    Err(error) => {
                        tracing::debug!(target: "vtcode.external_acp.host", %error, "failed to stream agent text");
                    }
                }
            }
            stream.seen = text.len();
        }
        if completed {
            self.streams.remove(id);
        } else {
            self.streams.insert(id.to_string(), stream);
        }
    }

    /// Freeze every live message block before another line is painted below
    /// it; later text of those messages starts a new block.
    fn seal_streams(&mut self) {
        for stream in self.streams.values_mut() {
            stream.committed = stream.seen;
            stream.lines = 0;
        }
    }

    /// Forget open messages at the end of a turn.
    pub(super) fn finish_turn(&mut self) {
        self.streams.clear();
    }
}

/// [`TurnObserver`] over a shared painter, so the host can paint its own
/// lines while a turn holds the observer.
pub(super) struct SharedPainter(pub(super) Arc<Mutex<Painter>>);

impl SharedPainter {
    pub(super) fn with<T>(&self, paint: impl FnOnce(&mut Painter) -> T) -> T {
        paint(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl TurnObserver for SharedPainter {
    fn event(&mut self, event: &ThreadEvent) {
        self.with(|painter| painter.event(event));
    }

    fn notice(&mut self, notice: &str) {
        self.with(|painter| painter.line(MessageStyle::Warning, notice));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_core::exec::events::{AgentMessageItem, ItemCompletedEvent, ItemUpdatedEvent, ThreadItem};

    fn message(length: usize) -> ThreadItem {
        ThreadItem {
            id: "message".to_owned(),
            context: None,
            details: ThreadItemDetails::AgentMessage(AgentMessageItem { text: "x".repeat(length) }),
        }
    }

    #[test]
    fn log_records_a_growing_message_in_linear_bytes_and_always_its_end() {
        let mut cadence = LogCadence::default();
        let update = |length| ThreadEvent::ItemUpdated(ItemUpdatedEvent { item: message(length) });
        assert!(!cadence.should_record(&update(1023)));
        assert!(cadence.should_record(&update(1024)));

        let total = 80_000;
        let recorded: usize = (1025..=total)
            .step_by(25)
            .filter(|length| cadence.should_record(&update(*length)))
            .sum();
        assert!(recorded < total * 10, "recorded {recorded} bytes for {total}");
        assert!(cadence.should_record(&ThreadEvent::ItemCompleted(ItemCompletedEvent { item: message(total) })));
        assert!(cadence.recorded.is_empty(), "a finished message is forgotten");
    }
}
