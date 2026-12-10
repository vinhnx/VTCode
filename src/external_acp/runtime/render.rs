//! Line-mode rendering of a turn's `ThreadEvent`s.
//!
//! Agent text arrives as growing snapshots of an item; the renderer prints
//! only the unseen suffix so streaming reads naturally. Everything the agent
//! supplies is neutralized for the terminal before it is printed.

use std::collections::HashMap;

use vtcode_commons::sanitizer::{sanitize_terminal_block, sanitize_terminal_text};
use vtcode_core::exec::events::{ThreadEvent, ThreadItem, ThreadItemDetails, ToolCallStatus};

/// Tool output lines shown per tool call before the rest are counted.
const TOOL_OUTPUT_MAX_LINES: usize = 12;
const NAME_MAX_CHARS: usize = 120;

#[derive(Debug, Default)]
pub(super) struct TranscriptRenderer {
    /// Bytes of each open agent message already printed.
    printed: HashMap<String, usize>,
    mid_line: bool,
}

/// Item lifecycle stage of an event.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Started,
    Updated,
    Completed,
}

impl TranscriptRenderer {
    /// Text to print for one event; empty when the event shows nothing.
    pub(super) fn render(&mut self, event: &ThreadEvent) -> String {
        let (stage, item) = match event {
            ThreadEvent::ItemStarted(event) => (Stage::Started, &event.item),
            ThreadEvent::ItemUpdated(event) => (Stage::Updated, &event.item),
            ThreadEvent::ItemCompleted(event) => (Stage::Completed, &event.item),
            _ => return String::new(),
        };
        let mut out = String::new();
        match &item.details {
            ThreadItemDetails::AgentMessage(message) => self.render_message(&mut out, item, &message.text, stage),
            ThreadItemDetails::ToolInvocation(invocation) => match stage {
                Stage::Started => {
                    let name = sanitize_terminal_text(&invocation.tool_name, NAME_MAX_CHARS);
                    self.push_block(&mut out, &format!("[tool] {name}\n"));
                }
                Stage::Completed if invocation.status == ToolCallStatus::Failed => {
                    let name = sanitize_terminal_text(&invocation.tool_name, NAME_MAX_CHARS);
                    self.push_block(&mut out, &format!("[tool] {name} failed\n"));
                }
                Stage::Updated | Stage::Completed => {}
            },
            ThreadItemDetails::ToolOutput(output) if stage == Stage::Completed => {
                self.push_block(&mut out, &tool_output_excerpt(&output.output));
            }
            ThreadItemDetails::Plan(plan) if stage == Stage::Completed => {
                self.push_block(&mut out, &format!("Plan:\n{}\n", sanitize_terminal_block(&plan.text)));
            }
            ThreadItemDetails::Error(error) if stage == Stage::Completed => {
                self.push_block(&mut out, &format!("error: {}\n", sanitize_terminal_block(&error.message)));
            }
            _ => {}
        }
        out
    }

    fn render_message(&mut self, out: &mut String, item: &ThreadItem, text: &str, stage: Stage) {
        let printed = self.printed.get(&item.id).copied().unwrap_or(0);
        if text.len() > printed && text.is_char_boundary(printed) {
            let delta = sanitize_terminal_block(&text[printed..]);
            self.push(out, &delta);
            self.printed.insert(item.id.clone(), text.len());
        }
        if stage == Stage::Completed {
            self.printed.remove(&item.id);
            if self.mid_line {
                self.push(out, "\n");
            }
        }
    }

    /// Print a block on its own lines.
    fn push_block(&mut self, out: &mut String, block: &str) {
        if self.mid_line {
            self.push(out, "\n");
        }
        self.push(out, block);
    }

    fn push(&mut self, out: &mut String, text: &str) {
        if let Some(last) = text.chars().last() {
            self.mid_line = last != '\n';
        }
        out.push_str(text);
    }

    /// Finish the turn on a fresh line.
    pub(super) fn finish(&mut self) -> String {
        self.printed.clear();
        if std::mem::take(&mut self.mid_line) {
            "\n".to_string()
        } else {
            String::new()
        }
    }
}

fn tool_output_excerpt(output: &str) -> String {
    tool_output_lines(output)
        .into_iter()
        .map(|line| format!("  | {line}\n"))
        .collect()
}

/// The first lines of a tool's output, neutralized, with a count of the rest.
#[must_use]
pub(super) fn tool_output_lines(output: &str) -> Vec<String> {
    let lines: Vec<&str> = output.lines().collect();
    let mut shown: Vec<String> = lines
        .iter()
        .take(TOOL_OUTPUT_MAX_LINES)
        .map(|line| sanitize_terminal_block(line))
        .collect();
    if lines.len() > TOOL_OUTPUT_MAX_LINES {
        shown.push(format!("... {} more lines", lines.len() - TOOL_OUTPUT_MAX_LINES));
    }
    shown
}
