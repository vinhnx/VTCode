//! ChatGPT plan requests in the model picker API-key step.

use super::*;

fn openai_api_key_selection() -> SelectionDetail {
    SelectionDetail {
        provider_key: "openai".to_string(),
        provider_label: "OpenAI".to_string(),
        provider_enum: Some(Provider::OpenAI),
        model_id: "gpt-5.6-sol".to_string(),
        model_display: "GPT-5.6 Sol".to_string(),
        known_model: true,
        context_window: None,
        reasoning_supported: true,
        reasoning_effort_supported: true,
        reasoning_optional: false,
        reasoning_off_model: None,
        service_tier_supported: true,
        requires_api_key: true,
        env_key: "OPENAI_API_KEY".to_string(),
        mimo_auth_method: None,
    }
}

#[tokio::test]
async fn openai_login_input_points_to_codex_sidecar_and_is_never_stored_as_a_key() {
    for input in ["login", "LOGIN", "login unofficial"] {
        let mut picker = base_picker_state("openai", "gpt-5.6-sol");
        picker.selection = Some(openai_api_key_selection());

        let progress = picker
            .handle_api_key(&mut AnsiRenderer::stdout(), input)
            .await
            .expect("login request should only print guidance");

        assert!(matches!(progress, ModelPickerProgress::InProgress), "{input}");
        assert!(picker.pending_api_key.is_none(), "{input} must not become an API key");
        assert!(picker.pending_credential_source.is_none(), "{input}");
    }
}

#[tokio::test]
async fn openai_api_key_input_is_still_accepted() {
    let mut picker = base_picker_state("openai", "gpt-5.6-sol");
    picker.selection = Some(openai_api_key_selection());

    picker
        .handle_api_key(&mut AnsiRenderer::stdout(), "sk-test-key")
        .await
        .expect("api key input");

    assert_eq!(picker.pending_api_key.as_deref(), Some("sk-test-key"));
}

#[test]
fn login_request_matches_only_a_leading_login_word() {
    assert!(is_openai_login_request(" login "));
    assert!(is_openai_login_request("Login unofficial"));
    assert!(!is_openai_login_request("sk-login"));
    assert!(!is_openai_login_request(""));
}
