//! Input policy shared by line mode and the TUI host: which lines are VT
//! Code commands, which go to the agent, and the `/help` text.

use agent_client_protocol::v1::schema::AvailableCommand;
use vtcode_commons::sanitizer::sanitize_terminal_text;

const COMMAND_DESCRIPTION_MAX_CHARS: usize = 120;

/// How the REPL treats a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum InputAction {
    /// Send to the agent as a prompt.
    Forward,
    /// VT Code's local `/help`.
    Help,
    /// A `/command` neither VT Code nor the agent offers; never sent.
    Unknown(String),
}

/// VT Code's own commands run locally; a `/command` the agent advertised is
/// forwarded as prompt text; any other `/name` is refused locally so a typo
/// never reaches the agent as a prompt. Text such as `/path/to/file` is not
/// a command and is forwarded.
#[must_use]
pub(super) fn classify_input(input: &str, agent_commands: &[AvailableCommand]) -> InputAction {
    let Some(rest) = input.trim_start().strip_prefix('/') else {
        return InputAction::Forward;
    };
    let name = rest.split_whitespace().next().unwrap_or_default();
    let is_command_name = !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'));
    if !is_command_name {
        return InputAction::Forward;
    }
    if name == "help" {
        return InputAction::Help;
    }
    if agent_commands.iter().any(|command| command.name == name) {
        return InputAction::Forward;
    }
    InputAction::Unknown(name.to_string())
}

pub(super) fn render_help(label: &str, agent_commands: &[AvailableCommand]) -> String {
    let mut help =
        String::from("VT Code commands:\n  /help  show this list\n  /exit  end the session (also /quit, exit, quit)\n");
    if agent_commands.is_empty() {
        help.push_str(&format!("{label} has not advertised any commands.\n"));
        return help;
    }
    help.push_str(&format!("{label} commands (sent to the agent):\n"));
    for command in agent_commands {
        help.push_str(&format!(
            "  /{}  {}\n",
            sanitize_terminal_text(&command.name, 60),
            sanitize_terminal_text(&command.description, COMMAND_DESCRIPTION_MAX_CHARS)
        ));
    }
    help
}
