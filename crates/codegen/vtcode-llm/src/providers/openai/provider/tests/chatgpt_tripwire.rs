use super::super::chatgpt_tripwire::CHATGPT_BACKEND_TRIPWIRE_HINT;
use super::*;

fn external_chatgpt_provider(server: &MockServer, refresh_calls: &Arc<Mutex<usize>>) -> OpenAIProvider {
    OpenAIProvider::new_with_client(
        String::new(),
        Some(OpenAIChatGptAuthHandle::new_external(
            OpenAIChatGptSession {
                openai_api_key: String::new(),
                id_token: "id-token".to_string(),
                access_token: "oauth-access".to_string(),
                refresh_token: String::new(),
                account_id: Some("acc_123".to_string()),
                email: None,
                plan: Some("plus".to_string()),
                obtained_at: 1,
                refreshed_at: u64::MAX / 2,
                expires_at: None,
            },
            true,
            Arc::new(ExternalSessionRefresher { calls: Arc::clone(refresh_calls) }),
        )),
        models::openai::GPT_5.to_string(),
        reqwest::Client::builder().no_proxy().build().expect("test client"),
        chatgpt_mock_base_url(server),
        TimeoutsConfig::default(),
    )
}

async fn mount_responses_status(server: &MockServer, status: u16, body: &str) {
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(ResponseTemplate::new(status).set_body_string(body.to_string()))
        .mount(server)
        .await;
}

fn error_message(err: &provider::LLMError) -> &str {
    match err {
        provider::LLMError::Authentication { message, .. } | provider::LLMError::Provider { message, .. } => message,
        other => panic!("unexpected error variant: {other:?}"),
    }
}

#[tokio::test]
async fn chatgpt_backend_401_after_refresh_trips_with_codex_hint() {
    let Some(server) = start_mock_server_or_skip().await else {
        return;
    };
    mount_responses_status(&server, 401, r#"{"detail":"Unauthorized"}"#).await;
    let refresh_calls = Arc::new(Mutex::new(0usize));
    let provider = external_chatgpt_provider(&server, &refresh_calls);

    let err = provider
        .generate(sample_request(models::openai::GPT_5))
        .await
        .expect_err("401 must fail");

    assert!(matches!(err, provider::LLMError::Authentication { .. }), "got {err:?}");
    let message = error_message(&err);
    assert!(message.contains("HTTP 401"), "{message}");
    assert!(message.contains(CHATGPT_BACKEND_TRIPWIRE_HINT), "{message}");
    // The refresh-once retry still runs before the tripwire fires.
    assert_eq!(*refresh_calls.lock().expect("mutex not poisoned"), 1);
}

#[tokio::test]
async fn chatgpt_backend_403_trips_as_authentication_error() {
    let Some(server) = start_mock_server_or_skip().await else {
        return;
    };
    mount_responses_status(&server, 403, r#"{"detail":"Forbidden"}"#).await;
    let refresh_calls = Arc::new(Mutex::new(0usize));
    let provider = external_chatgpt_provider(&server, &refresh_calls);

    let err = provider
        .stream_request(sample_request(models::openai::GPT_5))
        .await
        .err()
        .expect("403 must fail before streaming");

    assert!(matches!(err, provider::LLMError::Authentication { .. }), "got {err:?}");
    assert!(error_message(&err).contains(CHATGPT_BACKEND_TRIPWIRE_HINT));
}

#[tokio::test]
async fn chatgpt_backend_blank_404_trips_as_provider_error() {
    let Some(server) = start_mock_server_or_skip().await else {
        return;
    };
    mount_responses_status(&server, 404, "").await;
    let refresh_calls = Arc::new(Mutex::new(0usize));
    let provider = external_chatgpt_provider(&server, &refresh_calls);

    let err = provider
        .stream_normalized_request(sample_request(models::openai::GPT_5))
        .await
        .err()
        .expect("404 must fail");

    assert!(matches!(err, provider::LLMError::Provider { .. }), "got {err:?}");
    let message = error_message(&err);
    assert!(message.contains("HTTP 404"), "{message}");
    assert!(message.contains(CHATGPT_BACKEND_TRIPWIRE_HINT), "{message}");
    // 404 is not an auth status, so no refresh retry happens.
    assert_eq!(*refresh_calls.lock().expect("mutex not poisoned"), 0);
}

#[tokio::test]
async fn chatgpt_backend_429_keeps_rate_limit_handling() {
    let Some(server) = start_mock_server_or_skip().await else {
        return;
    };
    mount_responses_status(&server, 429, r#"{"error":{"message":"rate limit exceeded"}}"#).await;
    let refresh_calls = Arc::new(Mutex::new(0usize));
    let provider = external_chatgpt_provider(&server, &refresh_calls);

    let err = provider
        .generate(sample_request(models::openai::GPT_5))
        .await
        .expect_err("429 must fail");

    assert!(!format!("{err:?}").contains(CHATGPT_BACKEND_TRIPWIRE_HINT), "got {err:?}");
}

#[tokio::test]
async fn chatgpt_backend_model_not_found_404_keeps_model_error() {
    let Some(server) = start_mock_server_or_skip().await else {
        return;
    };
    mount_responses_status(
        &server,
        404,
        r#"{"error":{"message":"The model does not exist","code":"model_not_found"}}"#,
    )
    .await;
    let refresh_calls = Arc::new(Mutex::new(0usize));
    let provider = external_chatgpt_provider(&server, &refresh_calls);

    let err = provider
        .generate(sample_request(models::openai::GPT_5))
        .await
        .expect_err("model-not-found must fail");

    let rendered = format!("{err:?}");
    assert!(rendered.contains("Model not available"), "{rendered}");
    assert!(!rendered.contains(CHATGPT_BACKEND_TRIPWIRE_HINT), "{rendered}");
}

#[tokio::test]
async fn api_key_backend_401_does_not_trip() {
    let Some(server) = start_mock_server_or_skip().await else {
        return;
    };
    mount_responses_status(&server, 401, r#"{"error":{"message":"Incorrect API key"}}"#).await;
    let provider = OpenAIProvider::new_with_client(
        "sk-test".to_string(),
        None,
        models::openai::GPT_5.to_string(),
        reqwest::Client::builder().no_proxy().build().expect("test client"),
        native_openai_mock_base_url(&server),
        TimeoutsConfig::default(),
    );

    let err = provider
        .generate(sample_request(models::openai::GPT_5))
        .await
        .expect_err("401 must fail");

    let rendered = format!("{err:?}");
    assert!(!rendered.contains(CHATGPT_BACKEND_TRIPWIRE_HINT), "{rendered}");
    assert!(!rendered.contains("ChatGPT subscription backend"), "{rendered}");
}
