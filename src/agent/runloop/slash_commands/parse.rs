//! Turns the arguments of each built-in command into a [`SlashCommandOutcome`].

use vtcode_core::core::agent::snapshots::RevertScope;
use vtcode_core::llm::providers::local_server::LocalProvider;
use vtcode_core::review::build_review_prompt;
use vtcode_desktop_protocol::slash_command::{
    WEBMCP_ROOTS_HELP, WEBMCP_TOOLS_HELP, WebmcpSlashCommand, parse_goal_slash_command, parse_webmcp_slash_command,
};
use vtcode_tui_runtime::terminal_setup::parse_terminal_icon_command;

use super::dispatch::Reply;
use super::flags::{parse_compact_command, parse_review_input, parse_session_log_export_format, shell_split};
use super::help::{LOCAL_HELP, MCP_HELP, SECRET_HELP};
use super::models::{
    AgentDefinitionScope, AgentManagerAction, ApprovalsCommandAction, LiveSlashCommand, LocalServerAction, LogFormat,
    LogScope, McpCommandAction, OAuthAction, PlanAction, SecretCommandAction, SessionPaletteMode, SlashCommandOutcome,
    SubprocessManagerAction, TerminalSetupAction, UpdateAction,
};
use crate::agent::runloop::unified::palettes::code_theme::CodeThemeChoice;
use crate::agent::runloop::{parse_plugin_command, parse_skill_command};
use crate::cli::auth::supports_auth_provider;

type Parsed<T = SlashCommandOutcome> = Result<T, Reply>;

/// Split off the first word. Verbs ignore case; the rest keeps it.
pub(super) fn split_verb(args: &str) -> (String, &str) {
    let args = args.trim();
    let (verb, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
    (verb.to_ascii_lowercase(), rest.trim())
}

fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}

fn required(text: &str) -> Parsed<String> {
    non_empty(text).ok_or(Reply::Usage)
}

/// `name` is the command as typed: an alias of `/config` names its section.
pub(super) fn parse_command(command: &str, name: &str, args: &str, inline: bool) -> Parsed {
    use SlashCommandOutcome as O;

    Ok(match command {
        "agent" => O::ManageAgents { action: parse_agent(args)? },
        "approvals" => O::ManageApprovals {
            action: match args {
                "" | "list" | "ls" => ApprovalsCommandAction::List,
                "clear" => ApprovalsCommandAction::Clear,
                _ => return Err(Reply::Usage),
            },
        },
        "auth" => O::ShowAuthStatus { provider: non_empty(&args.to_ascii_lowercase()) },
        "clear" => match args {
            "" => O::ClearScreen,
            "new" | "--new" | "fresh" | "--fresh" => O::ClearConversation,
            _ => return Err(Reply::Usage),
        },
        "compact" => O::CompactConversation { command: parse_compact_command(args)? },
        "config" => match name {
            "config" | "settings" | "setttings" => parse_config(args, inline)?,
            section => parse_config(&format!("{section} {args}"), inline)?,
        },
        "copy" => without_args(args, O::CopyLatestAssistantReply)?,
        "desktop" => without_args(args, O::OpenDesktop)?,
        "docs" => O::OpenDocs,
        "doctor" => match split_verb(args) {
            (verb, "") if verb == "prompt-audit" => O::AuditInstructions,
            _ => parse_checkup(args, inline)?,
        },
        "donate" => O::OpenDonateLinks,
        "exit" => O::Exit,
        "explain" => O::Explain { args: args.to_owned() },
        "fast" => O::ToggleFastMode { enable: parse_toggle(args)? },
        "feedback" => without_args(args, O::OpenFeedback)?,
        "files" if inline => O::StartFileBrowser { initial_filter: non_empty(args) },
        "files" => {
            return Err(Reply::Error("File browser requires inline UI mode. Use @ symbol instead.".to_string()));
        }
        "fork" => parse_session_palette(SessionPaletteMode::Fork, args)?,
        "goal" => O::GoalCommand {
            command: parse_goal_slash_command(args).or(Err(Reply::Usage))?,
        },
        "help" => O::ShowHelp { command: non_empty(args) },
        "history" => without_args(args, O::StartHistoryPicker)?,
        "init" => match args {
            "" => O::InitializeWorkspace { force: false },
            "--force" | "-f" | "force" => O::InitializeWorkspace { force: true },
            _ => return Err(Reply::Usage),
        },
        "local" => O::ManageLocalServer { action: parse_local(args)? },
        "login" => parse_oauth(OAuthAction::Login, args)?,
        "logout" => parse_oauth(OAuthAction::Logout, args)?,
        "mcp" => O::ManageMcp { action: parse_mcp(args)? },
        "mode" => match non_empty(args) {
            None => O::StartModePalette,
            Some(name) => O::SelectPrimaryAgent { name },
        },
        "model" => O::StartModelSelection,
        "new" => O::NewSession,
        "pause" => return Err(Reply::Info("No active run to pause.".into())),
        "persistent" => O::TogglePersistentMode { enable: parse_toggle(args)? },
        "plan" => O::Plan(match split_verb(args) {
            (verb, "") if matches!(verb.as_str(), "" | "toggle") => PlanAction::Toggle,
            (verb, prompt) if matches!(verb.as_str(), "on" | "enable") => {
                PlanAction::Start { prompt: non_empty(prompt) }
            }
            (verb, rest) if matches!(verb.as_str(), "off" | "disable") => without_args(rest, PlanAction::Stop)?,
            _ => PlanAction::Start { prompt: non_empty(args) },
        }),
        "plugin" => O::ManagePlugins { action: parse_plugin_command(args)? },
        "redo" => O::Redo,
        "resume" => parse_session_palette(SessionPaletteMode::Resume, args)?,
        "review" => match args {
            "--help" | "help" => return Err(Reply::Usage),
            // Run the review as an ordinary turn, exactly like `vtcode
            // review`: the session's tools, events, and queue handling apply.
            _ => O::SubmitPrompt {
                prompt: build_review_prompt(&parse_review_input(args)?),
            },
        },
        "rewind" => parse_rewind(args, inline)?,
        "secret" => O::ManageSecrets { action: parse_secret(args)? },
        "share" => O::ShareLog { format: parse_session_log_export_format(args)? },
        "skills" => O::ManageSkills { action: parse_skill_command(args)? },
        "splash" => O::ShowSplash,
        "status" => O::ShowStatus,
        "statusline" => O::StartStatuslineSetup,
        "stop" => O::StopAgent,
        "terminal-setup" => O::TerminalSetup(match args.to_ascii_lowercase().as_str() {
            "" => TerminalSetupAction::Wizard,
            "install-iterm2-icon" => TerminalSetupAction::InstallIcon,
            "reset-iterm2-icon" => TerminalSetupAction::ResetIcon,
            args => TerminalSetupAction::Icon(parse_terminal_icon_command(args).ok_or(Reply::Usage)?),
        }),
        "theme" => match split_verb(args) {
            (verb, _) if verb.is_empty() => O::StartThemePalette,
            (verb, "") if verb == "code" => O::StartCodeThemePalette,
            (verb, id) if verb == "code" => O::CodeThemeChanged(
                CodeThemeChoice::parse(id).ok_or_else(|| format!("Code theme '{id}' not available"))?,
            ),
            (id, _) => O::SelectTheme { id },
        },
        "title" => without_args(args, O::StartTerminalTitleSetup)?,
        "transcript" => match split_verb(args) {
            (verb, _) if matches!(verb.as_str(), "" | "stats") => O::ShowTranscriptStats,
            (verb, _) if verb == "clear" => O::ClearScreen,
            (verb, path) if verb == "export" => O::ExportTranscript { path: non_empty(path) },
            _ => return Err(Reply::Usage),
        },
        "update" => O::Update(parse_update(args)?),
        "webmcp" => match parse_webmcp_slash_command(args).or(Err(Reply::Usage))? {
            WebmcpSlashCommand::Status => O::ShowWebmcpStatus,
            WebmcpSlashCommand::Help => O::ShowWebmcpHelp,
            WebmcpSlashCommand::Tools => return Err(Reply::Info(WEBMCP_TOOLS_HELP.into())),
            WebmcpSlashCommand::Roots => return Err(Reply::Info(WEBMCP_ROOTS_HELP.into())),
            WebmcpSlashCommand::ConnectHelp => return Err(Reply::Usage),
            WebmcpSlashCommand::Connect { origin, replace } => O::StartWebmcp { origin, replace },
            WebmcpSlashCommand::Unpair => O::StopWebmcp,
        },
        _ => return Err(Reply::Error(format!("unknown built-in command: {command}"))),
    })
}

fn without_args<T>(args: &str, outcome: T) -> Parsed<T> {
    if args.is_empty() {
        Ok(outcome)
    } else {
        Err(Reply::Usage)
    }
}

/// `None` flips the current state.
fn parse_toggle(args: &str) -> Parsed<Option<bool>> {
    match args.to_ascii_lowercase().as_str() {
        "" => Ok(None),
        "on" => Ok(Some(true)),
        "off" => Ok(Some(false)),
        _ => Err(Reply::Usage),
    }
}

fn parse_config(args: &str, inline: bool) -> Parsed {
    use SlashCommandOutcome as O;

    let (section, rest) = split_verb(args);
    match section.as_str() {
        "" => Ok(O::ShowSettings),
        "log" => parse_log(rest),
        "subprocess" | "subprocesses" => Ok(O::ManageSubprocesses { action: parse_subprocess(rest)? }),
        "notify" => Ok(O::Notify {
            message: non_empty(rest).unwrap_or_else(|| "Manual notification from /config notify".to_string()),
        }),
        "checkup" | "doctor" => parse_checkup(rest, inline),
        "reset" | "clear" => without_args(rest, O::ShowSettingsReset),
        "memory" | "agent.persistent_memory" => without_args(rest, O::ShowMemoryConfig),
        "permissions" => without_args(rest, O::ShowPermissions),
        "tasks" => without_args(rest, O::ToggleTasksPanel),
        "jobs" => without_args(rest, O::ShowJobsPanel),
        "secrets" => without_args(rest, O::ShowSettingsAtPath { path: section }),
        // Setting paths keep the case as typed.
        _ => without_args(rest, O::ShowSettingsAtPath { path: args.trim().to_string() }),
    }
}

fn parse_log(args: &str) -> Parsed {
    let (mut format, mut scope, mut save) = (LogFormat::Text, LogScope::Thread, false);
    for flag in args.split_whitespace() {
        match flag {
            "--json" => format = LogFormat::Json,
            "--text" => format = LogFormat::Text,
            "--thread" => scope = LogScope::Thread,
            "--all" => scope = LogScope::All,
            "--save" => save = true,
            _ => return Err("Usage: /log [--json|--text] [--thread|--all] [--save]".to_string().into()),
        }
    }
    Ok(SlashCommandOutcome::ShowLogViewer { format, scope, save })
}

fn parse_checkup(args: &str, inline: bool) -> Parsed {
    let (mut quick, mut full) = (false, false);
    for flag in args.split_whitespace() {
        match flag.to_ascii_lowercase().as_str() {
            "--quick" | "-q" | "quick" => quick = true,
            "--full" | "full" => full = true,
            _ => return Err(Reply::Usage),
        }
    }
    match (quick, full) {
        (true, true) => Err("Use either --quick or --full, not both.".to_string().into()),
        (false, false) if inline => Ok(SlashCommandOutcome::StartCheckupInteractive),
        _ => Ok(SlashCommandOutcome::RunCheckup { quick }),
    }
}

fn parse_update(args: &str) -> Parsed<UpdateAction> {
    let (mut check, mut install, mut force) = (false, false, false);
    for flag in args.split_whitespace() {
        match flag.to_ascii_lowercase().as_str() {
            "check" | "--check" => check = true,
            "install" | "--install" => install = true,
            "force" | "--force" => force = true,
            _ => return Err(Reply::Usage),
        }
    }
    match (check, install, force) {
        (true, true, _) => Err("Use either 'check' or 'install', not both.".to_string().into()),
        (true, false, _) => Ok(UpdateAction::Check),
        (false, true, true) => Ok(UpdateAction::Reinstall),
        (false, _, _) => Ok(UpdateAction::Offer),
    }
}

fn parse_session_palette(mode: SessionPaletteMode, args: &str) -> Parsed {
    let (mut limit, mut show_all) = (5, false);
    for token in args.split_whitespace() {
        match token {
            "--all" | "all" => show_all = true,
            value => limit = value.parse::<usize>().or(Err(Reply::Usage))?.clamp(1, 25),
        }
    }
    Ok(SlashCommandOutcome::StartSessionPalette { mode, limit, show_all })
}

fn parse_rewind(args: &str, inline: bool) -> Parsed {
    if args.is_empty() && inline {
        return Ok(SlashCommandOutcome::OpenRewindPicker);
    }
    let (mut turn, mut scope) = (None, RevertScope::Both);
    for token in args.split_whitespace() {
        match token.to_ascii_lowercase().as_str() {
            "conversation" | "chat" => scope = RevertScope::Conversation,
            "code" | "files" => scope = RevertScope::Code,
            "both" | "full" => scope = RevertScope::Both,
            value => match value.parse() {
                Ok(number) => turn = Some(number),
                Err(_) => return Err(Reply::Error(format!("Unknown revert scope '{token}'."))),
            },
        }
    }
    Ok(match turn {
        Some(turn) => SlashCommandOutcome::RewindToTurn { turn, scope },
        None => SlashCommandOutcome::RewindLatest { scope },
    })
}

/// Without a provider the handler opens a picker.
fn parse_oauth(action: OAuthAction, args: &str) -> Parsed {
    let provider = non_empty(&args.to_ascii_lowercase());
    match provider.as_deref() {
        Some(name) if !supports_auth_provider(name) => Err(Reply::Error(format!(
            "Provider '{name}' does not use VT Code-managed authentication. \
             Set its key with /secret, an environment variable, or the workspace configuration."
        ))),
        _ => Ok(SlashCommandOutcome::OAuth { action, provider }),
    }
}

fn parse_mcp(args: &str) -> Parsed<McpCommandAction> {
    use McpCommandAction as Action;

    let words = shell_split(args)?;
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (verb, rest) = words.split_first().unwrap_or((&"", &[]));
    Ok(match (verb.to_ascii_lowercase().as_str(), rest) {
        ("", _) => Action::Interactive,
        ("status" | "overview", _) => Action::Overview,
        ("list" | "--list" | "providers", _) => Action::ListProviders,
        ("tools", _) => Action::ListTools,
        ("refresh" | "reload", _) => Action::RefreshTools,
        ("edit", _) | ("config", ["edit" | "--edit", ..]) => Action::EditConfig,
        ("config", [] | ["show" | "list" | "status", ..]) => Action::ShowConfig,
        ("repair" | "fix", _) => Action::Repair,
        ("diagnose" | "diagnostics" | "health", _) => Action::Diagnose,
        ("login", [name, ..]) => Action::Login(name.to_string()),
        ("logout", [name, ..]) => Action::Logout(name.to_string()),
        _ => return Err(Reply::Info(MCP_HELP.into())),
    })
}

/// Accepts `<verb> [provider]`, `<provider> <verb>`, and `<provider>`.
fn parse_local(args: &str) -> Parsed<LocalServerAction> {
    use LocalServerAction as Action;

    let words = shell_split(&args.to_ascii_lowercase())?;
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (verb, provider) = match words[..] {
        [] => return Ok(Action::Interactive),
        [word] => match LocalProvider::from_key(word) {
            Some(provider) => return Ok(Action::Provider(provider)),
            None => (word, None),
        },
        [first, second] => match LocalProvider::from_key(first) {
            Some(provider) => (second, Some(provider)),
            None => {
                let provider = LocalProvider::from_key(second)
                    .ok_or_else(|| format!("Unknown provider '{second}'. Use: ollama, lmstudio, llamacpp"))?;
                (first, Some(provider))
            }
        },
        _ => return Err(Reply::Usage),
    };
    Ok(match verb {
        "status" => Action::Status(provider),
        "start" => Action::Start(provider.ok_or(Reply::Usage)?),
        "stop" => Action::Stop(provider.ok_or(Reply::Usage)?),
        "configure" | "config" => Action::Configure(provider),
        "guide" | "setup" => Action::Guide(provider),
        "troubleshoot" | "diagnose" | "fix" => Action::Troubleshoot(provider),
        _ => return Err(Reply::Info(LOCAL_HELP.into())),
    })
}

fn parse_secret(args: &str) -> Parsed<SecretCommandAction> {
    use SecretCommandAction as Action;

    let words = shell_split(args)?;
    let provider = words.get(1).map(|word| word.to_ascii_lowercase());
    let key_name = words.get(2..).and_then(parse_secret_key_name);
    let verb = words.first().map(|word| word.to_ascii_lowercase()).unwrap_or_default();
    Ok(match verb.as_str() {
        "" => Action::Interactive,
        "list" | "ls" => Action::List,
        "status" | "info" => Action::Status { provider, key_name },
        "add" | "set" | "replace" | "update" => Action::Add { provider: provider.ok_or(Reply::Usage)?, key_name },
        "delete" | "remove" | "rm" | "clear" => Action::Delete { provider: provider.ok_or(Reply::Usage)?, key_name },
        "migrate" => Action::Migrate { provider },
        _ => return Err(Reply::Info(SECRET_HELP.into())),
    })
}

/// Accepts `KEY`, `--key-name KEY`, and `--key-name=KEY`; `--env` is an alias.
fn parse_secret_key_name(words: &[String]) -> Option<String> {
    for (index, word) in words.iter().enumerate() {
        if matches!(word.as_str(), "--key-name" | "--env") {
            return words.get(index + 1).cloned();
        }
        if let Some(value) = word.strip_prefix("--key-name=").or_else(|| word.strip_prefix("--env=")) {
            return non_empty(value.trim()).map(|value| value.to_ascii_uppercase());
        }
        if !word.starts_with('-') {
            return Some(word.to_ascii_uppercase());
        }
    }
    None
}

fn parse_agent(args: &str) -> Parsed<AgentManagerAction> {
    use AgentManagerAction as Action;

    let words: Vec<&str> = args.split_whitespace().collect();
    let owned = |word: &&str| word.to_string();
    Ok(match words[..] {
        [] | ["list" | "manager"] => Action::List,
        ["threads" | "active"] => Action::Threads,
        ["inspect", id, ..] => Action::Inspect { id: id.to_string() },
        ["close", id, ..] => Action::Close { id: id.to_string() },
        ["delete", name, ..] => Action::Delete { name: name.to_string() },
        ["edit", ref rest @ ..] => Action::Edit { name: rest.first().map(owned) },
        ["create", "project", ref rest @ ..] => Action::Create {
            scope: Some(AgentDefinitionScope::Project),
            name: rest.first().map(owned),
        },
        ["create", "user", ref rest @ ..] => Action::Create {
            scope: Some(AgentDefinitionScope::User),
            name: rest.first().map(owned),
        },
        ["create", ref rest @ ..] => Action::Create { scope: None, name: rest.first().map(owned) },
        _ => return Err(Reply::Usage),
    })
}

fn parse_subprocess(args: &str) -> Parsed<SubprocessManagerAction> {
    use SubprocessManagerAction as Action;

    let (verb, id) = split_verb(args);
    Ok(match verb.as_str() {
        "" | "list" | "panel" => Action::List,
        "toggle" => Action::ToggleDefault,
        "refresh" => Action::Refresh,
        "inspect" => Action::Inspect { id: required(id)? },
        "stop" => Action::Stop { id: required(id)? },
        "cancel" => Action::Cancel { id: required(id)? },
        _ => {
            return Err("Usage: /subprocesses [list|toggle|refresh|inspect <id>|stop <id>|cancel <id>]"
                .to_string()
                .into());
        }
    })
}

/// The command in `input` if it can run beside a turn. Anything else needs the
/// state that the turn borrows.
pub(crate) fn parse_live_slash_command(input: &str) -> Option<LiveSlashCommand> {
    let (name, args) = split_verb(input.trim().strip_prefix('/')?);
    match name.as_str() {
        "clear" if args.is_empty() => Some(LiveSlashCommand::Clear),
        "jobs" if args.is_empty() => Some(LiveSlashCommand::Jobs),
        "subprocess" | "subprocesses" => parse_subprocess(args).ok().map(LiveSlashCommand::Subprocess),
        "agent" => match parse_agent(args) {
            Ok(AgentManagerAction::Close { id }) => Some(LiveSlashCommand::CloseAgent { id }),
            _ => None,
        },
        _ => None,
    }
}
