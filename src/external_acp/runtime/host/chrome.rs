//! Session chrome: the slash palette and the input status line, both drawn
//! from the agent's latest session metadata.

use agent_client_protocol::v1::schema::AvailableCommand;
use vtcode_commons::sanitizer::sanitize_terminal_text;
use vtcode_commons::ui_protocol::SlashCommandItem;

use crate::external_acp::events::SessionMetadata;
use crate::harness_session::should_exit_session;

/// Commands VT Code handles itself, shown first in the slash palette.
const LOCAL_COMMANDS: [(&str, &str); 2] = [("help", "List commands"), ("exit", "End the session")];
const PALETTE_DESCRIPTION_MAX_CHARS: usize = 100;
const STATUS_FIELD_MAX_CHARS: usize = 60;

/// The slash palette: VT Code's own commands, then the agent's, each
/// description naming who handles it. An agent command that shadows a VT
/// Code command is left out; VT Code would handle it locally anyway.
#[must_use]
pub(super) fn slash_palette(agent_label: &str, agent_commands: &[AvailableCommand]) -> Vec<SlashCommandItem> {
    let mut items: Vec<SlashCommandItem> = LOCAL_COMMANDS
        .iter()
        .map(|(name, description)| SlashCommandItem::new(*name, format!("VT Code: {description}")))
        .collect();
    for command in agent_commands {
        if should_exit_session(&format!("/{}", command.name)) || command.name == "help" {
            continue;
        }
        items.push(SlashCommandItem::new(
            sanitize_terminal_text(&command.name, 60),
            format!("{agent_label}: {}", sanitize_terminal_text(&command.description, PALETTE_DESCRIPTION_MAX_CHARS)),
        ));
    }
    items
}

fn compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000 {
        format!("{}k", tokens / 1_000)
    } else {
        tokens.to_string()
    }
}

/// The status line: agent, mode and title on the left, context usage on
/// the right. Agent-supplied fields are neutralized and capped.
#[must_use]
pub(super) fn status_line(agent_label: &str, metadata: &SessionMetadata) -> (String, Option<String>) {
    let mut left = vec![agent_label.to_string()];
    if let Some(mode) = metadata.current_mode.as_deref() {
        left.push(format!("mode: {}", sanitize_terminal_text(mode, STATUS_FIELD_MAX_CHARS)));
    }
    if let Some(title) = metadata.title.as_deref().filter(|title| !title.trim().is_empty()) {
        left.push(sanitize_terminal_text(title, STATUS_FIELD_MAX_CHARS));
    }
    let right = metadata
        .context_usage
        .map(|(used, size)| format!("context {}/{}", compact_tokens(used), compact_tokens(size)));
    (left.join(" | "), right)
}
