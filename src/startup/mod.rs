use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use vtcode_core::dotfile_protection::init_global_guardian;
use vtcode_core::utils::validation::validate_path_exists;

mod config_loading;
mod desktop_notice;
mod first_run;
pub(crate) mod first_run_prompts;
mod provider_selection;
mod resume;
mod theme;
pub(crate) mod validation;

/// Shared recovery hint for setup-related messages. `/init` scaffolds a
/// workspace; it does not rerun the setup wizard, so never suggest it here.
pub(crate) const SETUP_RERUN_HINT: &str = "Run `vtcode setup` to reconfigure, or `/doctor` to diagnose and fix setup.";
#[cfg(test)]
use provider_selection::missing_api_key_message;
pub(crate) use provider_selection::resolve_runtime_provider_auth;
use provider_selection::{apply_codex_experimental_override, maybe_apply_codex_sidecar_fallback};
mod workspace_trust;

use config_loading::load_startup_config;
pub(crate) use desktop_notice::{DesktopSuggestNotice, take_desktop_suggest_notice};
pub(crate) use first_run::run_setup_wizard;
use resume::{resolve_session_resume, validate_resume_all_usage};
use theme::determine_theme;
pub(crate) use theme::explicitly_recorded;
pub(crate) use validation::validate_runtime_provider;
use validation::{apply_cli_permission_overrides, validate_full_auto_configuration, validate_startup_configuration};
use vtcode_config::PromptCacheRetention;
use vtcode_config::workspace_env::read_workspace_env_value;
use vtcode_core::cli::args::{Cli, Commands};
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::models::{Provider, model_catalog_entry};
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::config::validator::{check_openai_hosted_shell_compat, check_prompt_cache_retention_compat};
use vtcode_core::copilot::{CopilotAuthStatusKind, probe_auth_status};
use vtcode_core::core::agent::config::{
    RuntimeModelSelection, build_runtime_agent_config, provider_label, resolve_runtime_model_selection,
};
use vtcode_core::core::interfaces::session::PlanningEntrySource;
use vtcode_core::{initialize_dot_folder, update_theme_preference};
pub(crate) use workspace_trust::{
    EnvTrustOverride, TRUST_OVERRIDE_ENV, auto_grant_tui_full_auto_workspace_trust, ensure_full_auto_workspace_trust,
    env_trust_override, require_full_auto_workspace_trust,
};

/// Aggregated data required for CLI command execution after startup.
#[derive(Debug, Clone)]
pub(crate) struct StartupContext {
    pub(crate) workspace: PathBuf,
    pub(crate) config: VTCodeConfig,
    pub(crate) agent_config: CoreAgentConfig,
    /// Provider-auth failure tolerated at startup. Set only when the startup
    /// policy allows missing auth (interactive shells, ACP, desktop service)
    /// and credential resolution failed; `agent_config.api_key` is then empty
    /// and the command resolves or reports auth later.
    pub(crate) provider_auth_error: Option<String>,
    pub(crate) skip_confirmations: bool,
    pub(crate) full_auto_requested: bool,
    pub(crate) automation_prompt: Option<String>,
    pub(crate) primary_agent_explicitly_configured: bool,
    pub(crate) session_resume: Option<SessionResumeMode>,
    pub(crate) resume_show_all: bool,
    pub(crate) custom_session_id: Option<String>,
    pub(crate) summarize_fork: bool,
    pub(crate) planning_entry_source: PlanningEntrySource,
}

#[derive(Debug, Clone)]
pub(crate) enum SessionResumeMode {
    Interactive,
    Latest,
    Specific(String),
    Fork(String), // Fork from specific session ID
}

/// Startup work selected by the command being launched.
///
/// The policy is intentionally centralized because startup has several
/// independent side effects: environment loading, legacy migration, provider
/// authentication, theme preference access, runtime security initialization,
/// update checks, and spool cleanup. A command that does not need one of those
/// services must not pay for it or accidentally create user state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartupCommandKind {
    /// Offline command metadata such as schemas, model information, and man pages.
    Metadata,
    /// A provider-backed, tool-free one-shot request (`ask` or `--print`).
    Ask,
    /// Interactive chat or session continuation.
    Interactive,
    /// A path that can execute agent tools or otherwise needs the full runtime.
    ToolCapable,
    /// The Codex app-server proxy, which owns authentication but still executes tools.
    AppServer,
    /// Existing command-owned paths that intentionally do not use the LLM runtime.
    CommandOwned,
    /// Unknown commands retain the conservative historical startup behavior.
    Conservative,
}

/// Whether provider auth may be missing for this invocation.
///
/// Interactive and ACP sessions resolve auth later. The desktop service also
/// boots without credentials so the app stays connected and can guide
/// recovery (Reload CLI settings) or switch to an authenticated provider;
/// `StartupContext::provider_auth_error` records the tolerated failure.
/// `--print` with empty text and a TTY stdin cannot call the model (no piped
/// prompt), so auth is irrelevant and `build_print_prompt` fails with "No
/// prompt provided". A real `--print` prompt (inline or piped) still requires
/// credentials.
fn allow_missing_provider_auth_for(print: Option<&str>, empty_print_on_tty: bool, command: Option<&Commands>) -> bool {
    if matches!(command, Some(Commands::DesktopServer | Commands::Setup)) {
        return true;
    }
    let no_command = command.is_none() || matches!(command, Some(Commands::AgentClientProtocol { .. }));
    if !no_command {
        return false;
    }
    print.is_none() || empty_print_on_tty
}

/// Central startup policy for one parsed CLI invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StartupPolicy {
    kind: StartupCommandKind,
    allow_missing_provider_auth: bool,
}

impl StartupPolicy {
    /// Classify parsed arguments before any command-specific startup side effects run.
    #[must_use]
    pub(crate) fn for_args(args: &Cli) -> Self {
        // `--print` is global, but it must not downgrade a tool-capable
        // subcommand to the tool-free Ask path. Doing so would skip the
        // runtime security initialization required by exec/review.
        let kind = if is_config_reset_command(args) || matches!(args.command, Some(Commands::Setup)) {
            StartupCommandKind::CommandOwned
        } else if matches!(args.command, Some(Commands::Exec { .. } | Commands::Review(_))) {
            StartupCommandKind::ToolCapable
        } else if args.print.is_some() {
            StartupCommandKind::Ask
        } else {
            match args.command.as_ref() {
                Some(Commands::Ask { .. }) => StartupCommandKind::Ask,
                Some(
                    Commands::Schema { .. } | Commands::Models { .. } | Commands::Man { .. } | Commands::Desktop { .. },
                ) => StartupCommandKind::Metadata,
                Some(Commands::AppServer { .. }) => StartupCommandKind::AppServer,
                Some(Commands::DesktopServer) => StartupCommandKind::ToolCapable,
                Some(
                    Commands::Chat
                    | Commands::ChatVerbose
                    | Commands::Continue
                    | Commands::AgentClientProtocol { .. }
                    | Commands::Exec { .. }
                    | Commands::Review(_)
                    | Commands::Analyze { .. }
                    | Commands::Benchmark { .. }
                    | Commands::BackgroundSubagent(_)
                    | Commands::AnthropicApi { .. },
                ) => {
                    if args.full_auto.as_ref().is_some_and(|prompt| !prompt.trim().is_empty()) {
                        StartupCommandKind::ToolCapable
                    } else if matches!(args.command, Some(Commands::Chat | Commands::ChatVerbose | Commands::Continue))
                    {
                        StartupCommandKind::Interactive
                    } else {
                        StartupCommandKind::ToolCapable
                    }
                }
                Some(
                    Commands::ToolPolicy { .. }
                    | Commands::Webmcp { .. }
                    | Commands::Login { .. }
                    | Commands::Logout { .. }
                    | Commands::Auth { .. }
                    | Commands::Notify { .. }
                    | Commands::Debug { .. }
                    | Commands::Pods { .. }
                    | Commands::Schedule { .. }
                    | Commands::Update { .. }
                    | Commands::Secret { .. },
                ) => StartupCommandKind::CommandOwned,
                None if args.full_auto.as_ref().is_some_and(|prompt| !prompt.trim().is_empty()) => {
                    StartupCommandKind::ToolCapable
                }
                None => StartupCommandKind::Interactive,
                Some(_) => StartupCommandKind::Conservative,
            }
        };

        // `--print` with empty text and a TTY stdin cannot call the model (no
        // piped prompt): it will fail in `build_print_prompt` with "No prompt
        // provided" before any LLM call. Requiring provider auth first turns
        // that into a misleading "Authentication not found". Piped stdin may
        // still carry a prompt, so only the TTY case skips auth.
        let print_has_empty_prompt = args.print.as_ref().is_some_and(|prompt| prompt.trim().is_empty());
        let stdin_is_tty = {
            use vtcode_core::utils::tty::TtyExt;
            std::io::stdin().is_tty_ext()
        };
        let allow_missing_provider_auth = allow_missing_provider_auth_for(
            args.print.as_deref(),
            print_has_empty_prompt && stdin_is_tty,
            args.command.as_ref(),
        );

        Self { kind, allow_missing_provider_auth }
    }

    /// Whether legacy global paths should be migrated during startup.
    #[must_use]
    pub(crate) const fn migrate_legacy_paths(self) -> bool {
        !matches!(self.kind, StartupCommandKind::Metadata)
    }

    /// Whether startup should resolve provider credentials and perform auth preflight.
    #[must_use]
    pub(crate) const fn resolve_provider_auth(self) -> bool {
        matches!(
            self.kind,
            StartupCommandKind::Ask
                | StartupCommandKind::Interactive
                | StartupCommandKind::ToolCapable
                | StartupCommandKind::Conservative
        )
    }

    /// Whether a missing credential may be handed to the command to resolve later.
    #[must_use]
    pub(crate) const fn allow_missing_provider_auth(self) -> bool {
        self.allow_missing_provider_auth
    }

    /// Whether the selected provider must be known before dispatch.
    #[must_use]
    pub(crate) const fn validate_provider(self) -> bool {
        matches!(
            self.kind,
            StartupCommandKind::Ask | StartupCommandKind::Interactive | StartupCommandKind::ToolCapable
        )
    }

    /// Whether provider/model startup diagnostics should run for this command.
    #[must_use]
    pub(crate) const fn validate_startup_configuration(self) -> bool {
        !matches!(self.kind, StartupCommandKind::Metadata)
    }

    /// Whether the agent-tool runtime (guardian, gatekeeper, caches, and archive settings) is required.
    #[must_use]
    pub(crate) const fn initialize_runtime(self) -> bool {
        !matches!(self.kind, StartupCommandKind::Metadata | StartupCommandKind::Ask | StartupCommandKind::CommandOwned)
    }

    /// Whether the process-wide user dot-folder should be initialized.
    #[must_use]
    pub(crate) const fn initialize_dot_folder(self) -> bool {
        !matches!(self.kind, StartupCommandKind::Metadata)
    }

    /// Whether the user's persisted theme preference may be read.
    #[must_use]
    pub(crate) const fn read_theme_preference(self) -> bool {
        matches!(self.kind, StartupCommandKind::Interactive)
    }

    /// Whether the selected theme may be persisted after activation.
    #[must_use]
    pub(crate) const fn persist_theme_preference(self) -> bool {
        self.read_theme_preference()
    }

    /// Whether the terminal palette probe should be started before startup context resolution.
    #[must_use]
    pub(crate) const fn run_terminal_probe(self) -> bool {
        matches!(self.kind, StartupCommandKind::Interactive)
    }

    /// Whether background update checks and spool cleanup belong to this launch.
    #[must_use]
    pub(crate) const fn run_interactive_maintenance(self) -> bool {
        matches!(self.kind, StartupCommandKind::Interactive)
    }

    /// Whether this command enters the interactive agent session.
    #[must_use]
    pub(crate) const fn runs_interactive_session(self) -> bool {
        matches!(self.kind, StartupCommandKind::Interactive)
    }
}

/// Return the one startup policy for a parsed invocation.
#[must_use]
pub(crate) fn command_startup_policy(args: &Cli) -> StartupPolicy {
    StartupPolicy::for_args(args)
}

/// Whether the invocation only needs the configuration reset service.
///
/// Reset must remain usable when the layer being cleared is malformed, so it
/// cannot depend on the normal provider/auth startup path successfully
/// deserializing the current effective configuration first.
pub(crate) fn is_config_reset_command(args: &Cli) -> bool {
    matches!(
        args.command,
        Some(Commands::Config {
            command: Some(vtcode_core::cli::args::ConfigCommand::Reset(_)),
            ..
        })
    )
}

impl StartupContext {
    pub(crate) async fn from_cli_args(args: &Cli) -> Result<Self> {
        let startup_start = std::time::Instant::now();
        let startup_policy = command_startup_policy(args);
        let config_phase = vtcode_commons::startup_trace::phase_started();
        let loaded = load_startup_config(args).await?;
        vtcode_commons::startup_trace::record_phase("config", config_phase);
        tracing::debug!(
            target = "vtcode.startup",
            phase = "config",
            elapsed_ms = startup_start.elapsed().as_millis() as u64,
            "startup phase complete"
        );
        if args.workspace_path.is_some() {
            validate_path_exists(&loaded.workspace, "Workspace")?;
        }
        if loaded.full_auto_requested {
            validate_full_auto_configuration(&loaded.config, &loaded.workspace)?;
        }
        tracing::debug!(
            target = "vtcode.startup",
            phase = "validation",
            elapsed_ms = startup_start.elapsed().as_millis() as u64,
            "startup phase complete"
        );

        let mut config = loaded.config;
        if args.full_access {
            if loaded.full_auto_requested {
                bail!("--full-access cannot be combined with Full auto");
            }
            if matches!(args.command.as_ref(), Some(Commands::DesktopServer)) {
                bail!("Select Full access in the desktop session instead of passing --full-access to desktop-server");
            }
            config.sandbox.enable_full_access();
        }
        apply_codex_experimental_override(&mut config, args.codex_experimental_override());
        if let Some(system_prompt_file) = &args.system_prompt_file {
            config.agent.system_prompt_file = Some(system_prompt_file.clone());
        }
        let uses_interactive_ui = startup_policy.runs_interactive_session();

        let planning_entry_source = PlanningEntrySource::None;
        apply_cli_permission_overrides(&mut config, &args.allowed_tools, &args.disallowed_tools);

        // Validate configuration against models database
        let validation_phase = vtcode_commons::startup_trace::phase_started();
        if startup_policy.validate_startup_configuration() {
            // The desktop service runs the prompt-size check itself, beside
            // the client's first request.
            let defer_prompt_size_check =
                uses_interactive_ui || matches!(args.command.as_ref(), Some(Commands::DesktopServer));
            validate_startup_configuration(
                &config,
                &loaded.workspace,
                args.quiet,
                startup_policy.resolve_provider_auth() && !startup_policy.allow_missing_provider_auth(),
                defer_prompt_size_check,
            )
            .await?;
        }

        let (custom_session_id, session_resume) = resolve_session_resume(args)?;
        validate_resume_all_usage(args, session_resume.as_ref())?;
        vtcode_commons::startup_trace::record_phase("validation", validation_phase);

        if session_resume.is_some() && args.command.is_some() {
            bail!(
                "--resume/--continue/--fork-session cannot be combined with other commands. Run the operation without a subcommand."
            );
        }

        let mut selection = resolve_runtime_model_selection(args, &config);
        let auth_phase = if startup_policy.resolve_provider_auth() {
            vtcode_commons::startup_trace::phase_started()
        } else {
            None
        };
        let codex_fallback_notice = if !startup_policy.resolve_provider_auth() {
            None
        } else {
            maybe_apply_codex_sidecar_fallback(
                &mut config,
                &loaded.workspace,
                &mut selection,
                loaded.first_run_occurred,
            )
            .await?
        };

        // Fail fast on an unknown provider before the terminal probe / TUI
        // starts, so an invalid `--provider` or broken `[agent].provider` yields
        // a clean, actionable error instead of an opaque mid-session failure.
        if startup_policy.validate_provider() {
            validate_runtime_provider(&config, &selection.provider)?;
        }

        // --- Parallelized / gated startup fan-out -------------------------------
        // Everything below depends only on `config`/`args`/`selection` (already
        // resolved above) and is mutually independent. Join the futures so the
        // disk I/O (dotfolder creation, guardian audit-log read, theme/config
        // load, provider auth probe) overlaps instead of running serially.
        // The tool-runtime initializers (gatekeeper, file/command caches, file
        // opener, session-archive, perf telemetry) remain enabled for every
        // path that can execute agent tools. AppServer intentionally skips
        // provider authentication but still needs these checks because its
        // proxy executes tools on the user's behalf.
        let skip_auth = !startup_policy.resolve_provider_auth();
        let skip_runtime_init = !startup_policy.initialize_runtime();

        let fit_terminal = startup_policy.run_terminal_probe() && !loaded.theme_chosen;
        let theme_fut = determine_theme(args, &config, fit_terminal, startup_policy.read_theme_preference());
        let dot_folder_fut = async {
            if startup_policy.initialize_dot_folder() {
                initialize_dot_folder().await.ok();
            }
        };
        let guardian_fut = async {
            if skip_runtime_init {
                return;
            }
            if let Err(e) = init_global_guardian(config.dotfile_protection.clone()).await {
                tracing::warn!("Failed to initialize dotfile protection: {}", e);
            }
        };
        let appliers_fut = async {
            if skip_runtime_init {
                return;
            }
            vtcode_core::utils::session_archive::apply_session_history_config_from_vtcode(&config);
            vtcode_tui_runtime::utils::ansi::apply_file_opener_config(config.file_opener);
            vtcode_core::telemetry::perf::initialize_perf_telemetry(&config.telemetry);
            vtcode_core::tools::cache::configure_file_cache(&config.optimization.file_read_cache);
            vtcode_core::tools::read_limits::configure_read_limits(&config.optimization.file_read_cache);
            vtcode_core::tools::command_cache::configure_command_cache(&config.optimization.command_cache);
            vtcode_core::utils::gatekeeper::initialize_gatekeeper(&config.security.gatekeeper, Some(&loaded.workspace));
        };
        let auth_fut = async {
            if skip_auth {
                return Ok::<_, anyhow::Error>((String::new(), None));
            }
            match resolve_runtime_provider_auth(
                &config,
                &loaded.workspace,
                &selection,
                loaded.first_run_occurred,
                args.command.as_ref(),
            )
            .await
            {
                Ok(api_key) => Ok((api_key, None)),
                Err(err) if startup_policy.allow_missing_provider_auth() => {
                    tracing::warn!("starting VT Code without provider auth: {err}");
                    Ok((String::new(), Some(format!("{err:#}"))))
                }
                Err(err) => Err(err),
            }
        };

        let (theme_res, _dot_folder_res, _guardian_done, _appliers_done, auth_res) =
            tokio::join!(theme_fut, dot_folder_fut, guardian_fut, appliers_fut, auth_fut);

        let theme_resolution = theme_res?;
        let theme_selection = theme_resolution.theme;

        // Only interactive sessions read or persist the user's theme
        // preference. Other commands use CLI/config/terminal/default values
        // without creating or changing user dot-config state.
        if startup_policy.persist_theme_preference() {
            let theme_changed = theme_resolution
                .loaded_dot_config
                .as_ref()
                .map(|dot| dot.preferences.theme.trim() != theme_selection.as_str())
                .unwrap_or(true);
            if theme_changed {
                update_theme_preference(&theme_selection).await.ok();
            }
        }
        vtcode_core::utils::dot_config::set_startup_user_config(if startup_policy.read_theme_preference() {
            theme_resolution.loaded_dot_config
        } else {
            None
        });

        let (api_key, provider_auth_error) = auth_res?;
        vtcode_commons::startup_trace::record_phase("auth", auth_phase);
        tracing::debug!(
            target = "vtcode.startup",
            phase = "auth_and_runtime",
            elapsed_ms = startup_start.elapsed().as_millis() as u64,
            "startup phase complete"
        );

        let agent_config =
            build_runtime_agent_config(args, &config, loaded.workspace.clone(), selection, api_key, theme_selection);

        // Explicit flags win; otherwise the persisted first-run permission
        // default applies so the wizard's choice survives restarts.
        let skip_confirmations = args.full_access
            || args.dangerously_skip_permissions
            || args.skip_confirmations
            || config.permissions.default_mode.skips_confirmations();

        // CLI validation: warn if prompt_cache_retention is set but model does not use Responses API
        if agent_config.provider.eq_ignore_ascii_case("openai")
            && let Some(retention) = agent_config.prompt_cache.providers.openai.prompt_cache_retention
            && retention != PromptCacheRetention::Unknown
        {
            // Use constants list to identify which models use Responses API
            if let Some(msg) = check_prompt_cache_retention_compat(&config, &agent_config.model, &agent_config.provider)
            {
                tracing::warn!("{}", msg);
            }
        }

        if let Some(msg) = check_openai_hosted_shell_compat(&config, &agent_config.model, &agent_config.provider) {
            tracing::warn!("{}", msg);
        }

        if let Some(notice) = codex_fallback_notice
            && !args.quiet
        {
            tracing::warn!("{notice}");
        }

        Ok(StartupContext {
            workspace: loaded.workspace,
            config,
            agent_config,
            provider_auth_error,
            skip_confirmations,
            full_auto_requested: loaded.full_auto_requested,
            automation_prompt: loaded.automation_prompt,
            primary_agent_explicitly_configured: loaded.primary_agent_explicitly_configured,
            session_resume,
            resume_show_all: args.all,
            custom_session_id,
            summarize_fork: args.summarize,
            planning_entry_source,
        })
    }
}

/// Defer work that nobody waits for until the first interactive frame has been
/// drawn: the warning-only prompt-size calculation, which non-interactive
/// diagnostics run synchronously during validation, and the model inventory,
/// so that `/model` opens on a current list.
pub(crate) fn defer_background_startup(config: &VTCodeConfig, workspace: &Path) {
    let config = config.clone();
    let workspace = workspace.to_path_buf();
    vtcode_commons::startup_trace::install_first_render_hook(move || {
        crate::agent::runloop::model_picker::prewarm_models(Some(workspace.clone()), Some(config.clone()));
        if config.agent.system_prompt_budget_warning {
            spawn_system_prompt_size_check(config, workspace);
        }
    });
}

/// Run the prompt-size check without making the caller wait for the tokenizer
/// vocabulary to load.
pub(crate) fn spawn_system_prompt_size_check(config: VTCodeConfig, workspace: PathBuf) {
    tokio::spawn(async move {
        validation::check_system_prompt_size(&config, &workspace).await;
    });
}

fn command_launches_tui(command: Option<&Commands>) -> bool {
    matches!(command, None | Some(Commands::Chat | Commands::ChatVerbose | Commands::Continue))
}

#[cfg(test)]
mod validation_tests;
