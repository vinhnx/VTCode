use super::*;

fn unauthenticated_startup_context(workspace: &Path) -> StartupContext {
    let mut startup = test_startup_context(workspace);
    startup.provider_auth_error = Some("API key not found for provider 'gemini'.".to_string());
    startup.agent_config.api_key.clear();
    startup
}

#[tokio::test]
async fn config_discover_reports_boot_auth_failure_without_disconnecting() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, _) = test_service_context(unauthenticated_startup_context(&workspace), workspace);
    context.state.lock().await.initialized = true;
    let request = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::String("discover-unauthenticated".into()),
        method: protocol::method::CONFIG_DISCOVER.into(),
        params: json!({}),
    };
    let (result, shutdown) = handle_request(&context, &request).await.expect("config discover");
    assert!(!shutdown);
    let snapshot: ConfigurationSnapshot = serde_json::from_value(result).expect("snapshot");
    assert!(!snapshot.authenticated);
    assert_eq!(snapshot.provider, "gemini");
    assert_eq!(snapshot.credential_setup_command, "vtcode secret add gemini");
}

#[tokio::test]
async fn config_select_to_local_provider_recovers_authentication() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, _) = test_service_context(unauthenticated_startup_context(&workspace), workspace);
    context.state.lock().await.initialized = true;
    let local = catalog_models("", "")
        .into_iter()
        .find(|model| model.provider == "ollama" && !model.id.to_ascii_lowercase().contains("cloud"))
        .expect("local ollama catalog entry");
    let request = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::String("select-ollama".into()),
        method: protocol::method::CONFIG_SELECT.into(),
        params: serde_json::to_value(ModelSelectParams {
            provider: local.provider.clone(),
            model: local.id.clone(),
        })
        .expect("select params"),
    };
    let (result, shutdown) = handle_request(&context, &request).await.expect("config select");
    assert!(!shutdown);
    let snapshot: ConfigurationSnapshot = serde_json::from_value(result).expect("snapshot");
    assert!(snapshot.authenticated);
    assert_eq!(snapshot.provider, local.provider);
    assert_eq!(snapshot.model, local.id);

    let agent = active_agent_config(&context).await;
    assert_eq!(agent.provider, local.provider);
    assert!(agent.api_key.is_empty(), "local providers resolve no remote credential");
}

#[tokio::test]
async fn failed_override_resolution_keeps_selection_but_reports_unauthenticated() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, _) = test_service_context(test_startup_context(&workspace), workspace.clone());
    // A provider identity that cannot exist in the environment or secure
    // storage, so resolution deterministically fails without touching env.
    let auth = catalog::resolve_override_auth(
        &context,
        "vtcode-test-unconfigured-provider",
        "vtcode-test-model",
        "VTCODE_TEST_UNCONFIGURED_PROVIDER_KEY",
    )
    .await;
    assert!(auth.error.is_some());
    assert!(auth.api_key.is_empty());

    {
        let mut state = context.state.lock().await;
        state.model_override = Some(ModelSelectParams {
            provider: "vtcode-test-unconfigured-provider".to_string(),
            model: "vtcode-test-model".to_string(),
        });
        state.model_override_auth = Some(auth);
    }
    let agent = active_agent_config(&context).await;
    assert!(agent.api_key.is_empty(), "a failed override must not leak the boot key");
    let snapshot = configuration_snapshot(&context, &agent).await.expect("snapshot");
    assert!(!snapshot.authenticated);
}

#[tokio::test]
async fn credential_setup_command_matches_provider_auth_route() {
    // `vtcode login` only supports openai/openrouter/copilot/codex; every
    // other key-based provider must point at `vtcode secret add` so desktop
    // users are not sent to a command that rejects their provider. Local
    // providers advertise no command, and only secret-add providers offer the
    // in-app form.
    for (provider, expected, secret_store) in [
        ("meta", "vtcode secret add meta", Some(("meta", "META_API_KEY"))),
        ("gemini", "vtcode secret add gemini", Some(("gemini", "GEMINI_API_KEY"))),
        ("anthropic", "vtcode secret add anthropic", Some(("anthropic", "ANTHROPIC_API_KEY"))),
        ("openai", "vtcode login openai", None),
        ("openrouter", "vtcode login openrouter", None),
        ("copilot", "vtcode login copilot", None),
        ("codex", "vtcode login codex", None),
        ("ollama", "", None),
        ("", "vtcode auth", None),
        ("  ", "vtcode auth", None),
        ("  meta  ", "vtcode secret add meta", Some(("meta", "META_API_KEY"))),
        ("typo-provider", "vtcode secret add typo-provider", Some(("typo-provider", "TYPO_PROVIDER_API_KEY"))),
    ] {
        let directory = tempfile::tempdir().expect("workspace");
        let workspace = directory.path().to_path_buf();
        let mut startup = test_startup_context(&workspace);
        startup.provider_auth_error = Some("missing credentials".to_string());
        startup.agent_config.provider = provider.to_string();
        startup.agent_config.api_key.clear();
        let (context, _) = test_service_context(startup, workspace);
        context.state.lock().await.initialized = true;
        let agent = active_agent_config(&context).await;
        let snapshot = configuration_snapshot(&context, &agent).await.expect("snapshot");
        assert!(!snapshot.authenticated, "provider {provider:?} stays unauthenticated");
        assert_eq!(snapshot.credential_setup_command, expected, "provider {provider:?}");
        assert_eq!(
            snapshot.secret_store,
            secret_store.map(|(info_provider, env_var)| protocol::SecretStoreInfo {
                provider: info_provider.to_string(),
                env_var: env_var.to_string(),
            }),
            "provider {provider:?} form support",
        );
    }
}

#[tokio::test]
async fn start_session_refuses_external_acp_presets_before_installing_a_runtime() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let mut startup = test_startup_context(&workspace);
    startup.agent_config.provider = "Copilot-CLI".to_string();
    let (context, _) = test_service_context(startup, workspace);
    context.state.lock().await.initialized = true;

    let error = start_session(&context, "external-acp-refused".into(), None)
        .await
        .expect_err("a preset provider cannot drive the desktop runloop");
    let message = error.to_string();
    assert!(message.contains("external ACP agent `copilot-cli`"), "{message}");
    assert!(message.contains("vtcode --provider copilot-cli"), "{message}");
    assert!(context.state.lock().await.runtime.is_none(), "no host runtime is installed");
}
