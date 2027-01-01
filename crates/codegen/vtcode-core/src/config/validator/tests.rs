use super::*;
use serial_test::serial;

#[test]
fn validates_model_exists() {
    let mut config = VTCodeConfig::default();
    config.agent.provider = "google".to_owned();
    config.agent.default_model = crate::config::constants::models::google::DEFAULT_MODEL.to_owned();

    let result = config_report(&config);
    // Model exists, so there should be no model-specific lookup error.
    assert!(!result.errors.iter().any(|e| { e.contains("not found for provider 'google'") }));
}

#[test]
fn custom_provider_skips_builtin_model_catalog_checks() {
    let mut config = VTCodeConfig::default();
    config.agent.provider = "mycorp".to_owned();
    config.agent.default_model = "totally-custom-model".to_owned();
    config.custom_providers.push(vtcode_config::core::CustomProviderConfig {
        name: "mycorp".to_string(),
        display_name: "MyCorporateName".to_string(),
        base_url: "https://llm.example/v1".to_string(),
        context_window: None,
        api_key_env: "MYCORP_API_KEY".to_string(),
        auth: None,
        model: "totally-custom-model".to_string(),
        models: Vec::new(),
        ..vtcode_config::core::CustomProviderConfig::default()
    });

    let result = config_report(&config);

    assert!(result.errors.is_empty());
}

#[test]
fn copilot_managed_auth_model_accepts_live_raw_ids() {
    assert!(is_managed_auth_model(Some(Provider::Copilot), "gpt-5-codex"));
    assert!(!is_managed_auth_model(Some(Provider::Copilot), "   "));
}

#[test]
fn detects_missing_model() {
    let mut config = VTCodeConfig::default();
    config.agent.provider = "google".to_owned();
    config.agent.default_model = "nonexistent-model".to_owned();

    let result = config_report(&config);
    assert!(result.errors.iter().any(|e| e.contains("not found")));
}

#[test]
fn retention_warning_for_non_responses_model() {
    let mut cfg = VTCodeConfig::default();
    cfg.prompt_cache.providers.openai.prompt_cache_retention = Some(PromptCacheRetention::H24);
    let msg = check_prompt_cache_retention_compat(&cfg, "gpt-oss-20b", "openai");
    assert!(msg.is_some());
}

#[test]
fn retention_ok_for_responses_model() {
    let mut cfg = VTCodeConfig::default();
    cfg.prompt_cache.providers.openai.prompt_cache_retention = Some(PromptCacheRetention::H24);
    let msg = check_prompt_cache_retention_compat(&cfg, crate::config::constants::models::openai::GPT_5_6, "openai");
    assert!(msg.is_none());
}

#[test]
fn retention_ok_for_gpt_alias() {
    let mut cfg = VTCodeConfig::default();
    cfg.prompt_cache.providers.openai.prompt_cache_retention = Some(PromptCacheRetention::H24);
    let msg = check_prompt_cache_retention_compat(&cfg, crate::config::constants::models::openai::GPT, "openai");
    assert!(msg.is_none());
}

#[test]
fn hosted_shell_warning_for_non_responses_model() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;

    let msg = check_openai_hosted_shell_compat(&cfg, "gpt-oss-20b", "openai");
    assert!(msg.is_some());
}

#[test]
fn hosted_shell_warning_for_missing_container_reference_id() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.environment =
        crate::config::core::OpenAIHostedShellEnvironment::ContainerReference;

    let msg = check_openai_hosted_shell_compat(&cfg, crate::config::constants::models::openai::GPT_5, "openai");
    assert!(msg.is_some());
}

#[test]
fn hosted_shell_warning_for_auto_only_fields_on_container_reference() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.environment =
        crate::config::core::OpenAIHostedShellEnvironment::ContainerReference;
    cfg.provider.openai.hosted_shell.container_id = Some("cntr_123".to_string());
    cfg.provider.openai.hosted_shell.file_ids = vec!["file_123".to_string()];
    cfg.provider.openai.hosted_shell.network_policy.policy_type =
        vtcode_config::core::OpenAIHostedShellNetworkPolicyType::Allowlist;
    cfg.provider.openai.hosted_shell.network_policy.allowed_domains = vec!["httpbin.org".to_string()];

    let msg = check_openai_hosted_shell_compat(&cfg, crate::config::constants::models::openai::GPT_5, "openai");
    assert!(msg.is_some());
}

#[test]
fn hosted_shell_ok_for_valid_responses_config() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;

    let msg = check_openai_hosted_shell_compat(&cfg, crate::config::constants::models::openai::GPT_5_6, "openai");
    assert!(msg.is_none());
}

#[test]
fn hosted_shell_ok_for_gpt_alias() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;

    let msg = check_openai_hosted_shell_compat(&cfg, crate::config::constants::models::openai::GPT, "openai");
    assert!(msg.is_none());
}

#[test]
fn hosted_shell_warning_for_empty_skill_reference_id() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.skills = vec![vtcode_config::core::OpenAIHostedSkill::SkillReference {
        skill_id: "   ".to_string(),
        version: vtcode_config::core::OpenAIHostedSkillVersion::default(),
    }];

    let msg = check_openai_hosted_shell_compat(&cfg, "gpt-5.6-sol", "openai");

    assert!(
        msg.as_deref()
            .unwrap_or_default()
            .contains("provider.openai.hosted_shell.skills[0].skill_id")
    );
}

#[test]
fn hosted_shell_warning_for_empty_inline_bundle() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.skills =
        vec![vtcode_config::core::OpenAIHostedSkill::Inline { bundle_b64: " ".to_string(), sha256: None }];

    let msg = check_openai_hosted_shell_compat(&cfg, "gpt-5.6-sol", "openai");

    assert!(
        msg.as_deref()
            .unwrap_or_default()
            .contains("provider.openai.hosted_shell.skills[0].bundle_b64")
    );
}

#[test]
fn hosted_shell_warning_for_empty_allowlist_domains() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.network_policy.policy_type =
        vtcode_config::core::OpenAIHostedShellNetworkPolicyType::Allowlist;

    let msg = check_openai_hosted_shell_compat(&cfg, "gpt-5.6-sol", "openai");

    assert!(msg.as_deref().unwrap_or_default().contains("network_policy.allowed_domains"));
}

#[test]
fn hosted_shell_warning_for_secret_domain_outside_allowlist() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.network_policy.policy_type =
        vtcode_config::core::OpenAIHostedShellNetworkPolicyType::Allowlist;
    cfg.provider.openai.hosted_shell.network_policy.allowed_domains = vec!["pypi.org".to_string()];
    cfg.provider.openai.hosted_shell.network_policy.domain_secrets =
        vec![vtcode_config::core::OpenAIHostedShellDomainSecret {
            domain: "httpbin.org".to_string(),
            name: "API_KEY".to_string(),
            value: "secret".to_string(),
        }];

    let msg = check_openai_hosted_shell_compat(&cfg, "gpt-5.6-sol", "openai");

    assert!(msg.as_deref().unwrap_or_default().contains("domain_secrets[0].domain"));
}

// ── OpenAI: credential errors come from the startup resolver ──

#[test]
fn openai_without_api_key_does_not_emit_static_warning() {
    // The startup auth resolver owns OpenAI credential errors, including
    // the migration message for retired ChatGPT sessions, so the static
    // validator must not emit a second, less specific error.
    let mut config = VTCodeConfig::default();
    config.agent.provider = "openai".to_owned();
    config.agent.default_model = "gpt-5".to_owned();

    let result = config_report(&config);
    assert!(
        result.missing_api_key.is_none(),
        "OpenAI should not emit a static API-key warning: {:?}",
        result.missing_api_key
    );
}

#[test]
#[serial]
fn non_openai_provider_still_requires_api_key() {
    // A non-OpenAI, non-Codex provider without an API key must still
    // produce a static API-key error. Use a fictional provider that is
    // very unlikely to have an env var set on the developer's machine.
    let mut config = VTCodeConfig::default();
    config.agent.provider = "ztestprov".to_owned();
    config.agent.default_model = "zmodel".to_owned();
    // Ensure no env var is set for this fictional provider.
    let prev = std::env::var("ZTESTPROV_API_KEY").ok();
    vtcode_commons::env_lock::set_var("ZTESTPROV_API_KEY", "");

    let result = config_report(&config);
    vtcode_commons::env_lock::lock().restore_var("ZTESTPROV_API_KEY", prev.as_deref());

    assert!(
        result
            .missing_api_key
            .as_deref()
            .is_some_and(|e| e.contains("API key not found for provider 'ztestprov'")),
        "non-OpenAI provider should still require an API key: {:?}",
        result.missing_api_key
    );
    assert!(result.errors.iter().all(|e| !e.contains("API key not found")));
}

#[test]
fn deprecated_openai_model_diagnostic_is_present() {
    // A deprecated OpenAI model that is not in the model DB should produce
    // the deprecation diagnostic with a replacement suggestion.
    let mut config = VTCodeConfig::default();
    config.agent.provider = "openai".to_owned();
    config.agent.default_model = "o3".to_owned(); // deprecated → gpt-5.6-sol

    let result = config_report(&config);
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.contains("gpt-5.6-sol") || e.contains("deprecated") || e.contains("Update your config")),
        "deprecated OpenAI model should produce a replacement diagnostic: errors={:?}",
        result.errors
    );
}

#[test]
fn removed_meta_contributor_model_diagnostic_is_present() {
    let mut config = VTCodeConfig::default();
    config.agent.provider = "meta".to_owned();
    config.agent.default_model = "muse-spark-1.3-contributor".to_owned();
    let errors = config_report(&config).errors;
    let diagnostic = errors
        .iter()
        .any(|e| e.contains("muse-spark-1.3") && e.contains("December 16, 2026"));
    assert!(diagnostic, "errors={errors:?}");
}
