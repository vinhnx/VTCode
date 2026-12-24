use std::path::{Path, PathBuf};
use std::str::FromStr;

use crate::cli::args::Cli;
pub use crate::config::api_keys::api_key_env_var;
use crate::config::api_keys::{resolve_agent_api_key_env, resolve_api_key_env};
use crate::config::constants::defaults;
use crate::config::loader::VTCodeConfig;
use crate::config::models::Provider;
use crate::config::types::{AgentConfig, ModelSelectionSource};
use crate::llm::factory::infer_provider;
use crate::utils::path::canonicalize_workspace;

/// Resolved model selection for the current runtime, combining CLI overrides,
/// workspace config defaults, and inferred provider information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeModelSelection {
    /// The selected model identifier.
    pub model: String,
    /// The resolved provider name.
    pub provider: String,
    /// The credential identity selected for this provider.
    pub api_key_env: String,
    /// Where the model selection originated (CLI, workspace config, etc.).
    pub model_source: ModelSelectionSource,
}

/// Resolve the model, provider, and selection source by merging CLI arguments
/// with workspace configuration. CLI flags take precedence over config defaults.
pub fn resolve_runtime_model_selection(args: &Cli, config: &VTCodeConfig) -> RuntimeModelSelection {
    let (model, model_source) = if let Some(agent) = args.agent.clone() {
        (agent, ModelSelectionSource::CliOverride)
    } else if let Some(model) = args.model.clone() {
        (model, ModelSelectionSource::CliOverride)
    } else {
        (config.agent.default_model.clone(), ModelSelectionSource::WorkspaceConfig)
    };

    let provider = resolve_provider(
        args.provider.clone().or_else(provider_env_override),
        config.agent.provider.as_str(),
        &model,
        model_source,
    );

    let api_key_env = if !args.api_key_env.trim().is_empty()
        && !args.api_key_env.eq_ignore_ascii_case(defaults::DEFAULT_API_KEY_ENV)
    {
        resolve_api_key_env(&provider, &args.api_key_env)
    } else {
        runtime_api_key_env(config, &provider)
    };

    RuntimeModelSelection { model, provider, api_key_env, model_source }
}

/// Resolve the credential identity a provider uses under `config`.
pub fn runtime_api_key_env(config: &VTCodeConfig, provider: &str) -> String {
    if let Some(configured_env) = config.configured_api_key_env(provider) {
        resolve_api_key_env(provider, &configured_env)
    } else if config.agent.provider.eq_ignore_ascii_case(provider) {
        // Agent-wide fallback: a stale concrete env from a previous provider
        // must not send that provider's key to the current one.
        resolve_agent_api_key_env(provider, &config.agent.api_key_env)
    } else {
        api_key_env_var(provider)
    }
}

/// Build a fully resolved [`AgentConfig`] from CLI arguments, workspace config,
/// resolved model selection, API key, and theme selection.
pub fn build_runtime_agent_config(
    args: &Cli,
    config: &VTCodeConfig,
    workspace: PathBuf,
    selection: RuntimeModelSelection,
    api_key: String,
    theme_selection: String,
) -> AgentConfig {
    let workspace = canonicalize_workspace(&workspace);
    let cli_api_key_env = args.api_key_env.trim();
    let api_key_env_override =
        if cli_api_key_env.is_empty() || cli_api_key_env.eq_ignore_ascii_case(defaults::DEFAULT_API_KEY_ENV) {
            None
        } else {
            Some(cli_api_key_env.to_owned())
        };

    let checkpointing_storage_dir =
        resolve_checkpointing_storage_dir(&workspace, config.agent.checkpointing.storage_dir.as_deref());
    let RuntimeModelSelection {
        model,
        provider,
        api_key_env: selection_api_key_env,
        model_source,
    } = selection;
    let api_key_env = api_key_env_override.unwrap_or(selection_api_key_env);

    AgentConfig {
        model,
        api_key,
        provider,
        api_key_env,
        workspace,
        verbose: args.verbose,
        quiet: args.quiet,
        theme: theme_selection,
        reasoning_effort: config.agent.reasoning_effort,
        ui_surface: config.agent.ui_surface,
        prompt_cache: config.prompt_cache.clone(),
        model_source,
        custom_api_keys: config.agent.custom_api_keys.clone(),
        checkpointing_enabled: config.agent.checkpointing.enabled,
        checkpointing_storage_dir,
        checkpointing_max_snapshots: config.agent.checkpointing.max_snapshots,
        checkpointing_max_age_days: config.agent.checkpointing.max_age_days,
        max_conversation_turns: config.agent.max_conversation_turns,
        model_behavior: Some(config.model.clone()),
    }
}

/// Resolve the checkpointing storage directory, joining relative paths against
/// the workspace root. Returns `None` if no storage directory is configured.
pub fn resolve_checkpointing_storage_dir(workspace: &Path, storage_dir: Option<&str>) -> Option<PathBuf> {
    storage_dir.map(PathBuf::from).map(|candidate| {
        if candidate.is_absolute() {
            candidate
        } else {
            workspace.join(candidate)
        }
    })
}

/// Return a human-readable display name for the given provider, consulting
/// custom provider configuration when available.
pub fn provider_label(provider: &str, vt_cfg: Option<&VTCodeConfig>) -> String {
    if let Some(vt_cfg) = vt_cfg {
        return vt_cfg.provider_display_name(provider);
    }

    if provider.eq_ignore_ascii_case("codex") {
        return "Codex".to_string();
    }

    Provider::from_str(provider)
        .map(|resolved| resolved.label().to_string())
        .unwrap_or_else(|_| provider.to_string())
}

fn resolve_provider(
    cli_provider: Option<String>,
    configured_provider: &str,
    model: &str,
    model_source: ModelSelectionSource,
) -> String {
    if let Some(provider) = cli_provider {
        return provider;
    }

    if matches!(model_source, ModelSelectionSource::CliOverride)
        && let Some(provider) = infer_provider(None, model)
    {
        return provider.to_string();
    }

    let configured_provider = configured_provider.trim();
    if !configured_provider.is_empty() {
        return configured_provider.to_owned();
    }

    infer_provider(None, model)
        .map(|provider| provider.to_string())
        .unwrap_or_else(|| defaults::DEFAULT_PROVIDER.to_owned())
}

fn provider_env_override() -> Option<String> {
    std::env::var("VTCODE_PROVIDER")
        .ok()
        .or_else(|| std::env::var("provider").ok())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use vtcode_commons::canonicalize;

    #[test]
    fn provider_resolution_prefers_configured_provider_for_config_model() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "zai".to_owned();
        config.agent.default_model = crate::config::constants::models::ollama::MINIMAX_M3_CLOUD.to_owned();

        let args = Cli::parse_from(["vtcode"]);
        let selection = resolve_runtime_model_selection(&args, &config);

        assert_eq!(selection.provider, "zai");
        assert_eq!(selection.model_source, ModelSelectionSource::WorkspaceConfig);
    }

    #[test]
    fn provider_resolution_infers_from_cli_model_without_cli_provider() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "zai".to_owned();

        let args = Cli::parse_from([
            "vtcode",
            "--model",
            crate::config::constants::models::ollama::MINIMAX_M3_CLOUD,
        ]);
        let selection = resolve_runtime_model_selection(&args, &config);

        assert_eq!(selection.provider, "ollama-cloud");
        assert_eq!(selection.model_source, ModelSelectionSource::CliOverride);
    }

    #[test]
    fn provider_resolution_uses_cli_provider_when_present() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "zai".to_owned();

        let args = Cli::parse_from([
            "vtcode",
            "--model",
            crate::config::constants::models::ollama::MINIMAX_M3_CLOUD,
            "--provider",
            "minimax",
        ]);
        let selection = resolve_runtime_model_selection(&args, &config);

        assert_eq!(selection.provider, "minimax");
    }

    #[test]
    fn runtime_selection_uses_custom_provider_api_key_env() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "mycorp".to_owned();
        config.agent.default_model = "corp-model".to_owned();
        config.custom_providers.push(vtcode_config::core::CustomProviderConfig {
            name: "mycorp".to_owned(),
            display_name: "MyCorp".to_owned(),
            base_url: "https://llm.example/v1".to_owned(),
            context_window: None,
            api_key_env: "CORP_SECRET".to_owned(),
            auth: None,
            model: "corp-model".to_owned(),
            models: Vec::new(),
            ..vtcode_config::core::CustomProviderConfig::default()
        });

        let selection = resolve_runtime_model_selection(&Cli::parse_from(["vtcode"]), &config);

        assert_eq!(selection.provider, "mycorp");
        assert_eq!(selection.api_key_env, "CORP_SECRET");
    }

    #[test]
    fn runtime_selection_uses_builtin_provider_override_api_key_env() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "openai".to_owned();
        config.provider_overrides.insert(
            "openai".to_owned(),
            vtcode_config::core::ProviderOverrideConfig {
                models: Vec::new(),
                base_url: None,
                api_key_env: Some("CORP_OPENAI_SECRET".to_owned()),
            },
        );

        let selection = resolve_runtime_model_selection(&Cli::parse_from(["vtcode"]), &config);

        assert_eq!(selection.api_key_env, "CORP_OPENAI_SECRET");
    }

    #[test]
    fn runtime_selection_discards_stale_agent_env_after_provider_switch() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "openai".to_owned();
        config.agent.api_key_env = "MERGE_GATEWAY_API_KEY".to_owned();

        let selection = resolve_runtime_model_selection(&Cli::parse_from(["vtcode"]), &config);

        assert_eq!(selection.provider, "openai");
        assert_eq!(selection.api_key_env, "OPENAI_API_KEY");
    }

    #[test]
    fn runtime_selection_keeps_genuine_custom_agent_env() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "openai".to_owned();
        config.agent.api_key_env = "CORPORATE_OPENAI_KEY".to_owned();

        let selection = resolve_runtime_model_selection(&Cli::parse_from(["vtcode"]), &config);

        assert_eq!(selection.api_key_env, "CORPORATE_OPENAI_KEY");
    }

    #[test]
    fn runtime_selection_keeps_explicit_cli_env_even_when_it_looks_foreign() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "openai".to_owned();
        config.agent.api_key_env = "MERGE_GATEWAY_API_KEY".to_owned();

        let args = Cli::parse_from(["vtcode", "--api-key-env", "MERGE_GATEWAY_API_KEY"]);
        let selection = resolve_runtime_model_selection(&args, &config);

        assert_eq!(selection.api_key_env, "MERGE_GATEWAY_API_KEY", "explicit CLI intent still wins");
    }

    #[test]
    fn runtime_selection_reuses_persisted_key_for_cli_model_of_same_provider() {
        let mut config = VTCodeConfig::default();
        config.agent.provider = "mimo".to_owned();
        config.agent.api_key_env = "MIMO_TOKEN_PLAN_KEY".to_owned();

        let args = Cli::parse_from(["vtcode", "--model", "mimo-v2-flash"]);
        let selection = resolve_runtime_model_selection(&args, &config);

        assert_eq!(selection.provider, "mimo");
        assert_eq!(selection.api_key_env, "MIMO_TOKEN_PLAN_KEY");
    }

    #[test]
    fn build_runtime_agent_config_uses_provider_default_api_key_env() {
        let mut config = VTCodeConfig::default();
        config.agent.api_key_env = defaults::DEFAULT_API_KEY_ENV.to_owned();

        let args = Cli::parse_from(["vtcode", "--provider", "openai"]);
        let selection = RuntimeModelSelection {
            model: crate::config::constants::models::openai::GPT_5.to_owned(),
            provider: "openai".to_owned(),
            api_key_env: "OPENAI_API_KEY".to_owned(),
            model_source: ModelSelectionSource::CliOverride,
        };

        let agent_config = build_runtime_agent_config(
            &args,
            &config,
            PathBuf::from("/workspace"),
            selection,
            "test-key".to_owned(),
            "dark".to_owned(),
        );

        assert_eq!(agent_config.api_key_env, "OPENAI_API_KEY");
    }

    #[test]
    fn build_runtime_agent_config_respects_cli_api_key_env_override() {
        let config = VTCodeConfig::default();
        let args = Cli::parse_from(["vtcode", "--provider", "openai", "--api-key-env", "CUSTOM_OPENAI_KEY"]);
        let selection = RuntimeModelSelection {
            model: crate::config::constants::models::openai::GPT_5.to_owned(),
            provider: "openai".to_owned(),
            api_key_env: "OPENAI_API_KEY".to_owned(),
            model_source: ModelSelectionSource::CliOverride,
        };

        let agent_config = build_runtime_agent_config(
            &args,
            &config,
            PathBuf::from("/workspace"),
            selection,
            "test-key".to_owned(),
            "dark".to_owned(),
        );

        assert_eq!(agent_config.api_key_env, "CUSTOM_OPENAI_KEY");
    }

    #[test]
    fn provider_label_uses_custom_provider_display_name() {
        let mut config = VTCodeConfig::default();
        config.custom_providers.push(vtcode_config::core::CustomProviderConfig {
            name: "mycorp".to_string(),
            display_name: "MyCorporateName".to_string(),
            base_url: "https://llm.example/v1".to_string(),
            context_window: None,
            api_key_env: "MYCORP_API_KEY".to_string(),
            auth: None,
            model: "gpt-5-mini".to_string(),
            models: Vec::new(),
            ..vtcode_config::core::CustomProviderConfig::default()
        });

        assert_eq!(provider_label("mycorp", Some(&config)), "MyCorporateName");
    }

    #[test]
    fn resolve_checkpointing_storage_dir_preserves_absolute_path() {
        let resolved = resolve_checkpointing_storage_dir(Path::new("/workspace"), Some("/tmp/vtcode-checkpoints"));

        assert_eq!(resolved, Some(PathBuf::from("/tmp/vtcode-checkpoints")));
    }

    #[test]
    fn build_runtime_agent_config_canonicalizes_relative_workspace() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let original_dir = std::env::current_dir().expect("current dir");
        std::env::set_current_dir(temp.path()).expect("set current dir");

        let config = VTCodeConfig::default();
        let args = Cli::parse_from(["vtcode"]);
        let selection = RuntimeModelSelection {
            model: crate::config::constants::models::openai::GPT_5.to_owned(),
            provider: "openai".to_owned(),
            api_key_env: "OPENAI_API_KEY".to_owned(),
            model_source: ModelSelectionSource::CliOverride,
        };

        let agent_config = build_runtime_agent_config(
            &args,
            &config,
            PathBuf::from("."),
            selection,
            "test-key".to_owned(),
            "dark".to_owned(),
        );

        std::env::set_current_dir(original_dir).expect("restore current dir");
        let expected_workspace = canonicalize(temp.path()).expect("canonical workspace");

        assert_eq!(agent_config.workspace, expected_workspace);
    }
}
