//! OpenAI ChatGPT login gating in the model picker API-key step.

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
        uses_chatgpt_auth: false,
        env_key: "OPENAI_API_KEY".to_string(),
        mimo_auth_method: None,
    }
}

#[tokio::test]
async fn openai_login_stays_in_picker_when_ctrl_c_cancels_auth() {
    let mut picker = base_picker_state("openai", "gpt-5.6-sol");
    picker.selection = Some(openai_api_key_selection());

    let (handle, mut session) = session_with_channels();
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let ctrl_c_state = Arc::new(CtrlCState::new());
    assert!(matches!(ctrl_c_state.register_signal(), crate::agent::runloop::unified::state::CtrlCSignal::Cancel));
    let ctrl_c_notify = Arc::new(Notify::new());
    let url_guard = crate::agent::runloop::unified::external_url_guard::ExternalUrlGuardContext::new(
        &handle,
        &mut session,
        &ctrl_c_state,
        &ctrl_c_notify,
    );

    let progress = picker
        .handle_api_key(&mut renderer, OPENAI_UNOFFICIAL_LOGIN_INPUT, url_guard)
        .await
        .expect("openai login should cancel cleanly");

    assert!(matches!(progress, ModelPickerProgress::InProgress));
    assert!(picker.pending_api_key.is_none());
}

#[tokio::test]
async fn openai_plain_login_warns_without_starting_unofficial_auth() {
    let mut picker = base_picker_state("openai", "gpt-5.6-sol");
    picker.selection = Some(openai_api_key_selection());

    let (handle, mut session) = session_with_channels();
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    // No cancel is registered: if plain `login` started the OAuth flow it
    // would block on the browser-open modal and trip the timeout below.
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let ctrl_c_notify = Arc::new(Notify::new());
    let url_guard = crate::agent::runloop::unified::external_url_guard::ExternalUrlGuardContext::new(
        &handle,
        &mut session,
        &ctrl_c_state,
        &ctrl_c_notify,
    );

    let progress = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        picker.handle_api_key(&mut renderer, "login", url_guard),
    )
    .await
    .expect("plain login must not start the OAuth flow")
    .expect("plain login should only warn");

    assert!(matches!(progress, ModelPickerProgress::InProgress));
    assert!(picker.pending_api_key.is_none());
}
