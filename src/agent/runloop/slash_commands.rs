#[path = "slash_commands/arguments.rs"]
pub(crate) mod arguments;
#[path = "slash_commands/dispatch.rs"]
mod dispatch;
#[path = "slash_commands/flags.rs"]
mod flags;
#[path = "slash_commands/help.rs"]
mod help;
#[path = "slash_commands/models.rs"]
mod models;
#[path = "slash_commands/parse.rs"]
mod parse;

pub(crate) use dispatch::{handle_slash_command, parse_command_skill};
pub(crate) use help::{render_help, render_theme_list};
pub(crate) use models::{
    AgentDefinitionScope, AgentManagerAction, ApprovalsCommandAction, CompactConversationCommand, LiveSlashCommand,
    LocalServerAction, LogFormat, LogScope, McpCommandAction, OAuthAction, PlanAction, SecretCommandAction,
    SessionLogExportFormat, SessionPaletteMode, SlashCommandOutcome, StatuslineTargetMode, SubprocessManagerAction,
    TerminalSetupAction, UpdateAction,
};
pub(crate) use parse::parse_live_slash_command;

#[cfg(test)]
#[path = "slash_commands/tests/mod.rs"]
mod tests;
