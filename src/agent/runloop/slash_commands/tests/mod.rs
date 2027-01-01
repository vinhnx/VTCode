use std::path::Path;

use vtcode_core::compaction::ManualCompactionOptions;
use vtcode_core::config::types::{ReasoningEffortLevel, VerbosityLevel};
use vtcode_core::core::agent::snapshots::RevertScope;
use vtcode_core::llm::providers::local_server::LocalProvider;
use vtcode_core::skills::{command_skill_specs, find_command_skill_by_slash_name};
use vtcode_desktop_protocol::slash_command::GoalSlashCommand;
use vtcode_tui_runtime::utils::ansi::AnsiRenderer;

use super::SlashCommandOutcome as O;
use super::dispatch::Reply;
use super::parse::{parse_command, split_verb};
use super::*;

/// Parse `input` as the inline UI does.
fn parse(input: &str) -> Result<O, Reply> {
    parse_in(input, true)
}

fn parse_in(input: &str, inline: bool) -> Result<O, Reply> {
    let (name, args) = split_verb(input);
    let spec = find_command_skill_by_slash_name(&name).unwrap_or_else(|| panic!("/{name} is not registered"));
    parse_command(spec.slash_name, &name, args, inline)
}

fn assert_parses<const N: usize>(cases: [(&str, O); N]) {
    for (input, expected) in cases {
        assert_eq!(parse(input), Ok(expected), "/{input}");
    }
}

fn assert_usage(inputs: &[&str]) {
    for input in inputs {
        assert_eq!(parse(input), Err(Reply::Usage), "/{input}");
    }
}

async fn run(input: &str, workspace: &Path) -> O {
    handle_slash_command(input, &mut AnsiRenderer::stdout(), workspace)
        .await
        .unwrap_or_else(|error| panic!("/{input}: {error}"))
}

fn id() -> String {
    "item-1".to_string()
}

#[test]
fn every_registered_command_and_alias_has_a_parser() {
    for spec in command_skill_specs() {
        for name in std::iter::once(&spec.slash_name).chain(spec.aliases()) {
            if let Err(Reply::Error(reason)) = parse(name) {
                panic!("/{name}: {reason}");
            }
        }
    }
}

#[test]
fn commands_without_arguments_reject_arguments() {
    assert_parses([
        ("copy", O::CopyLatestAssistantReply),
        ("desktop", O::OpenDesktop),
        ("feedback", O::OpenFeedback),
        ("history", O::StartHistoryPicker),
        ("title", O::StartTerminalTitleSetup),
        ("donate", O::OpenDonateLinks),
        ("exit", O::Exit),
        ("quit", O::Exit),
        ("redo", O::Redo),
        ("splash", O::ShowSplash),
        ("stop", O::StopAgent),
        ("statusline show cwd and branch", O::StartStatuslineSetup),
    ]);
    assert_usage(&["copy x", "desktop x", "feedback x", "history x", "title x"]);
}

#[test]
fn config_sections_and_their_aliases_agree() {
    let notify = |message: &str| O::Notify { message: message.to_string() };
    let path = |path: &str| O::ShowSettingsAtPath { path: path.to_string() };
    assert_parses([
        ("config", O::ShowSettings),
        ("settings", O::ShowSettings),
        ("config reset", O::ShowSettingsReset),
        ("settings reset", O::ShowSettingsReset),
        ("config memory", O::ShowMemoryConfig),
        ("config model", path("model")),
        ("config secrets", path("secrets")),
        ("config agent.Theme", path("agent.Theme")),
        ("config permissions", O::ShowPermissions),
        ("permissions", O::ShowPermissions),
        ("config tasks", O::ToggleTasksPanel),
        ("tasks", O::ToggleTasksPanel),
        ("config jobs", O::ShowJobsPanel),
        ("jobs", O::ShowJobsPanel),
        ("config notify", notify("Manual notification from /config notify")),
        ("config notify build Finished", notify("build Finished")),
        ("notify hello", notify("hello")),
        (
            "config log --json --save",
            O::ShowLogViewer {
                format: LogFormat::Json,
                scope: LogScope::Thread,
                save: true,
            },
        ),
        (
            "log --all",
            O::ShowLogViewer {
                format: LogFormat::Text,
                scope: LogScope::All,
                save: false,
            },
        ),
    ]);
    assert_usage(&[
        "config reset now",
        "config ide extra",
        "config memory x",
        "tasks x",
        "jobs x",
    ]);
}

#[test]
fn checkup_runs_or_opens_its_picker() {
    for name in ["doctor", "checkup", "config checkup", "config doctor"] {
        assert_eq!(parse(name), Ok(O::StartCheckupInteractive), "{name}");
        assert_eq!(parse_in(name, false), Ok(O::RunCheckup { quick: false }), "{name}");
        for flag in ["--quick", "-q", "QUICK"] {
            assert_eq!(parse(&format!("{name} {flag}")), Ok(O::RunCheckup { quick: true }), "{name} {flag}");
        }
        assert_eq!(parse(&format!("{name} --full")), Ok(O::RunCheckup { quick: false }), "{name}");
        assert!(matches!(parse(&format!("{name} --quick --full")), Err(Reply::Error(_))), "{name}");
    }
    assert_parses([
        ("doctor prompt-audit", O::AuditInstructions),
        ("doctor PROMPT-AUDIT", O::AuditInstructions),
    ]);
    assert_usage(&[
        "doctor prompt-audit extra",
        "doctor --quick prompt-audit",
        "doctor --bogus",
    ]);
}

#[test]
fn toggles_accept_on_off_or_nothing() {
    for (args, enable) in [
        ("", None),
        (" on", Some(true)),
        (" OFF", Some(false)),
        (" \t On \n", Some(true)),
    ] {
        assert_eq!(parse(&format!("fast{args}")), Ok(O::ToggleFastMode { enable }), "{args}");
        assert_eq!(parse(&format!("PERSISTENT{args}")), Ok(O::TogglePersistentMode { enable }), "{args}");
    }
    assert_usage(&[
        "fast true",
        "fast on off",
        "fast --help",
        "persistent toggle",
        "persistent on extra",
    ]);
}

#[test]
fn agent_and_subprocess_actions() {
    use AgentManagerAction as Agent;
    use SubprocessManagerAction as Process;

    let agent = |action| O::ManageAgents { action };
    let process = |action| O::ManageSubprocesses { action };
    let create = |scope, name: Option<&str>| agent(Agent::Create { scope, name: name.map(str::to_string) });
    assert_parses([
        ("agent", agent(Agent::List)),
        ("agent manager", agent(Agent::List)),
        ("agent threads", agent(Agent::Threads)),
        ("agent inspect item-1", agent(Agent::Inspect { id: id() })),
        ("agent close item-1", agent(Agent::Close { id: id() })),
        ("agent delete item-1", agent(Agent::Delete { name: id() })),
        ("agent create", create(None, None)),
        ("agent create reviewer", create(None, Some("reviewer"))),
        ("agent create project", create(Some(AgentDefinitionScope::Project), None)),
        ("agent create user reviewer", create(Some(AgentDefinitionScope::User), Some("reviewer"))),
        ("agent edit", agent(Agent::Edit { name: None })),
        ("agent edit reviewer", agent(Agent::Edit { name: Some("reviewer".to_string()) })),
        ("subprocess", process(Process::List)),
        ("subprocesses toggle", process(Process::ToggleDefault)),
        ("config subprocess refresh", process(Process::Refresh)),
        ("config subprocess inspect item-1", process(Process::Inspect { id: id() })),
        ("subprocess stop item-1", process(Process::Stop { id: id() })),
        ("subprocess cancel item-1", process(Process::Cancel { id: id() })),
    ]);
    assert_usage(&[
        "agent inspect",
        "agent close",
        "agent delete",
        "agent bogus",
        "subprocess stop",
    ]);
}

#[test]
fn only_self_contained_commands_run_beside_a_turn() {
    for (input, expected) in [
        ("/clear", LiveSlashCommand::Clear),
        ("/jobs", LiveSlashCommand::Jobs),
        ("/agent close item-1", LiveSlashCommand::CloseAgent { id: id() }),
        ("/subprocess stop item-1", LiveSlashCommand::Subprocess(SubprocessManagerAction::Stop { id: id() })),
    ] {
        assert_eq!(parse_live_slash_command(input), Some(expected), "{input}");
    }
    for input in ["clear", "/clear new", "/jobs x", "/agent", "/agent edit", "/status"] {
        assert_eq!(parse_live_slash_command(input), None, "{input}");
    }
}

#[test]
fn session_commands() {
    use SessionPaletteMode::{Fork, Resume};

    let palette = |mode, limit, show_all| O::StartSessionPalette { mode, limit, show_all };
    assert_parses([
        ("resume", palette(Resume, 5, false)),
        ("resume 7 --all", palette(Resume, 7, true)),
        ("fork 0", palette(Fork, 1, false)),
        ("fork 99 all", palette(Fork, 25, true)),
        ("clear", O::ClearScreen),
        ("clear new", O::ClearConversation),
        ("transcript", O::ShowTranscriptStats),
        ("transcript clear", O::ClearScreen),
        ("transcript export", O::ExportTranscript { path: None }),
        ("transcript export My Log.md", O::ExportTranscript { path: Some("My Log.md".to_string()) }),
        ("rewind", O::OpenRewindPicker),
        ("rewind 3", O::RewindToTurn { turn: 3, scope: RevertScope::Both }),
        ("rewind 3 code", O::RewindToTurn { turn: 3, scope: RevertScope::Code }),
        ("rewind chat", O::RewindLatest { scope: RevertScope::Conversation }),
        ("init", O::InitializeWorkspace { force: false }),
        ("init --force", O::InitializeWorkspace { force: true }),
        ("mode", O::StartModePalette),
        ("mode auto", O::SelectPrimaryAgent { name: "auto".to_string() }),
        ("files src/Main", O::StartFileBrowser { initial_filter: Some("src/Main".to_string()) }),
        ("share", O::ShareLog { format: SessionLogExportFormat::Both }),
        ("share --format=md", O::ShareLog { format: SessionLogExportFormat::Markdown }),
    ]);
    assert_eq!(parse_in("rewind", false), Ok(O::RewindLatest { scope: RevertScope::Both }));
    assert!(matches!(parse("rewind everything"), Err(Reply::Error(_))));
    assert!(matches!(parse_in("files", false), Err(Reply::Error(_))));
    assert_usage(&["resume --bogus", "clear x", "transcript x", "init x"]);
}

#[test]
fn plan_starts_stops_or_toggles() {
    let start = |prompt: Option<&str>| O::Plan(PlanAction::Start { prompt: prompt.map(str::to_string) });
    assert_parses([
        ("plan", O::Plan(PlanAction::Toggle)),
        ("plan toggle", O::Plan(PlanAction::Toggle)),
        ("plan on", start(None)),
        ("plan on Fix auth", start(Some("Fix auth"))),
        ("plan implement auth checks", start(Some("implement auth checks"))),
        ("plan off", O::Plan(PlanAction::Stop)),
    ]);
    assert_usage(&["plan off now"]);
}

#[test]
fn goal_verbs_are_objectives_when_more_text_follows() {
    use GoalSlashCommand as Goal;

    let goal = |command| O::GoalCommand { command };
    let set = |objective: &str| goal(Goal::Set { objective: objective.to_string() });
    assert_parses([
        ("goal", goal(Goal::Status)),
        ("goal   STATUS  ", goal(Goal::Status)),
        ("goal Pause", goal(Goal::Pause)),
        ("goal resume", goal(Goal::Resume)),
        ("goal clear", goal(Goal::Clear)),
        ("goal edit", goal(Goal::Edit)),
        ("goal budget", goal(Goal::Budget { limit: None })),
        ("goal budget 25000", goal(Goal::Budget { limit: Some(25_000) })),
        ("goal budget 0", goal(Goal::Budget { limit: Some(0) })),
        ("goal pause the deploy", set("pause the deploy")),
        ("goal pausing everything", set("pausing everything")),
    ]);
    assert_usage(&["goal budget soon"]);
}

#[test]
fn compact_takes_flags_or_edits_its_prompt() {
    let run = |options, native_only| O::CompactConversation {
        command: CompactConversationCommand::Run { options, native_only },
    };
    let options = ManualCompactionOptions {
        instructions: Some("keep decisions".to_string()),
        max_output_tokens: Some(128),
        reasoning_effort: Some(ReasoningEffortLevel::Minimal),
        verbosity: Some(VerbosityLevel::High),
        ..Default::default()
    };
    assert_parses([
        ("compact", run(Default::default(), false)),
        ("context", run(Default::default(), false)),
        (
            "compact edit-prompt",
            O::CompactConversation {
                command: CompactConversationCommand::EditDefaultPrompt,
            },
        ),
        (
            "compact reset-prompt",
            O::CompactConversation {
                command: CompactConversationCommand::ResetDefaultPrompt,
            },
        ),
        (
            "compact --instructions \"keep decisions\" --max-output-tokens 128 --reasoning-effort minimal --verbosity high --native-only",
            run(options, true),
        ),
    ]);
    assert!(matches!(parse("compact --store"), Err(Reply::Error(_))));
}

#[test]
fn webmcp_pairs_shows_and_stops() {
    let start = |origin: &str, replace| O::StartWebmcp { origin: origin.to_string(), replace };
    assert_parses([
        ("webmcp", O::ShowWebmcpStatus),
        ("webmcp help", O::ShowWebmcpHelp),
        ("webmcp unpair", O::StopWebmcp),
        ("webmcp stop", O::StopWebmcp),
        ("webmcp pair http://localhost:5173", start("http://localhost:5173", false)),
        ("webmcp connect --replace http://localhost:5173", start("http://localhost:5173", true)),
        ("webmcp pair --replace --origin http://localhost:5173", start("http://localhost:5173", true)),
    ]);
    assert!(matches!(parse("webmcp tools"), Err(Reply::Info(_))));
    assert_usage(&[
        "webmcp pair",
        "webmcp pair http://a http://b",
        "webmcp pair --origin --replace",
        "webmcp connect --replace --replace https://a.test",
        "webmcp bogus",
    ]);
}

#[test]
fn local_server_actions_resolve_provider_aliases() {
    use LocalProvider::{LlamaCpp, LmStudio, Ollama};
    use LocalServerAction as Action;

    let local = |action| O::ManageLocalServer { action };
    assert_parses([
        ("local", local(Action::Interactive)),
        ("local ollama", local(Action::Provider(Ollama))),
        ("local status", local(Action::Status(None))),
        ("local status ollama", local(Action::Status(Some(Ollama)))),
        ("local ollama status", local(Action::Status(Some(Ollama)))),
        ("local start lm-studio", local(Action::Start(LmStudio))),
        ("local stop llama.cpp", local(Action::Stop(LlamaCpp))),
        ("local configure ollama", local(Action::Configure(Some(Ollama)))),
        ("local guide", local(Action::Guide(None))),
        ("local setup llama.app", local(Action::Guide(Some(LlamaCpp)))),
        ("local troubleshoot", local(Action::Troubleshoot(None))),
    ]);
    assert!(matches!(parse("local help"), Err(Reply::Info(_))));
    assert!(matches!(parse("local start bogus"), Err(Reply::Error(reason)) if reason.contains("'bogus'")));
    assert_usage(&["local start", "local stop"]);
}

#[test]
fn mcp_actions() {
    use McpCommandAction as Action;

    let mcp = |action| O::ManageMcp { action };
    assert_parses([
        ("mcp", mcp(Action::Interactive)),
        ("mcp status", mcp(Action::Overview)),
        ("mcp --list", mcp(Action::ListProviders)),
        ("mcp tools", mcp(Action::ListTools)),
        ("mcp reload", mcp(Action::RefreshTools)),
        ("mcp config", mcp(Action::ShowConfig)),
        ("mcp config --edit", mcp(Action::EditConfig)),
        ("mcp edit", mcp(Action::EditConfig)),
        ("mcp fix", mcp(Action::Repair)),
        ("mcp health", mcp(Action::Diagnose)),
        ("mcp login GitHub", mcp(Action::Login("GitHub".to_string()))),
        ("mcp logout GitHub", mcp(Action::Logout("GitHub".to_string()))),
    ]);
    for input in ["mcp help", "mcp login", "mcp config bogus", "mcp bogus"] {
        assert!(matches!(parse(input), Err(Reply::Info(_))), "{input}");
    }
}

#[test]
fn secret_actions_name_a_provider_and_key() {
    use SecretCommandAction as Action;

    let secret = |action| O::ManageSecrets { action };
    let provider = || "mycorp".to_string();
    let key = || Some("BILLING_KEY".to_string());
    assert_parses([
        ("secret", secret(Action::Interactive)),
        ("secret list", secret(Action::List)),
        ("secret status", secret(Action::Status { provider: None, key_name: None })),
        (
            "secret status MyCorp billing_key",
            secret(Action::Status { provider: Some(provider()), key_name: key() }),
        ),
        ("secret add mycorp", secret(Action::Add { provider: provider(), key_name: None })),
        (
            "secret add mycorp --key-name BILLING_KEY",
            secret(Action::Add { provider: provider(), key_name: key() }),
        ),
        ("secret add mycorp --env=BILLING_KEY", secret(Action::Add { provider: provider(), key_name: key() })),
        ("secret delete mycorp BILLING_KEY", secret(Action::Delete { provider: provider(), key_name: key() })),
        ("secret migrate", secret(Action::Migrate { provider: None })),
        ("secret migrate mycorp", secret(Action::Migrate { provider: Some(provider()) })),
    ]);
    assert!(matches!(parse("secret help"), Err(Reply::Info(_))));
    assert_usage(&["secret add", "secret delete"]);
}

#[test]
fn account_commands() {
    let oauth = |action, provider: Option<&str>| O::OAuth { action, provider: provider.map(str::to_string) };
    assert_parses([
        ("login", oauth(OAuthAction::Login, None)),
        ("login OpenRouter", oauth(OAuthAction::Login, Some("openrouter"))),
        ("logout copilot", oauth(OAuthAction::Logout, Some("copilot"))),
        ("auth", O::ShowAuthStatus { provider: None }),
        ("approvals", O::ManageApprovals { action: ApprovalsCommandAction::List }),
        ("approvals ls", O::ManageApprovals { action: ApprovalsCommandAction::List }),
        ("approvals clear", O::ManageApprovals { action: ApprovalsCommandAction::Clear }),
        ("update", O::Update(UpdateAction::Offer)),
        ("update install", O::Update(UpdateAction::Offer)),
        ("update check", O::Update(UpdateAction::Check)),
        ("update install --force", O::Update(UpdateAction::Reinstall)),
    ]);
    assert!(matches!(parse("login anthropic"), Err(Reply::Error(_))));
    assert!(matches!(parse("update check install"), Err(Reply::Error(_))));
    assert_usage(&["approvals bogus", "update bogus"]);
}

#[test]
fn terminal_and_theme_commands() {
    use vtcode_commons::ui_protocol::AppIconPreference;
    use vtcode_tui_runtime::terminal_setup::TerminalIconCommand as Icon;

    let setup = O::TerminalSetup;
    assert_parses([
        ("terminal-setup", setup(TerminalSetupAction::Wizard)),
        ("terminal-setup install-iterm2-icon", setup(TerminalSetupAction::InstallIcon)),
        ("terminal-setup reset-iterm2-icon", setup(TerminalSetupAction::ResetIcon)),
        ("terminal-setup   icon  ", setup(TerminalSetupAction::Icon(Icon::Show))),
        ("theme", O::StartThemePalette),
        ("theme code", O::StartCodeThemePalette),
        ("theme Ciapre", O::SelectTheme { id: "ciapre".to_string() }),
    ]);
    assert!(matches!(parse("theme code no-such-theme"), Err(Reply::Error(_))));
    assert_usage(&["terminal-setup icon holographic"]);

    // Every variant must appear in the usage string, so that a new one cannot
    // land in the parser without surfacing in `/help`.
    let spec = find_command_skill_by_slash_name("terminal-setup").expect("catalog entry");
    for variant in AppIconPreference::ALL {
        assert!(spec.usage.contains(variant.id()), "usage: {} lacks {}", spec.usage, variant.id());
        let icon = setup(TerminalSetupAction::Icon(Icon::Switch(variant)));
        assert_eq!(parse(&format!("terminal-setup icon {}", variant.id())), Ok(icon));
    }
}

#[test]
fn review_submits_its_prompt_as_a_normal_turn() {
    let Ok(O::SubmitPrompt { prompt }) = parse("review --last-diff") else {
        panic!("review must submit a turn prompt");
    };
    assert!(prompt.starts_with("You are a code reviewer."), "{prompt}");
    assert!(prompt.contains("- Target: review the last committed git diff."), "{prompt}");
    assert!(prompt.contains("Review only. Do not modify files"), "{prompt}");

    let instructions = "Review the full diff and nearby code for correctness, regressions";
    let Ok(O::SubmitPrompt { prompt }) = parse(&format!("review {instructions}")) else {
        panic!("natural-language review must submit a turn prompt");
    };
    assert!(prompt.contains(&format!("Input: {instructions}")), "{prompt}");
    assert!(prompt.contains("- Target: review the current git diff in the workspace."), "{prompt}");
}

#[tokio::test]
async fn a_rejected_command_is_handled_without_a_prompt() {
    let workspace = tempfile::tempdir().expect("workspace");
    for input in ["", "  ", "pause", "fast maybe", "secret help", "login anthropic"] {
        assert_eq!(run(input, workspace.path()).await, O::Handled, "/{input}");
    }
}

#[tokio::test]
async fn unknown_and_removed_commands_run_as_a_prompt() {
    let workspace = tempfile::tempdir().expect("workspace");
    for input in [
        "totally-unknown keep This raw",
        "share-log html",
        "primary-agent list",
        "effort --persist high",
        "memory",
        "continue --all",
        "edit src/main.rs",
        "analyze",
        "rewind-recover",
        "refresh-oauth openai",
        "computer-use run take a screenshot",
        "cua on",
    ] {
        assert_eq!(run(input, workspace.path()).await, O::SubmitPrompt { prompt: format!("/{input}") });
    }
}

#[tokio::test]
async fn prompt_templates_expand_behind_built_in_commands() {
    let workspace = tempfile::tempdir().expect("workspace");
    let templates = workspace.path().join(".vtcode/prompts/templates");
    std::fs::create_dir_all(&templates).expect("template dir");
    for (name, body) in [
        ("rename", "Rename $1 to $2.\nArgs: $@"),
        ("help", "This should not run."),
    ] {
        std::fs::write(templates.join(format!("{name}.md")), format!("---\ndescription: {name}\n---\n{body}"))
            .expect("template");
    }

    let content = "Rename src/old name.rs to new.rs.\nArgs: src/old name.rs new.rs".to_string();
    assert_eq!(run(r#"rename "src/old name.rs" new.rs"#, workspace.path()).await, O::ReplaceInput { content });
    assert_eq!(run("help", workspace.path()).await, O::ShowHelp { command: None });
}
