use std::fmt::Write as _;
use std::path::Path;

use super::dispatch::print_info;

use anyhow::Result;

use vtcode_commons::terminal_detection::TerminalType;
use vtcode_core::prompts::{discover_prompt_templates, find_prompt_template};
use vtcode_core::skills::{CommandSkillSpec, find_command_skill_by_slash_name};
use vtcode_skills::command_slash::{find_command, visible_commands};
use vtcode_tui_runtime::ui::theme;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

pub(super) const MCP_HELP: &str = "\
Usage: /mcp [status|list|tools|refresh|config|config edit|repair|diagnose|login <name>|logout <name>]
  status  – Show overall MCP connection health
  list    – List configured providers from vtcode.toml
  tools   – Show tools exposed by active providers
  refresh – Reindex MCP tools without restarting
  config  – Summarize MCP settings from vtcode.toml
  config edit – Show the config file path and editing guidance
  repair  – Restart MCP connections and refresh tool indices
  diagnose – Validate config and run MCP health checks
  login/logout <name> – Manage provider authentication (if supported)
Examples: /mcp list, /mcp tools, /mcp login github";

pub(super) const SECRET_HELP: &str = "\
Usage: /secret [list|status [provider] [key-name]|add <provider> [key-name]|delete <provider> [key-name]|migrate [provider]|help]
  (no args)        – Open Settings → Secrets (show status in headless sessions)
  list             – Show the status table for all providers
  status [provider] [key-name] – Detailed status for one provider/key, or all
  add <provider> [key-name] – Paste a key into the secure prompt (OS keyring or encrypted file)
  delete <provider> [key-name] – Remove one key from secure storage after confirmation
  migrate [provider] – Move API keys from workspace .env to secure storage
  help             – Show this help

Keys are stored in your OS keyring (with encrypted-file fallback) — never in workspace environment files.
Environment variables (e.g. OPENROUTER_API_KEY in ~/.zshrc) are read-only here; manage them in your shell.
Examples: /secret, /secret status openrouter, /secret add anthropic, /secret delete openai, /secret migrate";

pub(super) const LOCAL_HELP: &str = "\
Usage: /local                          (open interactive manager)
       /local status                   (check all local servers)
       /local status <provider>        (check specific server)
       /local start <provider>         (start a server)
       /local stop <provider>          (stop a server)
       /local configure <provider>     (show setup steps and env vars)
       /local guide [provider]         (check config, pick CLI or Desktop)
       /local troubleshoot <provider>  (diagnose and fix issues)
       /local <provider>               (open provider actions)

Providers: ollama, lmstudio, llamacpp
Aliases: lm-studio -> lmstudio, llama.cpp / llama.app -> llamacpp
Examples: /local, /local ollama, /local start lmstudio, /local troubleshoot llamacpp";

const INTERACTIVE_HELP: &str = "
Interactive mode features:
  Ctrl+C – Cancel current input or generation
  Ctrl+D – Exit VT Code session (with a draft: delete the next character)
  Ctrl+L – Clear screen (keep context)
  Ctrl+R – Reverse search command history
  /history – Open command history picker
  Up/Down arrows – Navigate command history
  Enter – Submit now (or steer the active turn)
  Tab or Ctrl+Enter – Queue input for the next turn (Tab accepts a visible suggestion first)
  Shift+Tab – Cycle primary agent

Multiline input:
  \\ + Enter – Quick escape (insert newline without submitting)
  Shift+Enter – Multiline input (if configured)";

const SHELL_HELP: &str = "  Ctrl+J – Line feed character for multiline
  /config log [--json|--text] [--thread|--all] [--save] — View or export session event log

Shell mode:
  !command – Run shell commands directly (e.g., !ls -la)";

pub(crate) fn render_theme_list(renderer: &mut AnsiRenderer) -> Result<()> {
    renderer.line(MessageStyle::Info, "Available themes:")?;
    for id in theme::available_themes() {
        let label = theme::theme_label(id).unwrap_or(id);
        renderer.line(MessageStyle::Info, &format!("  /theme {id} – {label}"))?;
    }
    renderer.line(MessageStyle::Info, "")?;
    renderer.line(MessageStyle::Info, &format!("Current theme: {}", theme::active_theme_label()))
}

pub(crate) async fn render_help(renderer: &mut AnsiRenderer, command: Option<&str>, workspace: &Path) -> Result<()> {
    let text = match command {
        Some(name) => command_help(name, workspace).await,
        None => Ok(overview(workspace).await),
    };
    match text {
        Ok(text) => print_info(&text, renderer),
        Err(error) => renderer.line(MessageStyle::Error, &error),
    }
}

async fn command_help(name: &str, workspace: &Path) -> Result<String, String> {
    if let Some(spec) = resolve_help_command(name) {
        return Ok(format!(
            "Help for /{}:\n  Description: {}\n  Usage: {}",
            spec.slash_name, spec.description, spec.usage
        ));
    }
    match find_prompt_template(workspace, name).await {
        Some(template) => Ok(format!(
            "Help for /{}:\n  Description: {}\n  Type `/name [args...]` to expand this prompt template into the editor.",
            template.name, template.description
        )),
        None => Err(format!("Unknown command '{name}'. Use /help without arguments to see all commands.")),
    }
}

async fn overview(workspace: &Path) -> String {
    let mut text = String::from("Available slash commands:\n");
    for command in visible_commands() {
        let _ = writeln!(text, "  /{} – {}", command.name, command.description);
    }
    let mut templates = discover_prompt_templates(workspace).await;
    templates.retain(|template| find_command(&template.name).is_none());
    if !templates.is_empty() {
        text.push_str("\nPrompt templates:\n");
    }
    for template in templates {
        let _ = writeln!(text, "  /{} – {}", template.name, template.description);
    }
    let terminal_setup = match TerminalType::detect().unwrap_or(TerminalType::Unknown) {
        TerminalType::Ghostty
        | TerminalType::Kitty
        | TerminalType::WezTerm
        | TerminalType::ITerm2
        | TerminalType::Warp => "Native support – Shift+Enter works in this terminal without /terminal-setup",
        terminal if terminal.should_offer_terminal_setup() => {
            "/terminal-setup – Install VT Code multiline bindings for this terminal"
        }
        _ => "Terminal-specific setup – Use Option+Enter on macOS or configure your terminal manually",
    };
    let _ = write!(text, "{INTERACTIVE_HELP}\n  {terminal_setup}\n{SHELL_HELP}");
    text
}

fn resolve_help_command(name: &str) -> Option<&'static CommandSkillSpec> {
    find_command_skill_by_slash_name(&name.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::resolve_help_command;

    #[test]
    fn help_resolution_supports_aliases() {
        assert_eq!(resolve_help_command("settings").map(|command| command.slash_name), Some("config"));
        assert_eq!(resolve_help_command("Context").map(|command| command.slash_name), Some("compact"));
    }

    #[test]
    fn help_resolution_does_not_keep_removed_share_log_alias() {
        assert!(resolve_help_command("share-log").is_none());
        assert!(resolve_help_command("sharelog").is_none());
        assert!(resolve_help_command("export-log").is_none());
    }

    #[test]
    fn help_resolution_is_case_insensitive() {
        assert_eq!(resolve_help_command("Review").map(|command| command.slash_name), Some("review"));
    }
}
