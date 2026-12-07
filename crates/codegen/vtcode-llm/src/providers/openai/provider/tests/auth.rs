use super::*;

#[test]
fn openai_auth_backend_setup_uses_api_key_base_url_and_static_auth() {
    let setup = OpenAIBackendSetup::from_api_key_config(None);

    assert_eq!(setup.base_url(), urls::OPENAI_API_BASE);
    assert!(matches!(setup.kind(), OpenAIBackendKind::ApiKey));
    assert!(!setup.uses_refreshable_auth());
    assert!(setup.clone().with_custom_command_auth().uses_refreshable_auth());
}

#[test]
fn openai_base_url_override_applies_to_api_key_path() {
    // Locks `OPENAI_BASE_URL` handling (discussion #764): config `base_url`
    // wins, then `OPENAI_BASE_URL`, then the built-in default, so a local
    // recording proxy can capture/replay a session without code changes or TLS
    // interception.
    let env = vtcode_commons::env_lock::lock();
    let previous = std::env::var_os(env_vars::OPENAI_BASE_URL);
    env.set_var(env_vars::OPENAI_BASE_URL, "http://127.0.0.1:8931/v1");

    let api_key_setup = OpenAIBackendSetup::from_api_key_config(None);
    assert_eq!(api_key_setup.base_url(), "http://127.0.0.1:8931/v1");
    assert!(matches!(api_key_setup.kind(), OpenAIBackendKind::ApiKey));

    let explicit_api_key = OpenAIBackendSetup::from_api_key_config(Some("https://proxy.example/v1".to_string()));
    assert_eq!(explicit_api_key.base_url(), "https://proxy.example/v1");

    env.restore_var(env_vars::OPENAI_BASE_URL, previous);
}

#[tokio::test]
async fn custom_provider_auth_retries_with_refreshed_tokens_after_401() {
    let Some(server) = start_mock_server_or_skip().await else {
        return;
    };
    let tempdir = TempDir::new().expect("tempdir");
    let seen_bearer_tokens = Arc::new(Mutex::new(Vec::new()));

    Mock::given(method("GET"))
        .and(path("/custom-auth-retry"))
        .respond_with(mock_retry_by_call_count(Arc::clone(&seen_bearer_tokens)))
        .expect(2)
        .mount(&server)
        .await;

    let provider = OpenAIProvider::from_custom_config(
        "mycorp".to_string(),
        "MyCorp".to_string(),
        None,
        Some(models::openai::GPT_5.to_string()),
        Some(native_openai_mock_base_url(&server)),
        None,
        None,
        None,
        None,
        Some(CustomProviderAuthHandle::new(
            custom_provider_auth_fixture(&tempdir, &["first-token", "second-token"]),
            None,
        )),
        None,
    );

    let response = provider
        .send_authorized(|auth| {
            provider.authorize_with_api_key(
                provider.http_client.get(format!("{}{}", server.uri(), "/custom-auth-retry")),
                auth,
            )
        })
        .await
        .expect("request should succeed after command-auth refresh");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        seen_bearer_tokens.lock().expect("mutex not poisoned").as_slice(),
        &["Bearer first-token".to_string(), "Bearer second-token".to_string()]
    );
}

#[test]
fn openai_request_auth_debug_redacts_bearer_token() {
    use super::super::super::backend_setup::OpenAIRequestAuth;

    let auth = OpenAIRequestAuth::bearer_token("sk-secret-bearer-token".to_string());
    let debug_str = format!("{auth:?}");
    assert!(!debug_str.contains("sk-secret-bearer-token"), "bearer token leaked in Debug: {debug_str}");
}
