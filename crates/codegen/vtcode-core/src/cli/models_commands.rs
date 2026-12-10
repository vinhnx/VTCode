//! Model management command handlers with concise, actionable output

use super::args::{Cli, ModelCommands};
use crate::config::constants::defaults;
use crate::config::models::supported_models_for_provider;
use crate::config::{ConfigReadRequest, ConfigService, ConfigWriteRequest, ConfigWriteStrategy, ConfigWriteTarget};
use crate::llm::factory::{ProviderConfig, create_provider_with_config, get_factory};
use crate::utils::colors::{bold, cyan, dimmed, green, red, underline, yellow};
use crate::utils::dot_config::{DotConfig, get_dot_manager, load_user_config};
use anyhow::{Context, Result, anyhow};

/// Handle model management commands with concise output
pub async fn handle_models_command(cli: &Cli, command: &ModelCommands) -> Result<()> {
    match command {
        ModelCommands::List => handle_list_models(cli).await,
        ModelCommands::SetProvider { provider } => handle_set_provider(cli, provider).await,
        ModelCommands::SetModel { model } => handle_set_model(cli, model).await,
        ModelCommands::Config { provider, api_key, base_url, model } => {
            handle_config_provider(cli, provider, api_key.as_deref(), base_url.as_deref(), model.as_deref()).await
        }
        ModelCommands::Test { provider } => handle_test_provider(cli, provider).await,
        ModelCommands::Compare => handle_compare_models(cli).await,
        ModelCommands::Info { model } => handle_model_info(cli, model).await,
    }
}

/// Display available providers and models with status
async fn handle_list_models(cli: &Cli) -> Result<()> {
    println!("{}", underline(&bold("Available Providers & Models")));
    println!();
    println!("{}", dimmed("Loading available providers and models..."));

    let config = load_user_config().await.unwrap_or_default();
    let (current_provider, current_model) = current_default_route(cli)?;
    let factory = {
        let guard = get_factory()
            .lock()
            .map_err(|err| anyhow!("LLM factory lock poisoned while listing providers: {err}"))?;
        guard.list_providers()
    }; // Lock is released here when guard goes out of scope
    let providers = factory;

    for provider_name in &providers {
        let is_current = current_provider == *provider_name;
        let status = if is_current { "✦" } else { "  " };
        let provider_display = format!("{}{}", status, provider_name.to_uppercase());

        let colored_provider = if is_current {
            green(&bold(&provider_display))
        } else {
            bold(&provider_display)
        };
        println!("{colored_provider}");

        if let Some(models) = supported_models_for_provider(provider_name) {
            let current_model = &current_model;

            for model in models.iter().take(3) {
                let is_current_model = current_model == model;
                let model_status = if is_current_model { "*" } else { "  " };
                let colored_model = if is_current_model {
                    cyan(&bold(model))
                } else {
                    cyan(model)
                };
                println!("  {model_status}{colored_model}");
            }
            if models.len() > 3 {
                println!("  {} +{} more models", dimmed("..."), models.len() - 3);
            }
        } else {
            println!("  {}", yellow("・  Setup required"));
        }

        let configured = is_provider_configured(&config, provider_name);
        let config_status = if configured {
            green("✓ Configured")
        } else {
            yellow("・  Not configured")
        };
        println!("  {config_status}");
        println!();
    }

    println!("{}", underline(&bold("・ Current Config")));
    println!("Provider: {}", cyan(&current_provider));
    println!("Model: {}", cyan(&current_model));

    Ok(())
}

/// Check if provider is configured
fn is_provider_configured(config: &DotConfig, provider: &str) -> bool {
    let (provider_config, default_enabled) = match provider {
        "openai" => (config.providers.openai.as_ref(), false),
        "anthropic" => (config.providers.anthropic.as_ref(), false),
        "gemini" => (config.providers.gemini.as_ref(), false),
        "deepseek" => (config.providers.deepseek.as_ref(), false),
        "meta" => (config.providers.meta.as_ref(), false),
        "openrouter" => (config.providers.openrouter.as_ref(), false),
        "ollama" => (config.providers.ollama.as_ref(), true),
        "lmstudio" => (config.providers.lmstudio.as_ref(), true),
        "llamacpp" => (config.providers.llamacpp.as_ref(), true),
        "stepfun" => (config.providers.stepfun.as_ref(), false),
        "evolink" => (config.providers.evolink.as_ref(), false),
        "merge-gateway" => (config.providers.merge_gateway.as_ref(), false),
        _ => return false,
    };
    provider_config.map(|p| p.enabled).unwrap_or(default_enabled)
}

/// Anchor workspace for home-scoped `models` operations: the explicit CLI
/// workspace when given, otherwise the canonical config directory. Anchoring
/// to the current directory would make a home-layer write load (and repair)
/// whatever repository the user happens to stand in.
fn models_workspace_anchor(cli: &Cli) -> Result<std::path::PathBuf> {
    if let Some(workspace) = cli.workspace_path.clone().or_else(|| cli.workspace.clone()) {
        return Ok(workspace);
    }
    vtcode_commons::VtCodePaths::resolve()
        .map(|paths| paths.config_dir().to_path_buf())
        .context("Failed to resolve configuration directory for the default route")
}

/// The effective route a session in this workspace would use, read through
/// the shared config service so every layer (legacy user, canonical user,
/// project, workspace, explicit file) counts exactly as at launch. CLI
/// `--provider`/`--model` overrides apply on top. A malformed layer is an
/// error here, matching launch behavior, never a silent fallback.
fn current_default_route(cli: &Cli) -> Result<(String, String)> {
    let workspace = cli
        .workspace_path
        .clone()
        .or_else(|| cli.workspace.clone())
        .or_else(|| std::env::current_dir().ok())
        .context("Failed to resolve workspace for reading the default route")?;
    let response = ConfigService::read(ConfigReadRequest { workspace, runtime_overrides: Vec::new() })
        .context("Failed to read the effective configuration")?;
    let agent = response.effective_config.get("agent");
    let pick = |key: &str, fallback: &str| {
        agent
            .and_then(|agent| agent.get(key))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(fallback)
            .to_string()
    };
    let provider = cli
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| pick("provider", defaults::DEFAULT_PROVIDER));
    let model = cli
        .model
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| pick("default_model", defaults::DEFAULT_MODEL));
    Ok((provider, model))
}

/// Persist one remembered-default key to the canonical user layer. This is
/// the only home-scoped default store; the auxiliary `config.toml`
/// preferences no longer route sessions.
async fn persist_default_route(cli: &Cli, key: &str, value: &str) -> Result<()> {
    let workspace = models_workspace_anchor(cli)?;
    ConfigService::write(ConfigWriteRequest {
        workspace,
        target: ConfigWriteTarget::User,
        path: key.to_string(),
        value: toml::Value::String(value.to_string()),
        strategy: ConfigWriteStrategy::Replace,
        expected_layer_version: None,
    })?;
    Ok(())
}

/// Set default provider
async fn handle_set_provider(cli: &Cli, provider: &str) -> Result<()> {
    let available = {
        let factory = get_factory()
            .lock()
            .map_err(|err| anyhow!("LLM factory lock poisoned while setting provider: {err}"))?;
        factory.list_providers()
    }; // Lock is released here when factory guard goes out of scope

    if !available.iter().any(|p| p == provider) {
        return Err(anyhow!("Unknown provider '{}'. Available: {}", provider, available.join(", ")));
    }

    persist_default_route(cli, "agent.provider", provider).await?;
    // Keep the remembered pair coherent: a provider switch adopts the new
    // provider's default model instead of keeping the previous provider's
    // model route (which would fail validation on the next launch).
    if let Some(model) = crate::config::constants::model_helpers::default_for(provider) {
        persist_default_route(cli, "agent.default_model", model).await?;
    }

    println!("{} Provider set to: {}", green("✓"), green(&bold(provider)));
    println!(
        "{} Configure: {}",
        cyan("・"),
        dimmed(&format!("vtcode models config {provider} --api-key YOUR_KEY"))
    );

    Ok(())
}

/// Set default model
async fn handle_set_model(cli: &Cli, model: &str) -> Result<()> {
    let model = model.trim();
    if model.is_empty() {
        return Err(anyhow!("Model must not be empty"));
    }
    persist_default_route(cli, "agent.default_model", model).await?;

    println!("{} Model set to: {}", green("✓"), green(&bold(model)));
    Ok(())
}

/// Configure provider settings
async fn handle_config_provider(
    _cli: &Cli,
    provider: &str,
    api_key: Option<&str>,
    base_url: Option<&str>,
    model: Option<&str>,
) -> Result<()> {
    // Clone manager once and reuse for both operations
    let manager = {
        let guard = get_dot_manager()
            .context("Failed to initialize dot manager while configuring provider")?
            .lock()
            .map_err(|err| anyhow!("Dot manager lock poisoned while configuring provider: {err}"))?;
        guard.clone()
    };

    let mut config = manager.load_config().await?;

    match provider {
        "openai" | "anthropic" | "gemini" | "deepseek" | "meta" | "openrouter" | "ollama" | "lmstudio" | "llamacpp"
        | "stepfun" | "evolink" | "merge-gateway" => {
            configure_standard_provider(&mut config, provider, api_key, base_url, model)?;
        }
        _ => return Err(anyhow!("Unsupported provider: {provider}")),
    }

    // Reuse the same manager instance
    manager.save_config(&config).await?;

    Ok(())
}

/// Configure standard providers
fn configure_standard_provider(
    config: &mut DotConfig,
    provider: &str,
    api_key: Option<&str>,
    base_url: Option<&str>,
    model: Option<&str>,
) -> Result<()> {
    // Helper macro to reduce boilerplate
    macro_rules! get_provider_config {
        ($field:ident) => {
            config.providers.$field.get_or_insert_with(Default::default)
        };
    }

    let provider_config = match provider {
        "openai" => get_provider_config!(openai),
        "anthropic" => get_provider_config!(anthropic),
        "gemini" => get_provider_config!(gemini),
        "deepseek" => get_provider_config!(deepseek),
        "meta" => get_provider_config!(meta),
        "openrouter" => get_provider_config!(openrouter),
        "ollama" => get_provider_config!(ollama),
        "lmstudio" => get_provider_config!(lmstudio),
        "llamacpp" => get_provider_config!(llamacpp),
        "minimax" => get_provider_config!(anthropic), // Note: maps to anthropic
        "stepfun" => get_provider_config!(stepfun),
        "evolink" => get_provider_config!(evolink),
        "merge-gateway" => get_provider_config!(merge_gateway),
        _ => return Err(anyhow!("Unknown provider: {provider}")),
    };

    if let Some(key) = api_key {
        provider_config.api_key = Some(key.to_owned());
    }
    if let Some(url) = base_url {
        provider_config.base_url = Some(url.to_owned());
    }
    if let Some(m) = model {
        provider_config.model = Some(m.to_owned());
    }

    // Local providers are enabled by default; others require an API key
    provider_config.enabled = matches!(provider, "ollama" | "lmstudio" | "llamacpp")
        || api_key.is_some()
        || provider_config.api_key.is_some();

    Ok(())
}

/// Test provider connectivity
async fn handle_test_provider(_cli: &Cli, provider: &str) -> Result<()> {
    println!("{} Testing {}...", cyan("・"), bold(provider));

    let config = load_user_config().await?;
    let (api_key, base_url, model) = get_provider_credentials(&config, provider)?;

    let provider_instance = create_provider_with_config(
        provider,
        ProviderConfig {
            api_key,
            copilot_auth: None,
            base_url,
            model: model.clone(),
            prompt_cache: None,
            timeouts: None,
            openai: None,
            anthropic: None,
            openrouter: None,
            model_behavior: None,
            workspace_root: None,
        },
    )?;

    let test_request = crate::llm::provider::LLMRequest {
        messages: std::sync::Arc::new(vec![crate::llm::provider::Message::user("test".to_owned())]),
        model: model.clone().unwrap_or_else(|| "test".to_owned()),
        max_tokens: Some(10),
        temperature: Some(0.0),
        ..Default::default()
    };

    match provider_instance.generate(test_request).await {
        Ok(response) => {
            let content = response.content.unwrap_or_default();
            if content.to_lowercase().contains("ok") {
                println!("{} {} test successful!", green("✓"), green(&bold(provider)));
            } else {
                println!("{} {} responded unexpectedly", yellow("・"), yellow(&bold(provider)));
            }
        }
        Err(e) => {
            println!("{} {} test failed: {}", red("✦"), red(&bold(provider)), e);
        }
    }

    Ok(())
}

/// Get provider credentials
fn get_provider_credentials(
    config: &DotConfig,
    provider: &str,
) -> Result<(Option<String>, Option<String>, Option<String>)> {
    let provider_config = match provider {
        "openai" => config.providers.openai.as_ref(),
        "anthropic" => config.providers.anthropic.as_ref(),
        "gemini" => config.providers.gemini.as_ref(),
        "deepseek" => config.providers.deepseek.as_ref(),
        "meta" => config.providers.meta.as_ref(),
        "openrouter" => config.providers.openrouter.as_ref(),
        "ollama" => config.providers.ollama.as_ref(),
        "lmstudio" => config.providers.lmstudio.as_ref(),
        "llamacpp" => config.providers.llamacpp.as_ref(),
        "stepfun" => config.providers.stepfun.as_ref(),
        "evolink" => config.providers.evolink.as_ref(),
        "merge-gateway" => config.providers.merge_gateway.as_ref(),
        _ => return Err(anyhow!("Unknown provider: {provider}")),
    };

    Ok(provider_config
        .map(|c| (c.api_key.clone(), c.base_url.clone(), c.model.clone()))
        .unwrap_or((None, None, None)))
}

/// Compare model performance (placeholder)
async fn handle_compare_models(_cli: &Cli) -> Result<()> {
    println!("{}", underline(&bold("✦ Model Performance Comparison")));
    println!();
    println!("{} Coming soon! Will compare:", yellow("✦"));
    println!("• Response times • Token usage • Cost • Quality");
    println!();
    println!("{} Use 'vtcode models list' for available models", cyan("・"));

    Ok(())
}

/// Show model information
async fn handle_model_info(_cli: &Cli, model: &str) -> Result<()> {
    let resolved = crate::llm::ModelResolver::resolve(None, model, &[], None);
    println!("{} Model Info: {}", cyan("・"), underline(&bold(model)));
    println!();

    println!("Model: {}", cyan(model));
    if let Some(resolved) = resolved {
        println!("Provider: {}", resolved.provider.label());
        if let Some(context_window) = resolved.context_window() {
            println!("Context: {context_window}");
        }
        println!(
            "Reasoning: {}",
            if resolved.reasoning_supported() {
                green("Yes")
            } else {
                yellow("No")
            }
        );
        println!(
            "Tools: {}",
            if resolved.supports_tool_calls() {
                green("Yes")
            } else {
                yellow("No")
            }
        );
        println!("Availability: {}", model_availability_label(&resolved.availability));
    } else {
        println!("Provider: {}", infer_provider_from_model(model));
        println!("Availability: {}", yellow("Unknown"));
    }
    println!();
    println!("{} Check docs/models.json for specs", cyan("・"));

    Ok(())
}

/// Infer provider from model name
fn infer_provider_from_model(model: &str) -> &'static str {
    crate::llm::factory::infer_provider(None, model)
        .map(|provider| provider.label())
        .unwrap_or("Unknown")
}

fn model_availability_label(availability: &crate::llm::ModelAvailability) -> &'static str {
    match availability {
        crate::llm::ModelAvailability::Available => "Available",
        crate::llm::ModelAvailability::MissingCredential => "Missing credential",
        crate::llm::ModelAvailability::ManagedAuthAvailable => "Managed auth",
        crate::llm::ModelAvailability::Misconfigured => "Misconfigured",
        crate::llm::ModelAvailability::LocalOnly => "Local only",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_model_commands_configure_merge_gateway() {
        let mut config = DotConfig::default();

        configure_standard_provider(
            &mut config,
            "merge-gateway",
            Some("merge-key"),
            Some("https://merge-proxy.example/v1/openai"),
            Some("default_routing"),
        )
        .expect("Merge Gateway should be accepted by model configuration");

        let provider = config.providers.merge_gateway.as_ref().expect("Merge Gateway config");
        assert!(provider.enabled);
        assert_eq!(provider.api_key.as_deref(), Some("merge-key"));
        assert_eq!(provider.base_url.as_deref(), Some("https://merge-proxy.example/v1/openai"));
        assert_eq!(provider.model.as_deref(), Some("default_routing"));
        assert_eq!(
            get_provider_credentials(&config, "merge-gateway").expect("Merge Gateway credentials"),
            (
                Some("merge-key".to_owned()),
                Some("https://merge-proxy.example/v1/openai".to_owned()),
                Some("default_routing".to_owned()),
            )
        );
        assert!(is_provider_configured(&config, "merge-gateway"));
    }
}
