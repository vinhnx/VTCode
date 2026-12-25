use std::io::IsTerminal;
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use vtcode_config::api_keys::{
    CredentialSource, DiscoveredProvider, discover_available_providers_with_mode, provider_credential_detail_with_mode,
};
use vtcode_config::auth::AuthCredentialsStoreMode;
use vtcode_core::cli::args::{Cli, Commands};
use vtcode_core::config::constants::{llm_generation, tool_limits};
use vtcode_core::config::loader::{ConfigManager, VTCodeConfig};
use vtcode_core::config::models::Provider;
use vtcode_core::config::types::ReasoningEffortLevel;
use vtcode_core::config::{ConfigService, ConfigWriteRequest, ConfigWriteStrategy, ConfigWriteTarget};
use vtcode_core::initialize_dot_folder;
use vtcode_core::utils::dot_config::{WorkspaceTrustLevel, update_workspace_trust};
use vtcode_core::utils::file_utils::ensure_dir_exists_sync;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

use super::first_run_prompts::{
    default_model_for_provider, is_setup_interrupted, prompt_agent_mode, prompt_api_key_interactive,
    prompt_bundled_skills_consent, prompt_lightweight_model, prompt_model, prompt_permission_mode,
    prompt_persistent_memory, prompt_provider, prompt_reasoning_effort, prompt_trust, resolve_bundled_skills_answer,
    resolve_initial_persistent_memory_enabled, resolve_initial_provider,
};
use super::theme::{explicitly_recorded, theme_for_scheme_mode};
use vtcode_config::consent::BUNDLED_SKILLS_SETTING_PATH;
use vtcode_config::core::permissions::DefaultPermissionMode;

/// Whether the wizard finished and wrote its configuration, or the user
/// paused it. Cancellation is not a startup error: no workspace state has
/// been committed and `vtcode setup` can resume at any time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupOutcome {
    Completed,
    Paused,
}

/// Drive the first-run interactive setup wizard when a workspace lacks VT Code artifacts.
pub(crate) async fn maybe_run_first_run_setup(args: &Cli, workspace: &Path, config: &mut VTCodeConfig) -> Result<bool> {
    if !is_fresh_workspace(workspace) {
        return Ok(false);
    }

    if args.provider.is_some() || args.model.is_some() {
        return Ok(false);
    }

    // Setup completion is per-workspace state: the wizard writes an explicit
    // workspace-layer `agent.provider` (the same signal the Desktop client
    // receives as `setupCompleted`). A provider recorded only in the user
    // layer is the suggestion the wizard preselects, never a suppressor —
    // otherwise one early choice (or one picker experiment that reached the
    // user layer) would silently route every later workspace and the wizard
    // could never be offered again. Struct defaults fill the effective
    // fields on every install, so only the explicit workspace key counts.
    if workspace_setup_recorded(workspace) {
        return Ok(false);
    }

    // Automatic setup requires an interactive terminal: without a TTY the
    // wizard could only accept silent defaults while writing configuration
    // files as a side effect of an unrelated invocation (including test
    // harnesses). Explicit `vtcode setup` always runs; its text fallbacks
    // handle piped stdin.
    if !std::io::stdin().is_terminal() {
        return Ok(false);
    }

    if let Some(command) = &args.command {
        match command {
            Commands::Chat | Commands::ChatVerbose => {}
            _ => return Ok(false),
        }
    }

    let full_auto_requested = args.full_auto.is_some();
    let non_interactive = args.skip_confirmations || full_auto_requested;
    let mode = if non_interactive {
        SetupMode::NonInteractive
    } else {
        SetupMode::Interactive
    };

    // The palette probe owns the terminal until its replies are in. Setup on
    // top of it would echo late replies as text, and the probe would then
    // turn off the raw mode that the prompts rely on.
    crate::agent::probe::finish_terminal_palette_probe().await;
    let outcome = run_first_run_setup(workspace, config, mode).await?;
    Ok(outcome == SetupOutcome::Completed)
}

enum SetupMode {
    Interactive,
    NonInteractive,
}

/// Interactive wizard steps, in prompt order. Kept as one table so the
/// progress counter cannot drift from the prompts when steps are added or
/// reordered. Steps whose answer is discovered rather than asked still render
/// a confirmation line, so their number remains truthful.
const SETUP_STEP_TITLES: [&str; 10] = [
    "Provider",
    "API key",
    "Model",
    "Lightweight model",
    "Reasoning effort",
    "Persistent memory",
    "Workspace trust",
    "Permission mode",
    "Agent mode",
    "Bundled skills",
];

fn step_header(current: u8, title: &str) -> String {
    format!("Step {current} of {} — {title}", SETUP_STEP_TITLES.len())
}

/// The model the wizard suggests for `provider`. A route the user already
/// recorded (explicit model key for the same provider, or a kept custom
/// provider) is suggested verbatim so completing the wizard in a fresh
/// workspace can never silently reset their global default to a flagship;
/// anything else gets the provider's current flagship.
fn suggested_model(workspace: &Path, config: &VTCodeConfig, provider: Provider, keep_custom: bool) -> String {
    let recorded_provider = config.agent.provider.trim();
    if keep_custom
        || (provider.as_ref().eq_ignore_ascii_case(recorded_provider)
            && explicitly_recorded(workspace, "agent.default_model"))
    {
        return config.agent.default_model.clone();
    }
    default_model_for_provider(provider).to_string()
}

/// Whether setup already completed for this workspace: an explicit
/// `agent.provider` in the workspace layer. Struct defaults always populate
/// the effective field, so only the explicit workspace key counts; resolving
/// failures fail closed (skip the wizard).
fn workspace_setup_recorded(workspace: &Path) -> bool {
    match ConfigManager::load_from_workspace(workspace) {
        Ok(manager) => manager.has_explicit_dotted_key_in_workspace("agent.provider"),
        Err(error) => {
            tracing::warn!(%error, "Could not load configuration; skipping first-run setup");
            true
        }
    }
}

fn is_fresh_workspace(workspace: &Path) -> bool {
    let explicit_override = vtcode_config::loader::explicit_config_path();
    if let Some(path) = explicit_override {
        // A session-explicit config file is the workspace's config source:
        // when it exists the workspace is not fresh, regardless of whether
        // the default `vtcode.toml` paths exist.
        return !path.exists();
    }
    let config_path = workspace.join("vtcode.toml");
    let dot_dir = workspace.join(".vtcode");
    !config_path.exists() && !dot_dir.exists()
}

async fn run_first_run_setup(workspace: &Path, config: &mut VTCodeConfig, mode: SetupMode) -> Result<SetupOutcome> {
    initialize_dot_folder().await.ok();

    if !workspace.exists() {
        return Err(anyhow!("Workspace '{}' does not exist for setup", workspace.display()));
    }

    // Do not create workspace artifacts before answers are committed. A
    // cancelled or failed wizard must leave the workspace fresh so the
    // automatic first-run path can offer setup again on the next launch.
    let mut renderer = AnsiRenderer::stdout();
    renderer.line(MessageStyle::Status, "VT Code — First-time setup wizard")?;

    // Discover providers that already have a usable credential (shell-exported
    // env vars, loaded .env, OS keyring, OAuth, managed auth, or local). This
    // drives the provider list's "ready" markers and the default cursor, and
    // lets the API-key prompt skip re-pasting keys the user already has.
    let storage_mode = config.agent.credential_storage_mode;
    let discovered = discover_available_providers_with_mode(storage_mode);
    render_discovery_summary(&mut renderer, &discovered)?;

    // Ask-first consent is recorded once in the user layer; later workspaces reuse it.
    let prior_consent = resolve_bundled_skills_answer(workspace);

    // Same primary-agent catalog the desktop mode picker offers.
    let workspace_for_modes = workspace.to_path_buf();
    let agent_specs = tokio::task::spawn_blocking(move || {
        vtcode_config::discover_subagents(&vtcode_config::SubagentDiscoveryInput::new(workspace_for_modes))
            .map(|discovered| {
                discovered
                    .effective
                    .into_iter()
                    .filter(vtcode_config::SubagentSpec::is_primary)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();

    type SetupAnswers = (
        Provider,
        String,
        String,
        ReasoningEffortLevel,
        bool,
        WorkspaceTrustLevel,
        DefaultPermissionMode,
        String,
        Option<bool>,
        bool,
    );
    let answers = (|| -> Result<SetupAnswers> {
        match mode {
            SetupMode::Interactive => {
                renderer.line(
                    MessageStyle::Status,
                    "Let's configure your default provider, model, lightweight model route, reasoning effort, persistent memory, workspace trust, permission mode, and agent mode.",
                )?;
                renderer.line(MessageStyle::Status, "Press Enter to accept the suggested value in brackets.")?;
                renderer.line(MessageStyle::Info, "")?;

                renderer.line(MessageStyle::Status, &step_header(1, SETUP_STEP_TITLES[0]))?;
                let initial_provider = resolve_initial_provider(config, &discovered);
                let custom_provider = config
                    .custom_provider(config.agent.provider.trim())
                    .map(|provider| provider.name.clone());
                let provider_choice = prompt_provider(
                    &mut renderer,
                    initial_provider,
                    &discovered,
                    &config.providers_whitelist,
                    custom_provider.as_deref(),
                )?;
                let keep_custom_provider = provider_choice.is_none();
                let provider = provider_choice.unwrap_or(initial_provider);
                renderer.line(MessageStyle::Info, "")?;

                // Interactive API key entry — skips the paste prompt when the key is
                // already in the environment or OS keyring; stores pasted keys in
                // the OS keyring (not workspace .env).
                renderer.line(MessageStyle::Status, &step_header(2, SETUP_STEP_TITLES[1]))?;
                prompt_api_key_interactive(&mut renderer, provider, storage_mode)?;
                renderer.line(MessageStyle::Info, "")?;

                renderer.line(MessageStyle::Status, &step_header(3, SETUP_STEP_TITLES[2]))?;
                let default_model = suggested_model(workspace, config, provider, keep_custom_provider);
                let model = prompt_model(&mut renderer, provider, &default_model)?;
                renderer.line(MessageStyle::Info, "")?;

                renderer.line(MessageStyle::Status, &step_header(4, SETUP_STEP_TITLES[3]))?;
                let lightweight_model = prompt_lightweight_model(&mut renderer, provider, &model)?;
                renderer.line(MessageStyle::Info, "")?;

                renderer.line(MessageStyle::Status, &step_header(5, SETUP_STEP_TITLES[4]))?;
                let reasoning = prompt_reasoning_effort(&mut renderer, config.agent.reasoning_effort)?;
                renderer.line(MessageStyle::Info, "")?;

                renderer.line(MessageStyle::Status, &step_header(6, SETUP_STEP_TITLES[5]))?;
                let persistent_memory =
                    prompt_persistent_memory(&mut renderer, resolve_initial_persistent_memory_enabled(config))?;
                renderer.line(MessageStyle::Info, "")?;

                renderer.line(MessageStyle::Status, &step_header(7, SETUP_STEP_TITLES[6]))?;
                let trust = prompt_trust(&mut renderer, WorkspaceTrustLevel::ToolsPolicy)?;
                renderer.line(MessageStyle::Info, "")?;

                renderer.line(MessageStyle::Status, &step_header(8, SETUP_STEP_TITLES[7]))?;
                let permission_mode = prompt_permission_mode(&mut renderer, config.permissions.default_mode)?;
                renderer.line(MessageStyle::Info, "")?;

                renderer.line(MessageStyle::Status, &step_header(9, SETUP_STEP_TITLES[8]))?;
                let agent_name = prompt_agent_mode(&mut renderer, &agent_specs, &config.default_primary_agent)?;
                renderer.line(MessageStyle::Info, "")?;

                renderer.line(MessageStyle::Status, &step_header(10, SETUP_STEP_TITLES[9]))?;
                let consent = match prior_consent {
                    Some(allowed) => {
                        renderer.line(
                            MessageStyle::Info,
                            &format!("Bundled skills: already {}.", if allowed { "allowed" } else { "declined" }),
                        )?;
                        renderer.line(MessageStyle::Info, "")?;
                        allowed
                    }
                    None => {
                        let allowed = prompt_bundled_skills_consent(&mut renderer)?;
                        renderer.line(MessageStyle::Info, "")?;
                        allowed
                    }
                };

                Ok((
                    provider,
                    model,
                    lightweight_model,
                    reasoning,
                    persistent_memory,
                    trust,
                    permission_mode,
                    agent_name,
                    Some(consent),
                    keep_custom_provider,
                ))
            }
            SetupMode::NonInteractive => {
                renderer.line(
                    MessageStyle::Status,
                    "Non-interactive setup flags detected. Applying defaults without prompts.",
                )?;
                renderer.line(
                    MessageStyle::Info,
                    "Flags apply to this run only; persisted defaults are not weakened by them.",
                )?;
                renderer.line(MessageStyle::Info, "")?;

                let provider = resolve_initial_provider(config, &discovered);
                // Non-interactive completion must preserve a recorded route
                // exactly like pressing Enter everywhere interactively would:
                // a kept custom provider or an explicit model for the
                // resolved provider is never reset to a flagship.
                let keep_custom_provider = config.custom_provider(config.agent.provider.trim()).is_some();
                let model = suggested_model(workspace, config, provider, keep_custom_provider);
                let lightweight_model = String::new();
                let reasoning = config.agent.reasoning_effort;
                let persistent_memory = resolve_initial_persistent_memory_enabled(config);
                // One-shot CLI flags change this run's policy through
                // `StartupPolicy`; they must never become the user's durable
                // trust or permission default for later sessions/workspaces.
                let (trust, permission_mode) = resolve_non_interactive_defaults(config);
                let agent_name = config.default_primary_agent.clone();

                renderer.line(MessageStyle::Info, &format!("Provider: {}", provider.label()))?;
                renderer.line(MessageStyle::Info, &format!("Model: {model}"))?;
                renderer.line(MessageStyle::Info, "Lightweight model: Automatic (same-provider lightweight route)")?;
                renderer.line(MessageStyle::Info, &format!("Reasoning effort: {}", reasoning.as_str()))?;
                renderer.line(
                    MessageStyle::Info,
                    &format!("Persistent memory: {}", persistent_memory_label(persistent_memory)),
                )?;
                renderer.line(MessageStyle::Info, &api_key_hint(provider, storage_mode))?;
                renderer.line(MessageStyle::Info, &format!("Workspace trust: {}", trust_label(trust)))?;
                renderer.line(
                    MessageStyle::Info,
                    &format!("Permission mode: {}", permission_mode_label(permission_mode)),
                )?;
                renderer.line(MessageStyle::Info, &format!("Agent mode: {agent_name}"))?;
                match prior_consent {
                    Some(allowed) => renderer.line(
                        MessageStyle::Info,
                        &format!("Bundled skills: already {}.", if allowed { "allowed" } else { "declined" }),
                    )?,
                    None => renderer.line(
                        MessageStyle::Info,
                        "Bundled skills: not asked (non-interactive) — staying uninstalled until you allow them.",
                    )?,
                }
                renderer.line(MessageStyle::Info, "")?;

                Ok((
                    provider,
                    model,
                    lightweight_model,
                    reasoning,
                    persistent_memory,
                    trust,
                    permission_mode,
                    agent_name,
                    prior_consent,
                    keep_custom_provider,
                ))
            }
        }
    })();
    let (
        provider,
        model,
        lightweight_model,
        reasoning,
        persistent_memory,
        trust,
        permission_mode,
        agent_name,
        consent,
        keep_custom_provider,
    ) = match answers {
        Ok(answers) => answers,
        Err(error) if is_setup_interrupted(&error) => {
            renderer.line(MessageStyle::Status, "Setup paused — nothing was saved. Run `vtcode setup` to continue.")?;
            return Ok(SetupOutcome::Paused);
        }
        Err(error) => return Err(error),
    };

    let workspace_dot_dir = workspace.join(".vtcode");
    ensure_dir_exists_sync(&workspace_dot_dir)
        .with_context(|| format!("Failed to create workspace .vtcode directory at {}", workspace_dot_dir.display()))?;

    let selected_config_path = vtcode_config::loader::explicit_config_path();
    let is_explicit_config = selected_config_path.is_some();
    let config_path = selected_config_path.unwrap_or_else(|| workspace.join("vtcode.toml"));
    renderer.line(MessageStyle::Status, &format!("Saving your configuration to {} ...", config_path.display()))?;

    // Compute provider key once to avoid repeated allocations from `to_string()`.
    // A kept custom provider is opaque to the built-in picker: restore its
    // exact name after apply_selection so an explicit rerun cannot clobber it.
    let original_provider = config.agent.provider.clone();
    let provider_key = resolve_provider_key(provider, &original_provider, keep_custom_provider);
    if keep_custom_provider {
        renderer.line(
            MessageStyle::Info,
            &format!("Keeping custom provider '{original_provider}'. Change its model in vtcode.toml if needed."),
        )?;
    } else {
        config.agent.api_key_env = provider.default_api_key_env().to_owned();
    }
    apply_selection(
        config,
        &provider_key,
        &model,
        &lightweight_model,
        reasoning,
        persistent_memory,
        permission_mode,
        &agent_name,
    );
    if keep_custom_provider {
        config.agent.provider = original_provider;
    }
    apply_default_theme(workspace, config);

    // Commit order is load-bearing: home-scoped writes land BEFORE the
    // workspace file. A failure in the workspace save then leaves the
    // workspace un-setup, so the next launch re-offers this wizard and
    // replays idempotently — instead of marking the workspace set up while
    // the global route it depended on is only partially persisted.
    //
    // Provider/model/permission choices are home-scoped: record them in the
    // user layer so later workspaces inherit them as their suggested default
    // (a fresh workspace still offers this wizard, preselected with them).
    // An explicit `vtcode setup` rerun intentionally refreshes them.
    let permission_value = toml::Value::try_from(permission_mode).context("Failed to serialize permission mode")?;
    for (path, value) in [
        ("agent.provider", toml::Value::String(provider_key.clone())),
        ("agent.default_model", toml::Value::String(model.clone())),
        ("agent.api_key_env", toml::Value::String(config.agent.api_key_env.clone())),
        ("permissions.default_mode", permission_value),
    ] {
        ConfigService::write(ConfigWriteRequest {
            workspace: workspace.to_path_buf(),
            target: ConfigWriteTarget::User,
            path: path.to_string(),
            value,
            strategy: ConfigWriteStrategy::Replace,
            expected_layer_version: None,
        })
        .with_context(|| format!("Failed to persist {path} to the user configuration"))?;
    }

    let save_result = if is_explicit_config {
        ConfigManager::save_config_to_path(&config_path, config)
    } else {
        ConfigManager::save_repository_config_to_path(&config_path, config)
    };
    save_result.with_context(|| format!("Failed to write initial configuration to {}", config_path.display()))?;

    // Consent is home-scoped, so a fresh answer goes to the user layer (not
    // the workspace file). Pre-existing answers are never rewritten here.
    if prior_consent.is_none()
        && let Some(allowed) = consent
    {
        ConfigService::write(ConfigWriteRequest {
            workspace: workspace.to_path_buf(),
            target: ConfigWriteTarget::User,
            path: BUNDLED_SKILLS_SETTING_PATH.to_string(),
            value: toml::Value::Boolean(allowed),
            strategy: ConfigWriteStrategy::Replace,
            expected_layer_version: None,
        })
        .with_context(|| "Failed to persist bundled-skills consent to the user configuration")?;
    }

    update_workspace_trust(workspace, trust)
        .await
        .with_context(|| format!("Failed to persist workspace trust level for {}", workspace.display()))?;

    renderer.line(MessageStyle::Info, "")?;
    let summary = SetupSummary {
        provider,
        model: &model,
        lightweight_model: &lightweight_model,
        reasoning,
        persistent_memory_enabled: persistent_memory,
        trust,
        permission_mode,
        agent_name: &agent_name,
        storage_mode,
        bundled_skills_consent: consent,
    };
    render_setup_summary(&mut renderer, &summary)?;
    renderer.line(MessageStyle::Status, super::SETUP_RERUN_HINT)?;
    renderer.line(MessageStyle::Info, "")?;

    Ok(SetupOutcome::Completed)
}

fn apply_selection(
    config: &mut VTCodeConfig,
    provider_key: &str,
    model: &str,
    lightweight_model: &str,
    reasoning: ReasoningEffortLevel,
    persistent_memory_enabled: bool,
    permission_mode: DefaultPermissionMode,
    agent_name: &str,
) {
    config.agent.provider = provider_key.to_owned();
    config.agent.default_model = model.to_owned();
    config.agent.small_model.model = lightweight_model.to_owned();
    config.agent.reasoning_effort = reasoning;
    config.default_primary_agent = agent_name.to_owned();
    config.permissions.default_mode = permission_mode;
    config.features.memories = persistent_memory_enabled;
    config.agent.persistent_memory.enabled = persistent_memory_enabled;
    config.agent.max_conversation_turns = tool_limits::DEFAULT_MAX_CONVERSATION_TURNS;
    config.agent.temperature = llm_generation::DEFAULT_TEMPERATURE;
}

/// Setup writes the theme out, which then counts as the user's choice, so an
/// unset theme must already fit the terminal. A recorded theme is kept.
fn apply_default_theme(workspace: &Path, config: &mut VTCodeConfig) {
    if !explicitly_recorded(workspace, "agent.theme") {
        config.agent.theme = theme_for_scheme_mode(config.ui.color_scheme_mode).to_owned();
    }
}

/// Inputs for the setup completion summary, bundled to keep the render
/// helpers readable as wizard steps grow.
struct SetupSummary<'a> {
    provider: Provider,
    model: &'a str,
    lightweight_model: &'a str,
    reasoning: ReasoningEffortLevel,
    persistent_memory_enabled: bool,
    trust: WorkspaceTrustLevel,
    permission_mode: DefaultPermissionMode,
    agent_name: &'a str,
    storage_mode: AuthCredentialsStoreMode,
    bundled_skills_consent: Option<bool>,
}

fn render_setup_summary(renderer: &mut AnsiRenderer, summary: &SetupSummary) -> Result<()> {
    for (style, line) in setup_summary_lines(summary) {
        renderer.line(style, &line)?;
    }
    renderer.line(MessageStyle::Info, "")?;
    Ok(())
}

fn setup_summary_lines(summary: &SetupSummary) -> Vec<(MessageStyle, String)> {
    // The capability tour lives in the session's welcome highlights; a wall
    // of tips after ten prompts only buries the decisions the user just made.
    vec![
        (
            MessageStyle::Status,
            format!(
                "Setup complete. Provider: {} • Model: {} • Lightweight: {} • Reasoning: {}",
                summary.provider.label(),
                summary.model,
                lightweight_model_label(summary.lightweight_model, summary.model),
                summary.reasoning.as_str()
            ),
        ),
        (
            MessageStyle::Info,
            format!(
                "Primary agent: {} • Persistent memory: {} • Trust: {} • Permissions: {}",
                summary.agent_name,
                persistent_memory_label(summary.persistent_memory_enabled),
                trust_label(summary.trust),
                permission_mode_label(summary.permission_mode),
            ),
        ),
        (MessageStyle::Status, format!("Auth: {}", api_key_hint(summary.provider, summary.storage_mode))),
        (MessageStyle::Info, format!("Bundled skills: {}", consent_label(summary.bundled_skills_consent))),
        (MessageStyle::Info, vtcode_config::consent::CONSENT_MCP_DISCLOSURE.to_string()),
    ]
}

fn lightweight_model_label(lightweight_model: &str, model: &str) -> String {
    if lightweight_model.trim().is_empty() {
        "automatic".to_string()
    } else if lightweight_model == model {
        "main model".to_string()
    } else {
        lightweight_model.to_string()
    }
}

fn persistent_memory_label(enabled: bool) -> &'static str {
    if enabled { "On" } else { "Off" }
}

fn api_key_hint(provider: Provider, storage_mode: AuthCredentialsStoreMode) -> String {
    if provider.is_local() {
        return "No API key required for local provider.".to_string();
    }
    if provider.uses_managed_auth() {
        return format!("Run `vtcode login {}` to authenticate.", provider);
    }
    match provider_credential_detail_with_mode(provider, storage_mode) {
        Some(detail) => match detail.source {
            CredentialSource::Env => {
                let var = detail.env_var.unwrap_or_else(|| provider.default_api_key_env());
                format!("Using {var} from your environment.")
            }
            CredentialSource::Workspace => {
                let var = detail.env_var.unwrap_or_else(|| provider.default_api_key_env());
                format!("Using {var} from the workspace .env.")
            }
            CredentialSource::SecureStorage => {
                format!("Using the {} key from your OS keyring.", provider.label())
            }
            CredentialSource::OAuth => {
                format!("Using your active {} OAuth session.", provider.label())
            }
            CredentialSource::ManagedAuth | CredentialSource::Local => {
                format!("{} is ready.", provider.label())
            }
        },
        None => format!("Set {} in your environment, or add it with `/secret`.", provider.default_api_key_env()),
    }
}

/// Print a one-line summary of which providers already have a usable credential,
/// so the user knows they can pick any of them without re-entering a key.
fn render_discovery_summary(renderer: &mut AnsiRenderer, discovered: &[DiscoveredProvider]) -> Result<()> {
    // Only "real" credentials (env/workspace/keyring/OAuth) are worth advertising — local
    // and managed-auth providers are always nominally ready but not what most
    // users are choosing between on first run.
    let ready: Vec<&DiscoveredProvider> = discovered
        .iter()
        .filter(|d| {
            matches!(
                d.source,
                CredentialSource::Env
                    | CredentialSource::Workspace
                    | CredentialSource::SecureStorage
                    | CredentialSource::OAuth
            )
        })
        .collect();

    if ready.is_empty() {
        // No real credentials — but local providers (Ollama / LM Studio /
        // llama.cpp) need no key, so the user is not stuck. Mention them so the
        // empty state has a concrete next step rather than a dead end.
        let local: Vec<&str> = discovered
            .iter()
            .filter(|d| matches!(d.source, CredentialSource::Local))
            .map(|d| d.provider.label())
            .collect();
        let local_hint = if local.is_empty() {
            String::new()
        } else {
            format!(" You can also use a local provider ({}) — no key required.", local.join(", "))
        };
        renderer.line(
            MessageStyle::Info,
            &format!(
                "No provider API keys found in your environment or OS keyring. You can add one with `/secret`, export one (e.g. in ~/.zshrc) and rerun `vtcode setup`, or press Enter to skip.{local_hint}"
            ),
        )?;
    } else {
        // Surface the specific env var that was found so the user knows
        // exactly what vtcode read (e.g. GOOGLE_API_KEY vs GEMINI_API_KEY).
        let labels: Vec<String> = ready
            .iter()
            .map(|d| match d.env_var {
                Some(var) => format!("{} ({var})", d.provider.label()),
                None => d.provider.label().to_string(),
            })
            .collect();
        renderer.line(
            MessageStyle::Status,
            &format!("Found credentials for: {}. Pick any of these — no need to re-enter a key.", labels.join(", ")),
        )?;
    }
    renderer.line(MessageStyle::Info, "")?;
    Ok(())
}

/// Non-interactive setup records the user's configured defaults, not the
/// one-shot flags that selected this mode. Keeping this pure makes the
/// "flags are session-only" contract directly testable.
fn resolve_non_interactive_defaults(config: &VTCodeConfig) -> (WorkspaceTrustLevel, DefaultPermissionMode) {
    (WorkspaceTrustLevel::ToolsPolicy, config.permissions.default_mode)
}

/// The provider string written to config. A kept custom provider is opaque to
/// the built-in picker, so its original name wins over the picker's default.
fn resolve_provider_key(provider: Provider, original: &str, keep_custom: bool) -> String {
    if keep_custom {
        original.to_owned()
    } else {
        provider.to_string()
    }
}

fn trust_label(level: WorkspaceTrustLevel) -> &'static str {
    match level {
        WorkspaceTrustLevel::ToolsPolicy => "Tools policy",
        WorkspaceTrustLevel::FullAuto => "Full auto",
    }
}

fn permission_mode_label(mode: DefaultPermissionMode) -> &'static str {
    match mode {
        DefaultPermissionMode::Ask => "Ask",
        DefaultPermissionMode::AutoApprove => "Auto-approve",
    }
}

/// Explicit re-run entry for `vtcode setup`: same wizard, no freshness gate.
pub(crate) async fn run_setup_wizard(workspace: &Path, config: &mut VTCodeConfig) -> Result<()> {
    // Startup probes the terminal only for chat, so ask it here: setup needs to
    // know whether the background is light before it picks a theme.
    crate::agent::probe::await_terminal_palette_probe().await;
    let _outcome = run_first_run_setup(workspace, config, SetupMode::Interactive).await?;
    Ok(())
}

fn consent_label(consent: Option<bool>) -> &'static str {
    match consent {
        Some(true) => "allowed",
        Some(false) => "declined (VT Code works without them; re-enable in /config)",
        None => "not asked — staying uninstalled until allowed",
    }
}

#[cfg(test)]
mod tests;
