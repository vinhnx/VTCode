#[path = "slash_commands/builtins.rs"]
mod builtins;
#[path = "slash_commands/dispatch.rs"]
mod dispatch;
#[path = "slash_commands/flow.rs"]
mod flow;
#[path = "slash_commands/management.rs"]
mod management;
#[path = "slash_commands/models.rs"]
mod models;
#[path = "slash_commands/parsing.rs"]
mod parsing;
#[path = "slash_commands/rendering.rs"]
mod rendering;

pub(crate) use builtins::parse_live_slash_command;
use dispatch::normalize_command_key;
pub(crate) use dispatch::{execute_command_skill_by_name, handle_slash_command};
pub(crate) use models::{
    AgentDefinitionScope, AgentManagerAction, ApprovalsCommandAction, CompactConversationCommand, LiveSlashCommand,
    LocalServerAction, LogFormat, LogScope, McpCommandAction, OAuthProviderAction, SecretCommandAction,
    SessionLogExportFormat, SessionPaletteMode, SlashCommandOutcome, StatuslineTargetMode, SubprocessManagerAction,
    ThemePaletteMode,
};
pub(crate) use rendering::render_theme_list;

#[cfg(test)]
#[path = "slash_commands/tests/mod.rs"]
mod tests;
