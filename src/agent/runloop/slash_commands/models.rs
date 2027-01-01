use vtcode_core::llm::providers::local_server::LocalProvider;
use vtcode_tui_runtime::terminal_setup::TerminalIconCommand;

use crate::agent::runloop::unified::palettes::code_theme::CodeThemeChoice;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionPaletteMode {
    Resume,
    Fork,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatuslineTargetMode {
    User,
    Workspace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OAuthAction {
    Login,
    Logout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionLogExportFormat {
    Both,
    Json,
    Markdown,
    Html,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LogFormat {
    Text,
    Json,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LogScope {
    Thread,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentDefinitionScope {
    Project,
    User,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AgentManagerAction {
    List,
    Threads,
    Inspect {
        id: String,
    },
    Close {
        id: String,
    },
    Create {
        scope: Option<AgentDefinitionScope>,
        name: Option<String>,
    },
    Edit {
        name: Option<String>,
    },
    Delete {
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SubprocessManagerAction {
    List,
    ToggleDefault,
    Refresh,
    Inspect { id: String },
    Stop { id: String },
    Cancel { id: String },
}

/// A slash command that a click submits and that can run beside a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LiveSlashCommand {
    Clear,
    Jobs,
    Subprocess(SubprocessManagerAction),
    CloseAgent { id: String },
}

/// Without a provider an action covers every local server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocalServerAction {
    Interactive,
    /// Open the actions of one provider.
    Provider(LocalProvider),
    Status(Option<LocalProvider>),
    Start(LocalProvider),
    Stop(LocalProvider),
    Configure(Option<LocalProvider>),
    /// Check local config, explain the setup, and ask which surface to use.
    Guide(Option<LocalProvider>),
    Troubleshoot(Option<LocalProvider>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PlanAction {
    Toggle,
    Start { prompt: Option<String> },
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateAction {
    /// Only report a newer release.
    Check,
    /// Offer to install a newer release.
    Offer,
    /// Like `Offer`, but install the current release again if it is the latest.
    Reinstall,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TerminalSetupAction {
    Wizard,
    InstallIcon,
    ResetIcon,
    Icon(TerminalIconCommand),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CompactConversationCommand {
    Run {
        options: vtcode_core::compaction::ManualCompactionOptions,
        native_only: bool,
    },
    EditDefaultPrompt,
    ResetDefaultPrompt,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SlashCommandOutcome {
    Handled,
    SelectTheme {
        id: String,
    },
    CodeThemeChanged(CodeThemeChoice),
    ShowTranscriptStats,
    Explain {
        args: String,
    },
    ExportTranscript {
        path: Option<String>,
    },
    InitializeWorkspace {
        force: bool,
    },
    ShowSettings,
    ShowSettingsReset,
    ShowSettingsAtPath {
        path: String,
    },
    ShowMemoryConfig,
    ShowPermissions,
    Exit,
    NewSession,
    OpenDocs,
    OpenFeedback,
    OpenDonateLinks,
    OpenDesktop,
    StartModelSelection,
    ToggleFastMode {
        enable: Option<bool>,
    },
    TogglePersistentMode {
        enable: Option<bool>,
    },
    StartModePalette,
    SelectPrimaryAgent {
        name: String,
    },
    StartCodeThemePalette,
    StartThemePalette,
    StartSessionPalette {
        mode: SessionPaletteMode,
        limit: usize,
        show_all: bool,
    },
    StartHistoryPicker,
    StartFileBrowser {
        initial_filter: Option<String>,
    },
    StartStatuslineSetup,
    StartTerminalTitleSetup,
    ClearScreen,
    ClearConversation,
    CompactConversation {
        command: CompactConversationCommand,
    },
    CopyLatestAssistantReply,
    ToggleTasksPanel,
    ShowJobsPanel,
    ShowHelp {
        command: Option<String>,
    },
    ShowStatus,
    ShowSplash,
    ShowWebmcpStatus,
    ShowWebmcpHelp,
    StartWebmcp {
        origin: String,
        replace: bool,
    },
    StopWebmcp,
    Notify {
        message: String,
    },
    GoalCommand {
        command: vtcode_desktop_protocol::slash_command::GoalSlashCommand,
    },
    StopAgent,
    ManageMcp {
        action: McpCommandAction,
    },
    StartCheckupInteractive,
    RunCheckup {
        quick: bool,
    },
    AuditInstructions,
    Update(UpdateAction),
    ManageLocalServer {
        action: LocalServerAction,
    },
    ManageSkills {
        action: crate::agent::runloop::SkillCommandAction,
    },
    ManagePlugins {
        action: crate::agent::runloop::PluginCommandAction,
    },
    ManageAgents {
        action: AgentManagerAction,
    },
    ManageSubprocesses {
        action: SubprocessManagerAction,
    },
    ReplaceInput {
        content: String,
    },
    SubmitPrompt {
        prompt: String,
    },
    TerminalSetup(TerminalSetupAction),
    OpenRewindPicker,
    Redo,
    RewindToTurn {
        turn: usize,
        scope: vtcode_core::core::agent::snapshots::RevertScope,
    },
    RewindLatest {
        scope: vtcode_core::core::agent::snapshots::RevertScope,
    },
    Plan(PlanAction),
    /// Without a provider a picker asks for one.
    OAuth {
        action: OAuthAction,
        provider: Option<String>,
    },
    ShowAuthStatus {
        provider: Option<String>,
    },
    ManageSecrets {
        action: SecretCommandAction,
    },
    ManageApprovals {
        action: ApprovalsCommandAction,
    },
    ShareLog {
        format: SessionLogExportFormat,
    },
    ShowLogViewer {
        format: LogFormat,
        scope: LogScope,
        save: bool,
    },
}

/// Actions for the `/approvals` remembered-approvals controller.
///
/// Bare `/approvals` (or `list`) shows every remembered approval-key,
/// prefix, and regex plus the statistical patterns that auto-approve,
/// with recording ages. `clear` forgets all of them; the next matching
/// prompt asks again and re-learns from there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ApprovalsCommandAction {
    /// `/approvals` or `/approvals list` — render the remembered approvals.
    List,
    /// `/approvals clear` — forget every remembered approval and pattern.
    Clear,
}

/// Actions for the `/secret` API-key controller.
///
/// Bare `/secret` opens Settings → Secrets in the TUI. `/secret list` renders
/// a status table of all providers and where their credential comes from (env var / workspace `.env`
/// / OS keyring / OAuth / local / managed auth / none). `/secret add` and
/// `/secret delete` operate on a `(provider, key-name)` storage identity for a
/// single provider — they do not touch shell environment variables. `/secret
/// migrate` moves keys from the workspace `.env` into secure storage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SecretCommandAction {
    /// `/secret` with no args opens Settings → Secrets, or prints status in headless mode.
    Interactive,
    /// `/secret list` — render the status table of all providers.
    List,
    /// `/secret status [provider] [key-name]` — detailed status for one
    /// provider/key identity, or all providers when no provider is given.
    Status {
        provider: Option<String>,
        key_name: Option<String>,
    },
    /// `/secret add <provider> [key-name]` (also replaces) — paste a key via
    /// the secure prompt modal and store it in the OS keyring.
    Add { provider: String, key_name: Option<String> },
    /// `/secret delete <provider> [key-name]` — clear one keyring identity.
    Delete { provider: String, key_name: Option<String> },
    /// `/secret migrate [provider]` — move API keys from workspace `.env` to
    /// secure storage.
    Migrate { provider: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum McpCommandAction {
    Interactive,
    Overview,
    ListProviders,
    ListTools,
    RefreshTools,
    ShowConfig,
    EditConfig,
    Repair,
    Diagnose,
    Login(String),
    Logout(String),
}
