use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use vtcode_commons::config_keys::ConfigKey;
use vtcode_core::cli::args::Cli;
use vtcode_core::config::loader::{ConfigBuilder, VTCodeConfig, set_explicit_config_path};
use vtcode_core::config::{ConfigService, ConfigWriteRequest, ConfigWriteStrategy, ConfigWriteTarget};
use vtcode_core::utils::validation::validate_path_exists;

use super::first_run::maybe_run_first_run_setup;
use super::validation::{parse_cli_config_entries, resolve_config_path, resolve_workspace_path};
use vtcode_core::config::loader::ConfigManager;

pub(super) struct LoadedStartupConfig {
    pub(super) workspace: PathBuf,
    pub(super) config: VTCodeConfig,
    pub(super) first_run_occurred: bool,
    pub(super) full_auto_requested: bool,
    pub(super) automation_prompt: Option<String>,
    pub(super) primary_agent_explicitly_configured: bool,
    /// Whether a config layer or this run's setup settled `agent.theme`.
    pub(super) theme_chosen: bool,
}

pub(super) async fn load_startup_config(args: &Cli) -> Result<LoadedStartupConfig> {
    let workspace_override = args.workspace_path.clone().or_else(|| args.workspace.clone());

    let workspace = resolve_workspace_path(workspace_override).context("Failed to resolve workspace directory")?;
    if args.workspace_path.is_some() {
        validate_path_exists(&workspace, "Workspace")?;
    }

    let (cli_config_path_override, inline_config_overrides) = parse_cli_config_entries(&args.config);
    let env_config_path_override = std::env::var("VTCODE_CONFIG_PATH").ok().and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(PathBuf::from(trimmed))
        }
    });
    let config_path_override = cli_config_path_override.or(env_config_path_override);

    let mut builder = ConfigBuilder::new().workspace(workspace.clone());
    let resolved_explicit_path = match config_path_override {
        Some(path_override) => {
            let resolved_path = resolve_config_path(&workspace, &path_override);
            builder = builder.config_file(resolved_path.clone());
            Some(resolved_path)
        }
        None => None,
    };
    // Unconditionally synchronize the session override so a previous
    // `load_startup_config` in the same process (e.g. a test or a reload)
    // cannot leak a stale explicit path into this load.
    set_explicit_config_path(resolved_explicit_path.clone());

    if !inline_config_overrides.is_empty() {
        builder = builder.cli_overrides(&inline_config_overrides);
    }

    if let Some(ref model) = args.model {
        builder = builder.cli_override(ConfigKey::DEFAULT_MODEL.to_owned(), toml::Value::String(model.clone()));
    }

    let config_phase = std::time::Instant::now();
    let manager = match builder.build() {
        Ok(manager) => manager,
        Err(error) if super::is_config_reset_command(args) => {
            // The reset service can repair the selected malformed layer, so
            // do not make a broken effective stack prevent `config reset`
            // from reaching that service. Reset does not need provider auth,
            // model validation, or any agent runtime initialization.
            tracing::warn!("Configuration could not be loaded before reset: {error:#}");
            return Ok(LoadedStartupConfig {
                workspace,
                config: VTCodeConfig::default(),
                first_run_occurred: false,
                full_auto_requested: false,
                automation_prompt: None,
                primary_agent_explicitly_configured: false,
                theme_chosen: false,
            });
        }
        Err(error) => return Err(error).context("Failed to load configuration"),
    };
    let config_duration = config_phase.elapsed();
    if let Some(timing) = manager.phase_timing() {
        tracing::debug!(target = "vtcode.startup", ?timing, "configuration phases recorded");
        vtcode_commons::startup_trace::record_duration(
            "config_path_resolution",
            std::time::Duration::from_micros(timing.path_resolution_us),
        );
        vtcode_commons::startup_trace::record_duration(
            "config_layer_loading",
            std::time::Duration::from_micros(timing.layer_loading_us),
        );
        vtcode_commons::startup_trace::record_duration(
            "config_merge_and_parse",
            std::time::Duration::from_micros(timing.merge_and_parse_us),
        );
        vtcode_commons::startup_trace::record_duration(
            "config_validation",
            std::time::Duration::from_micros(timing.validation_us),
        );
    }
    vtcode_commons::startup_trace::record_duration("config_loading", config_duration);
    // Borrow-only presence scan: avoids a second full TOML merge
    // (`effective_config()`) on every launch; `manager.config()` below is the
    // single owned clone for this startup.
    let primary_agent_explicitly_configured = manager.has_explicit_top_level_key("default_primary_agent");
    let theme_recorded = manager.has_explicit_dotted_key("agent.theme");
    let mut config = manager.config().clone();
    apply_cli_provider_selection(&mut config, args);
    migrate_aux_provider_preferences(&mut config, &manager, &workspace, args.provider.is_some()).await;

    // Install the configured HTTP timeout defaults before any outbound client
    // is built (provider probes, update check, marketplace). Live reload
    // re-installs them from the same resolver.
    vtcode_commons::http::install_http_tls_policy(config.security.post_quantum_tls)
        .context("failed to install the configured post-quantum TLS policy")?;
    vtcode_commons::http::install_http_timeouts(config.timeouts.http_timeouts());

    let (full_auto_requested, automation_prompt) = match args.full_auto.clone() {
        Some(value) if value.trim().is_empty() => (true, None),
        Some(value) => (true, Some(value)),
        None => (false, None),
    };

    let first_run_occurred = maybe_run_first_run_setup(args, &workspace, &mut config).await?;

    if automation_prompt.is_some() && args.command.is_some() {
        bail!("--auto/--full-auto with a prompt cannot be combined with other commands. Provide only the prompt.");
    }

    Ok(LoadedStartupConfig {
        workspace,
        config,
        first_run_occurred,
        full_auto_requested,
        automation_prompt,
        primary_agent_explicitly_configured,
        theme_chosen: theme_recorded || first_run_occurred,
    })
}

/// Apply the CLI `--provider` override on top of the configured provider.
///
/// `agent.api_key_env` is a single agent-wide variable rather than a
/// provider-scoped one, so it belongs to whichever provider `agent.provider`
/// selected. Switching providers on the CLI must therefore **not** inherit the
/// previous provider's variable: an explicit `--provider openai` with
/// `OPENAI_API_KEY` set would otherwise keep resolving a stale merge-gateway
/// variable and fail auth.
///
/// Provider-scoped overrides (`provider_overrides`, `custom_providers`) and an
/// explicit `--api-key-env` still take precedence later in
/// `resolve_runtime_model_selection`, so only the agent-wide fallback is reset.
fn apply_cli_provider_selection(config: &mut VTCodeConfig, args: &Cli) {
    let Some(ref provider) = args.provider else {
        return;
    };
    let requested = provider.trim();
    if requested.is_empty() {
        return;
    }
    if !config.agent.provider.eq_ignore_ascii_case(requested) {
        config.agent.api_key_env = vtcode_core::config::api_keys::api_key_env_var(requested);
    }
    config.agent.provider = requested.to_owned();
}

/// Migrate a legacy auxiliary provider choice into the canonical user layer,
/// once. The auxiliary global `config.toml` (`[preferences] default_provider`
/// / `default_model`, including legacy bare top-level keys) used to act as a
/// shadow default layer: any picker selection landed there and silently
/// routed every later workspace, even to a local provider the user had only
/// been experimenting with. The canonical `vtcode.toml` layers are now the
/// only remembered default, so a non-default auxiliary choice migrates into
/// the user layer (visible in one inspectable file) and the auxiliary keys
/// clear. Migration failures leave the auxiliary file untouched for the next
/// launch and never block startup.
async fn migrate_aux_provider_preferences(
    config: &mut VTCodeConfig,
    manager: &ConfigManager,
    workspace: &Path,
    cli_provider_override: bool,
) {
    let provider_explicit = explicit_agent_key(manager, "provider") || cli_provider_override;
    let model_explicit = explicit_agent_key(manager, "default_model");
    if provider_explicit && model_explicit {
        return;
    }

    // The write path refuses symlinked canonical files. Detect that once per
    // launch instead of paying a full failed write (and log line) on every
    // startup for dotfiles-managed configs; the auxiliary choice stays put.
    if let Some(user_path) = manager.preferred_user_config_path()
        && let Ok(metadata) = std::fs::symlink_metadata(&user_path)
        && metadata.file_type().is_symlink()
    {
        tracing::warn!(
            "Skipping auxiliary provider migration; canonical user config is a symlink ({})",
            user_path.display()
        );
        return;
    }

    let dot = match vtcode_core::utils::dot_config::load_user_config().await {
        Ok(dot) => dot,
        Err(_) => return,
    };

    let effective_provider = config.agent.provider.clone();
    let Some(migration) =
        aux_provider_migration(&dot.preferences, provider_explicit, model_explicit, &effective_provider)
    else {
        return;
    };
    let mut writes: Vec<(&str, String)> = Vec::new();
    if let Some(provider) = &migration.provider {
        writes.push(("agent.provider", provider.clone()));
    }
    if let Some(model) = &migration.model {
        writes.push(("agent.default_model", model.clone()));
    }
    // Apply each successful write to this launch immediately. A partial
    // failure keeps the auxiliary file for the next launch (whose coherent
    // model-only leg retries the missing half) instead of discarding state.
    let mut all_written = true;
    let mut provider_written = false;
    let mut model_written = false;
    for (path, value) in &writes {
        let request = ConfigWriteRequest {
            workspace: workspace.to_path_buf(),
            target: ConfigWriteTarget::User,
            path: (*path).to_string(),
            value: toml::Value::String(value.clone()),
            strategy: ConfigWriteStrategy::Replace,
            expected_layer_version: None,
        };
        match ConfigService::write(request) {
            Ok(_) => {
                if *path == "agent.provider" {
                    provider_written = true;
                } else {
                    model_written = true;
                }
            }
            Err(error) => {
                all_written = false;
                tracing::warn!(%error, %path, "Failed to migrate auxiliary provider preference into user configuration");
            }
        }
    }

    if provider_written && let Some(provider) = &migration.provider {
        config.agent.provider = provider.clone();
        let current_env = config.agent.api_key_env.trim().to_owned();
        if current_env.is_empty()
            || current_env.eq_ignore_ascii_case(vtcode_core::config::constants::defaults::DEFAULT_API_KEY_ENV)
        {
            config.agent.api_key_env = vtcode_core::config::api_keys::api_key_env_var(provider);
        }
    }
    if model_written && let Some(model) = &migration.model {
        config.agent.default_model = model.clone();
    } else if provider_written && migration.model.is_some() {
        // The provider migrated but its model write failed: keep this launch
        // coherent with the provider's own default model.
        if let Some(provider_default) =
            vtcode_core::config::constants::model_helpers::default_for(&config.agent.provider)
        {
            config.agent.default_model = provider_default.to_string();
        }
    }
    if all_written {
        vtcode_core::utils::dot_config::update_model_preference("", "").await.ok();
    }
}

/// The auxiliary values worth migrating into the canonical user layer.
/// Either field is `None` when the canonical layers already decide that key
/// or the auxiliary value carries nothing beyond the compiled-in default.
struct AuxProviderMigration {
    provider: Option<String>,
    model: Option<String>,
}

/// Decide the one-time auxiliary migration. A pristine auxiliary file
/// carries the compiled-in defaults, which migrate nothing. When the
/// auxiliary provider migrates but its model was left at the compiled-in
/// default, the new provider's own default model migrates with it so the
/// canonical pair stays coherent (a Claude route with an Ollama model would
/// fail validation).
///
/// A model never migrates alone across providers: the model-only leg applies
/// only when the auxiliary provider matches the effective provider and is
/// not the compiled default. That rescues a coherent recorded pair whose
/// provider reached the canonical layer first (partial earlier migration),
/// while blocking both cross-provider experiments and pristine auxiliary
/// files written by older releases (whose then-default model would
/// otherwise freeze as a permanent explicit choice).
fn aux_provider_migration(
    preferences: &vtcode_core::utils::dot_config::UserPreferences,
    provider_explicit: bool,
    model_explicit: bool,
    effective_provider: &str,
) -> Option<AuxProviderMigration> {
    let compiled_default_provider = vtcode_core::config::constants::defaults::DEFAULT_PROVIDER;
    let compiled_default_model = vtcode_core::config::constants::defaults::DEFAULT_MODEL;

    let preferred_provider = preferences.default_provider.trim();
    let provider = (!provider_explicit
        && !preferred_provider.is_empty()
        && !preferred_provider.eq_ignore_ascii_case(compiled_default_provider))
    .then(|| preferred_provider.to_string());

    let preferred_model = preferences.default_model.trim();
    let customized_model = !model_explicit && !preferred_model.is_empty() && preferred_model != compiled_default_model;
    let mut model = customized_model.then(|| preferred_model.to_string());
    if let Some(provider) = &provider {
        if model.is_none() && !model_explicit {
            model = vtcode_core::config::constants::model_helpers::default_for(provider).map(str::to_string);
        }
    } else if !customized_model
        || preferred_provider.is_empty()
        || !preferred_provider.eq_ignore_ascii_case(effective_provider)
        || preferred_provider.eq_ignore_ascii_case(compiled_default_provider)
    {
        model = None;
    }

    (provider.is_some() || model.is_some()).then_some(AuxProviderMigration { provider, model })
}

fn explicit_agent_key(manager: &ConfigManager, key: &str) -> bool {
    let effective = manager.effective_config();
    effective.get("agent").and_then(|agent| agent.get(key)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use serial_test::serial;
    use tempfile::TempDir;
    use vtcode_config::loader::explicit_config_path;
    use vtcode_core::cli::args::Cli;

    /// RAII guard for the process-global session override so a panicking test
    /// cannot leak a stale explicit path into sibling tests.
    struct SessionOverrideGuard;

    impl SessionOverrideGuard {
        fn reset() -> Self {
            set_explicit_config_path(None);
            Self
        }
    }

    impl Drop for SessionOverrideGuard {
        fn drop(&mut self) {
            set_explicit_config_path(None);
        }
    }

    #[tokio::test]
    #[serial]
    async fn cli_config_path_override_loads_requested_file() {
        let _guard = SessionOverrideGuard::reset();
        let temp_dir = TempDir::new().expect("temp dir");
        let workspace = temp_dir.path().join("workspace");
        std::fs::create_dir(&workspace).expect("workspace dir");
        std::fs::create_dir(workspace.join(".vtcode")).expect("workspace dot dir");

        let config_path = temp_dir.path().join("custom-config.toml");
        std::fs::write(
            &config_path,
            r#"
[debug]
enable_tracing = true
"#,
        )
        .expect("custom config");

        let args = Cli::parse_from([
            "vtcode",
            "--workspace",
            workspace.to_str().expect("workspace path"),
            "--config",
            config_path.to_str().expect("config path"),
        ]);

        let loaded = load_startup_config(&args).await.expect("startup config should load");

        assert!(loaded.config.debug.enable_tracing);
    }

    /// Restores the process-global HTTP defaults on drop so a failing assertion
    /// cannot leak installed timeouts into sibling tests.
    struct HttpTimeoutsGuard(vtcode_commons::http::HttpTimeouts);

    impl HttpTimeoutsGuard {
        fn recording_current() -> Self {
            Self(vtcode_commons::http::http_timeouts())
        }
    }

    impl Drop for HttpTimeoutsGuard {
        fn drop(&mut self) {
            vtcode_commons::http::install_http_timeouts(self.0);
        }
    }

    #[tokio::test]
    #[serial]
    async fn startup_installs_configured_http_timeouts() {
        // End-to-end guard for the "my network is slower than yours" escape
        // hatch: a `[timeouts]` value in a real config file must reach the
        // process-global HTTP defaults that every outbound client reads.
        let _guard = SessionOverrideGuard::reset();
        let _http_guard = HttpTimeoutsGuard::recording_current();

        let temp_dir = TempDir::new().expect("temp dir");
        let workspace = temp_dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace dir");
        std::fs::create_dir_all(workspace.join(".vtcode")).expect("workspace dot dir");

        let config_path = temp_dir.path().join("slow-network.toml");
        std::fs::write(
            &config_path,
            "[timeouts]\nhttp_connect_seconds = 12\nhttp_request_seconds = 90\nhttp_download_seconds = 1200\n",
        )
        .expect("custom config");

        let args = Cli::parse_from([
            "vtcode",
            "--workspace",
            workspace.to_str().expect("workspace path"),
            "--config",
            config_path.to_str().expect("config path"),
        ]);

        let loaded = load_startup_config(&args).await.expect("startup config should load");
        let installed = vtcode_commons::http::http_timeouts();

        assert_eq!(loaded.config.timeouts.http_request_seconds, 90);
        assert_eq!(installed.connect, Some(std::time::Duration::from_secs(12)));
        assert_eq!(installed.request, Some(std::time::Duration::from_secs(90)));
        assert_eq!(installed.download, Some(std::time::Duration::from_secs(1200)));
    }

    #[tokio::test]
    #[serial]
    async fn env_config_path_override_loads_requested_file_and_captures_session_override() {
        use vtcode_commons::env_lock;

        let _guard = SessionOverrideGuard::reset();
        let env_guard = env_lock::lock();
        let previous = std::env::var_os("VTCODE_CONFIG_PATH");

        let temp_dir = TempDir::new().expect("temp dir");
        let workspace = temp_dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace dir");
        std::fs::create_dir_all(workspace.join(".vtcode")).expect("workspace dot dir");

        let config_path = temp_dir.path().join("custom-env-config.toml");
        std::fs::write(&config_path, "[debug]\nenable_tracing = true\n").expect("custom env config");

        env_guard.set_var("VTCODE_CONFIG_PATH", config_path.to_str().expect("config path"));

        let args = Cli::parse_from(["vtcode", "--workspace", workspace.to_str().expect("workspace path")]);

        let loaded = load_startup_config(&args).await;
        let session_override = explicit_config_path();

        env_guard.restore_var("VTCODE_CONFIG_PATH", previous);

        let loaded = loaded.expect("startup config should load from VTCODE_CONFIG_PATH");
        assert!(loaded.config.debug.enable_tracing);
        assert_eq!(
            session_override.and_then(|path| vtcode_commons::canonicalize(path).ok()),
            vtcode_commons::canonicalize(&config_path).ok(),
            "startup must capture the resolved env path as the session override"
        );
    }

    #[test]
    fn aux_migration_carries_non_default_provider_with_its_default_model() {
        let preferences = vtcode_core::utils::dot_config::UserPreferences {
            default_provider: "ollama".to_string(),
            ..Default::default()
        };
        // Auxiliary model left at the compiled-in default: the ollama default
        // model migrates with the provider so the canonical pair stays coherent.
        let migration =
            aux_provider_migration(&preferences, false, false, "anthropic").expect("ollama aux choice migrates");
        assert_eq!(migration.provider.as_deref(), Some("ollama"));
        assert_eq!(migration.model.as_deref(), Some(vtcode_core::config::constants::models::ollama::DEFAULT_MODEL));
    }

    #[test]
    fn aux_migration_skips_explicit_canonical_provider() {
        let preferences = vtcode_core::utils::dot_config::UserPreferences {
            default_provider: "ollama".to_string(),
            ..Default::default()
        };
        assert!(
            aux_provider_migration(&preferences, true, false, "openai").is_none(),
            "an explicit canonical provider (and a pristine aux model) migrates nothing"
        );
    }

    #[test]
    fn aux_migration_skips_pristine_auxiliary_defaults() {
        let preferences = vtcode_core::utils::dot_config::UserPreferences::default();
        assert!(
            aux_provider_migration(&preferences, false, false, "anthropic").is_none(),
            "compiled-in aux defaults are not a recorded choice"
        );
    }

    #[test]
    fn cli_provider_override_resets_stale_agent_api_key_env() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "merge-gateway".to_string();
        config.agent.api_key_env = "MERGE_GATEWAY_API_KEY".to_string();

        let args = Cli::parse_from(["vtcode", "--provider", "openai"]);
        apply_cli_provider_selection(&mut config, &args);

        assert_eq!(config.agent.provider, "openai");
        assert_eq!(
            config.agent.api_key_env,
            vtcode_core::config::api_keys::api_key_env_var("openai"),
            "switching providers must not inherit the previous provider's agent-wide key"
        );
    }

    #[test]
    fn cli_provider_override_keeps_agent_api_key_env_for_same_provider() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "openai".to_string();
        config.agent.api_key_env = "CORP_OPENAI_SECRET".to_string();

        let args = Cli::parse_from(["vtcode", "--provider", "openai"]);
        apply_cli_provider_selection(&mut config, &args);

        assert_eq!(config.agent.provider, "openai");
        assert_eq!(
            config.agent.api_key_env, "CORP_OPENAI_SECRET",
            "re-selecting the configured provider keeps its persisted key"
        );
    }

    #[test]
    fn no_cli_provider_override_leaves_agent_api_key_env_untouched() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "merge-gateway".to_string();
        config.agent.api_key_env = "MERGE_GATEWAY_API_KEY".to_string();

        let args = Cli::parse_from(["vtcode"]);
        apply_cli_provider_selection(&mut config, &args);

        assert_eq!(config.agent.provider, "merge-gateway");
        assert_eq!(config.agent.api_key_env, "MERGE_GATEWAY_API_KEY");
    }

    #[test]
    fn aux_migration_rescues_model_for_matching_explicit_provider() {
        // A coherent recorded pair whose provider reached the canonical
        // layer first (partial earlier migration): the model leg completes it.
        let preferences = vtcode_core::utils::dot_config::UserPreferences {
            default_provider: "ollama".to_string(),
            default_model: "gemma4:e4b".to_string(),
            ..Default::default()
        };
        let migration = aux_provider_migration(&preferences, true, false, "ollama").expect("matching pair completes");
        assert_eq!(migration.provider, None);
        assert_eq!(migration.model.as_deref(), Some("gemma4:e4b"));
    }

    #[test]
    fn aux_migration_never_moves_a_model_across_providers() {
        let preferences = vtcode_core::utils::dot_config::UserPreferences {
            default_provider: "ollama".to_string(),
            default_model: "gemma4:e4b".to_string(),
            ..Default::default()
        };
        assert!(
            aux_provider_migration(&preferences, true, false, "openai").is_none(),
            "an ollama experiment model must not become the openai route's model"
        );
    }

    #[test]
    fn aux_migration_ignores_model_recorded_against_the_compiled_default_provider() {
        // A pristine auxiliary file from an older release carries that
        // release's compiled default model against the default provider;
        // it is not a recorded choice and must not freeze as explicit.
        let preferences = vtcode_core::utils::dot_config::UserPreferences {
            default_provider: vtcode_core::config::constants::defaults::DEFAULT_PROVIDER.to_string(),
            default_model: "claude-sonnet-5".to_string(),
            ..Default::default()
        };
        assert!(
            aux_provider_migration(&preferences, false, false, "anthropic").is_none(),
            "a model recorded only against the compiled default provider migrates nothing"
        );
    }
}
