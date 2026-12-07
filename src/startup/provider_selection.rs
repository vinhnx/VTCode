//! Provider selection: codex sidecar fallback, runtime model selection
//! persistence, and provider auth resolution.

use super::*;

pub(super) fn apply_codex_experimental_override(config: &mut VTCodeConfig, override_value: Option<bool>) {
    if let Some(enabled) = override_value {
        config.agent.codex_app_server.experimental_features = enabled;
    }
}

pub(super) async fn maybe_apply_codex_sidecar_fallback(
    config: &mut VTCodeConfig,
    workspace: &Path,
    selection: &mut RuntimeModelSelection,
    first_run_occurred: bool,
) -> Result<Option<String>> {
    if !selection.provider.eq_ignore_ascii_case(crate::codex_app_server::CODEX_PROVIDER) {
        return Ok(None);
    }

    let unavailable = match crate::codex_app_server::ensure_codex_sidecar_available(Some(config)) {
        Ok(()) => return Ok(None),
        Err(err) => err,
    };

    let fallback = match resolve_codex_fallback_selection(config, workspace, selection, first_run_occurred).await {
        Ok(fallback) => fallback,
        Err(err) => return Err(anyhow!("{unavailable} {err}")),
    };
    persist_runtime_selection(config, workspace, &fallback).await?;

    let notice = format!(
        "{} Falling back to {} ({}) and updating the saved VT Code selection.",
        unavailable,
        provider_label(&fallback.provider, Some(config)),
        fallback.model
    );
    *selection = fallback;
    Ok(Some(notice))
}

pub(super) async fn resolve_codex_fallback_selection(
    config: &VTCodeConfig,
    workspace: &Path,
    selection: &RuntimeModelSelection,
    first_run_occurred: bool,
) -> Result<RuntimeModelSelection> {
    let openai_candidate = RuntimeModelSelection {
        model: openai_fallback_model(&selection.model),
        provider: "openai".to_string(),
        api_key_env: Provider::OpenAI.default_api_key_env().to_string(),
        model_source: selection.model_source,
    };
    let copilot_candidate = RuntimeModelSelection {
        model: vtcode_core::config::constants::models::copilot::DEFAULT_MODEL.to_string(),
        provider: "copilot".to_string(),
        api_key_env: Provider::Copilot.default_api_key_env().to_string(),
        model_source: selection.model_source,
    };

    let (openai_result, copilot_result) = tokio::join!(
        resolve_runtime_provider_auth(config, workspace, &openai_candidate, first_run_occurred, None),
        resolve_runtime_provider_auth(config, workspace, &copilot_candidate, first_run_occurred, None)
    );

    if openai_result.is_ok() {
        return Ok(openai_candidate);
    }
    if copilot_result.is_ok() {
        return Ok(copilot_candidate);
    }

    bail!(
        "No authenticated fallback provider is available. Authenticate OpenAI (`vtcode login openai` or OPENAI_API_KEY) or GitHub Copilot (`vtcode login copilot`)."
    );
}

/// Startup notice for sessions still on the unofficial ChatGPT subscription
/// path while the official Codex sidecar is installed. No provider switch
/// happens here; `vtcode login openai` switches to the sidecar on request.
pub(super) fn unofficial_chatgpt_startup_notice(
    provider: &str,
    uses_chatgpt_subscription: bool,
    codex_installed: impl FnOnce() -> bool,
) -> Option<String> {
    if !provider.eq_ignore_ascii_case(Provider::OpenAI.as_ref()) || !uses_chatgpt_subscription || !codex_installed() {
        return None;
    }
    Some(format!(
        "This session uses VT Code's unofficial ChatGPT subscription login. {}",
        crate::cli::auth::openai_route::CODEX_INSTALLED_HINT
    ))
}

pub(super) fn openai_fallback_model(model: &str) -> String {
    if model_catalog_entry("openai", model).is_some() {
        return model.to_string();
    }

    vtcode_core::config::constants::models::openai::DEFAULT_MODEL.to_string()
}

pub(super) async fn persist_runtime_selection(
    config: &mut VTCodeConfig,
    workspace: &Path,
    selection: &RuntimeModelSelection,
) -> Result<()> {
    config.agent.provider = selection.provider.clone();
    config.agent.default_model = selection.model.clone();
    config.agent.api_key_env = selection.api_key_env.clone();
    let tier_supported = selection
        .provider
        .parse::<Provider>()
        .map(|provider| {
            use vtcode_core::config::models::ProviderModelSupport;
            provider.supports_service_tier(&selection.model)
        })
        .unwrap_or(false);
    if !tier_supported {
        config.provider.openai.service_tier = None;
    }

    let mut manager = crate::main_helpers::load_workspace_config(workspace)?;
    manager.save_config(config)?;
    update_model_preference(&selection.provider, &selection.model).await.ok();
    Ok(())
}

pub(crate) async fn resolve_runtime_provider_auth(
    config: &VTCodeConfig,
    workspace: &Path,
    selection: &RuntimeModelSelection,
    first_run_occurred: bool,
    command: Option<&Commands>,
) -> Result<(String, Option<OpenAIChatGptAuthHandle>)> {
    if selection.provider.eq_ignore_ascii_case(crate::codex_app_server::CODEX_PROVIDER) {
        return Ok((String::new(), None));
    }

    if selection.provider.eq_ignore_ascii_case("openai") {
        if !selection
            .api_key_env
            .eq_ignore_ascii_case(Provider::OpenAI.default_api_key_env())
        {
            let resolved = vtcode_config::api_keys::resolve_credential_with_mode(
                &selection.provider,
                &selection.api_key_env,
                Some(workspace),
                config.agent.credential_storage_mode,
            )?;
            let api_key = resolved.and_then(|credential| credential.secret).ok_or_else(|| {
                anyhow!("{}", missing_api_key_message(config, selection, first_run_occurred, command, workspace))
            })?;
            let mut auth_config = config.auth.openai.clone();
            auth_config.preferred_method = OpenAIPreferredMethod::ApiKey;
            let auth = resolve_openai_auth(&auth_config, config.agent.credential_storage_mode, Some(api_key))?;
            return Ok((auth.api_key().to_string(), auth.handle()));
        }
        let storage_mode = config.agent.credential_storage_mode;
        let resolved = vtcode_config::api_keys::resolve_credential_with_mode(
            &selection.provider,
            &selection.api_key_env,
            Some(workspace),
            storage_mode,
        )?;
        let api_key = match resolved.and_then(|credential| credential.secret) {
            Some(api_key) => Some(api_key),
            None if config.auth.openai.preferred_method == OpenAIPreferredMethod::ApiKey => {
                vtcode_config::api_keys::load_stored_api_key_with_mode("openai", storage_mode)?
            }
            None => None,
        };
        let resolved = resolve_openai_auth(&config.auth.openai, config.agent.credential_storage_mode, api_key)
            .with_context(|| missing_api_key_message(config, selection, first_run_occurred, command, workspace))?;
        return Ok((resolved.api_key().to_string(), resolved.handle()));
    }

    if selection.provider.eq_ignore_ascii_case("copilot") {
        let status = probe_auth_status(&config.auth.copilot, Some(workspace)).await;
        return match status.kind {
            CopilotAuthStatusKind::Authenticated => Ok((String::new(), None)),
            CopilotAuthStatusKind::Unauthenticated | CopilotAuthStatusKind::AuthFlowFailed => {
                Err(anyhow::anyhow!(status.message.unwrap_or_else(|| {
                    missing_api_key_message(config, selection, first_run_occurred, command, workspace)
                })))
            }
            CopilotAuthStatusKind::ServerUnavailable => Err(anyhow::anyhow!(
                status.message.unwrap_or_else(|| {
                    "GitHub Copilot CLI is unavailable. Install `copilot`, set `VTCODE_COPILOT_COMMAND`, or configure `[auth.copilot].command`."
                        .to_string()
                })
            )),
        };
    }

    if is_local_model_without_remote_auth(selection) {
        return Ok((String::new(), None));
    }

    if let Some(custom_provider) = config.custom_provider(&selection.provider) {
        if custom_provider.uses_command_auth() {
            return Ok((String::new(), None));
        }
        if let Some(credential) = vtcode_config::api_keys::resolve_credential_with_mode(
            &selection.provider,
            &selection.api_key_env,
            Some(workspace),
            config.agent.credential_storage_mode,
        )? {
            if let Some(api_key) = credential.secret {
                return Ok((api_key, None));
            }
        }
    }

    let api_key = vtcode_config::api_keys::resolve_credential_with_mode(
        &selection.provider,
        &selection.api_key_env,
        Some(workspace),
        config.agent.credential_storage_mode,
    )?
    .and_then(|credential| credential.secret)
    .ok_or_else(|| anyhow!("{}", missing_api_key_message(config, selection, first_run_occurred, command, workspace)))?;
    Ok((api_key, None))
}

pub(super) fn is_local_model_without_remote_auth(selection: &RuntimeModelSelection) -> bool {
    let provider = selection.provider.trim().to_ascii_lowercase();
    matches!(provider.as_str(), "ollama" | "lmstudio" | "llamacpp" | "llama.cpp" | "llama-cpp")
        && !selection.model.to_ascii_lowercase().contains("cloud")
}

pub(super) fn missing_api_key_message(
    config: &VTCodeConfig,
    selection: &RuntimeModelSelection,
    first_run_occurred: bool,
    command: Option<&Commands>,
    workspace: &Path,
) -> String {
    let base = missing_api_key_message_body(config, selection, first_run_occurred, command, workspace);
    if command_launches_tui(command) {
        format!("{base} Or run `/doctor` to diagnose and fix setup.")
    } else {
        base
    }
}

pub(super) fn missing_api_key_message_body(
    config: &VTCodeConfig,
    selection: &RuntimeModelSelection,
    first_run_occurred: bool,
    command: Option<&Commands>,
    workspace: &Path,
) -> String {
    let provider_name = provider_label(&selection.provider, Some(config));
    let tui_hint = if command_launches_tui(command) {
        format!(
            "Run `/secret add {provider_name}` in the interactive session to store it in secure storage (recommended)."
        )
    } else {
        format!("Run `vtcode secret add {provider_name}` to store it in secure storage (recommended).")
    };

    let env_var = selection.api_key_env.clone();

    let env_hint = format!("Set {env_var} environment variable,");
    let config_hint = "configure it in vtcode.toml";

    let in_env = read_workspace_env_value(workspace, &env_var)
        .map(|v| v.is_some())
        .unwrap_or(false);
    let migrate_hint = if in_env {
        if command_launches_tui(command) {
            "Or run `/secret migrate` to move keys from workspace `.env` to secure storage."
        } else {
            "Or run `vtcode secret migrate` to move keys from workspace `.env` to secure storage."
        }
    } else {
        ""
    };

    if selection.provider.eq_ignore_ascii_case(crate::codex_app_server::CODEX_PROVIDER) {
        return format!(
            "Codex authentication is managed by the official `codex app-server`. Run `vtcode auth codex` or `vtcode login codex`. {}",
            crate::codex_app_server::codex_sidecar_requirement_note()
        );
    }

    if selection.provider.eq_ignore_ascii_case("copilot") {
        return "Authentication not found for GitHub Copilot. Run `vtcode login copilot`. Install `copilot` first if needed; `gh` is only an optional fallback."
            .to_string();
    }

    if let Some(custom_provider) = config.custom_provider(&selection.provider) {
        let custom_env_var = custom_provider.resolved_api_key_env();
        let custom_env_hint = format!("Set {custom_env_var} environment variable,");
        let custom_config_hint = "configure it in vtcode.toml under [[custom_providers]]";
        let base = if first_run_occurred {
            format!(
                "API key not found for {provider_name}. To fix:\n  1. {tui_hint}\n  2. {custom_env_hint} or\n  3. {custom_config_hint}\n\n{}",
                SETUP_RERUN_HINT
            )
        } else {
            format!(
                "API key not found for custom provider '{provider_name}'. {tui_hint} Or {custom_env_hint} {custom_config_hint}."
            )
        };
        let msg = if migrate_hint.is_empty() {
            base
        } else {
            format!("{}\n{}", base, migrate_hint)
        };
        return msg;
    }

    if selection.provider.eq_ignore_ascii_case("openai") {
        let base = format!(
            "Authentication not found for OpenAI. {tui_hint} Or {env_hint} {config_hint}, or run `vtcode login openai`."
        );
        if migrate_hint.is_empty() {
            return base;
        } else {
            return format!("{} {}", base, migrate_hint);
        }
    }

    if first_run_occurred {
        let base = format!(
            "API key not found for {provider_name}. To fix:\n  1. {tui_hint}\n  2. {env_hint} or\n  3. {config_hint}\n\n{}",
            SETUP_RERUN_HINT
        );
        if migrate_hint.is_empty() {
            base
        } else {
            format!("{}\n{}", base, migrate_hint)
        }
    } else {
        let base =
            format!("API key not found for provider '{}'. {tui_hint} Or {env_hint} {config_hint}", selection.provider,);
        if migrate_hint.is_empty() {
            base
        } else {
            format!("{} {}", base, migrate_hint)
        }
    }
}

#[cfg(test)]
mod unofficial_notice_tests {
    use super::unofficial_chatgpt_startup_notice;

    #[test]
    fn notice_only_for_openai_chatgpt_sessions_with_codex_installed() {
        let notice = unofficial_chatgpt_startup_notice("OpenAI", true, || true).expect("notice expected");
        assert!(notice.contains("unofficial"), "{notice}");
        assert!(notice.contains("vtcode login openai"), "{notice}");

        assert!(unofficial_chatgpt_startup_notice("openai", true, || false).is_none());
        assert!(unofficial_chatgpt_startup_notice("openai", false, || true).is_none());
        assert!(unofficial_chatgpt_startup_notice("codex", true, || true).is_none());
    }

    #[test]
    fn notice_skips_codex_probe_for_api_key_sessions() {
        let notice = unofficial_chatgpt_startup_notice("openai", false, || panic!("must not probe PATH"));
        assert!(notice.is_none());
    }
}
