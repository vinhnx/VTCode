use std::sync::LazyLock;

use crate::command_skills::command_skill_specs;
use vtcode_commons::terminal_detection::TerminalType;

/// Metadata describing a slash command supported by the chat interface.
#[derive(Clone, Copy, Debug)]
pub struct SlashCommandInfo {
    /// Command name typed after the `/` prefix (e.g. `"compact"`).
    pub name: &'static str,
    /// Short human-readable description shown in autocomplete.
    pub description: &'static str,
    /// Catalog category used to hide commands that only apply to terminals.
    pub category: &'static str,
    /// Unlisted names that run the same command (e.g. `"settings"`).
    pub aliases: &'static [&'static str],
}

/// Collection of slash command definitions in the order they should be displayed.
static SLASH_COMMANDS: LazyLock<Vec<SlashCommandInfo>> = LazyLock::new(|| {
    command_skill_specs()
        .iter()
        .map(|spec| SlashCommandInfo {
            name: spec.slash_name,
            description: spec.description,
            category: spec.category(),
            aliases: spec.aliases(),
        })
        .collect()
});

fn detected_terminal_for_visibility() -> TerminalType {
    TerminalType::detect().unwrap_or(TerminalType::Unknown)
}

fn command_visible_for_terminal(command: &SlashCommandInfo, terminal: TerminalType) -> bool {
    command.name != "terminal-setup" || terminal.should_offer_terminal_setup()
}

/// Return all slash commands visible for the auto-detected terminal.
pub fn visible_commands() -> Vec<&'static SlashCommandInfo> {
    visible_commands_for_terminal(detected_terminal_for_visibility())
}

/// Return slash commands visible for the given terminal type.
fn visible_commands_for_terminal(terminal: TerminalType) -> Vec<&'static SlashCommandInfo> {
    SLASH_COMMANDS
        .iter()
        .filter(|command| command_visible_for_terminal(command, terminal))
        .collect()
}

/// Return slash commands supported by the native desktop surface.
///
/// Desktop shares the CLI command dispatcher, but terminal configuration commands
/// cannot be acted on by the native composer and should not be suggested there.
pub fn visible_commands_for_desktop() -> Vec<&'static SlashCommandInfo> {
    SLASH_COMMANDS.iter().filter(|command| command.category != "terminal").collect()
}

/// Find a visible slash command by exact name for the auto-detected terminal.
pub fn find_visible_command(name: &str) -> Option<&'static SlashCommandInfo> {
    let terminal = detected_terminal_for_visibility();
    SLASH_COMMANDS
        .iter()
        .find(|command| command.name == name && command_visible_for_terminal(command, terminal))
}

/// Find a slash command by exact name, regardless of terminal visibility.
pub fn find_command(name: &str) -> Option<&'static SlashCommandInfo> {
    SLASH_COMMANDS.iter().find(|command| command.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn support_and_checkpoint_commands_are_visible() {
        let visible = visible_commands_for_terminal(TerminalType::Unknown);
        for name in ["docs", "donate", "feedback", "rewind", "redo"] {
            assert!(visible.iter().any(|command| command.name == name), "/{name} must be visible");
        }
        assert!(
            visible_commands_for_desktop().iter().any(|command| command.name == "donate"),
            "desktop catalog must retain /donate"
        );
        assert!(find_command("rewind-recover").is_none(), "rewind-recover must be removed; /rewind auto-recovers");
    }

    #[test]
    fn terminal_setup_hidden_for_native_terminals() {
        let names: Vec<&str> = visible_commands_for_terminal(TerminalType::WezTerm)
            .into_iter()
            .map(|info| info.name)
            .collect();
        assert!(!names.contains(&"terminal-setup"));

        let names: Vec<&str> = visible_commands_for_terminal(TerminalType::ITerm2)
            .into_iter()
            .map(|info| info.name)
            .collect();
        assert!(!names.contains(&"terminal-setup"));

        let names: Vec<&str> = visible_commands_for_terminal(TerminalType::WindowsTerminal)
            .into_iter()
            .map(|info| info.name)
            .collect();
        assert!(!names.contains(&"terminal-setup"));
    }

    #[test]
    fn desktop_catalog_excludes_terminal_only_commands() {
        let commands = visible_commands_for_desktop();
        let names = commands.iter().map(|command| command.name).collect::<Vec<_>>();
        for name in ["terminal-setup", "statusline"] {
            assert!(!names.contains(&name), "desktop catalog must not suggest /{name}");
        }
        for name in ["config", "model", "files", "review", "webmcp", "resume", "rewind"] {
            assert!(names.contains(&name), "desktop catalog must retain /{name}");
        }
        assert!(commands.iter().all(|command| command.category != "terminal"));
    }

    #[test]
    fn terminal_setup_visible_for_supported_setup_terminals() {
        let names: Vec<&str> = visible_commands_for_terminal(TerminalType::VSCode)
            .into_iter()
            .map(|info| info.name)
            .collect();
        assert!(names.contains(&"terminal-setup"));

        let names: Vec<&str> = visible_commands_for_terminal(TerminalType::Alacritty)
            .into_iter()
            .map(|info| info.name)
            .collect();
        assert!(names.contains(&"terminal-setup"));

        let names: Vec<&str> = visible_commands_for_terminal(TerminalType::Zed)
            .into_iter()
            .map(|info| info.name)
            .collect();
        assert!(names.contains(&"terminal-setup"));
    }

    #[test]
    fn doctor_is_visible_while_checkup_stays_a_hidden_alias() {
        assert!(find_command("doctor").is_some(), "/doctor must be registered");
        assert!(find_command("checkup").is_none(), "/checkup must stay a hidden alias for /doctor");
        assert!(
            visible_commands_for_desktop().iter().any(|command| command.name == "doctor"),
            "desktop catalog must retain /doctor"
        );
    }

    #[test]
    fn config_consolidated_commands_are_not_registered() {
        for removed in [
            "checkup",
            "permissions",
            "ide",
            "tasks",
            "jobs",
            "log",
            "subprocess",
            "notify",
        ] {
            assert!(find_command(removed).is_none(), "/{removed} must route via /config");
        }
        assert!(find_command("config").is_some());
    }
}
