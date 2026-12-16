use super::{
    clear_openrouter_login, cli_browser_open_approved, handle_login_command, prepare_openrouter_login,
    wait_for_callback_or_cancel,
};
use crate::agent::runloop::unified::state::{CtrlCSignal, CtrlCState};
use serial_test::serial;
use std::future;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Notify;
use vtcode_auth::{
    AuthCallbackOutcome, AuthCredentialsStoreMode, OpenRouterToken, clear_oauth_token_with_mode,
    load_oauth_token_with_mode, save_oauth_token_with_mode,
};

use vtcode_config::VTCodeConfig;

fn config_with_storage_mode(mode: AuthCredentialsStoreMode) -> VTCodeConfig {
    let mut config = VTCodeConfig::default();
    config.agent.credential_storage_mode = mode;
    config
}

fn sample_openrouter_token(api_key: &str) -> OpenRouterToken {
    OpenRouterToken {
        api_key: api_key.to_string(),
        obtained_at: 1,
        expires_at: None,
        label: Some("test-token".to_string()),
    }
}

#[test]
fn openrouter_login_adds_a_redacted_csrf_state() {
    let prepared = prepare_openrouter_login(None).expect("prepare OpenRouter login");
    assert!(prepared.auth_url.contains("state="));
    assert!(!prepared.state.is_empty());
    let debug = format!("{prepared:?}");
    assert!(!debug.contains(&prepared.state), "state must not be logged: {debug}");
}

#[test]
fn cli_browser_open_approved_accepts_yes_only() {
    assert!(cli_browser_open_approved("y"));
    assert!(cli_browser_open_approved("YES"));
    assert!(!cli_browser_open_approved("n"));
    assert!(!cli_browser_open_approved(""));
}

#[tokio::test]
async fn callback_wait_returns_cancelled_when_ctrl_c_is_pending() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    assert!(matches!(ctrl_c_state.register_signal(), CtrlCSignal::Cancel));
    let ctrl_c_notify = Arc::new(Notify::new());

    let outcome = wait_for_callback_or_cancel(
        future::pending::<Result<AuthCallbackOutcome, anyhow::Error>>(),
        &ctrl_c_state,
        &ctrl_c_notify,
    )
    .await
    .expect("cancelled callback wait");

    assert!(matches!(outcome, AuthCallbackOutcome::Cancelled));
    assert!(!ctrl_c_state.is_cancel_requested());
}

#[tokio::test]
async fn device_code_flag_is_rejected_for_non_codex_provider() {
    let error = handle_login_command(None, Path::new("."), "openai", true)
        .await
        .expect_err("non-codex device-code login should fail");

    assert!(error.to_string().contains("supported only for `vtcode login codex`"));
}

#[tokio::test]
async fn openai_login_requires_codex_sidecar_and_never_starts_browser_oauth() {
    let workspace = tempfile::tempdir().expect("workspace");
    let mut config = VTCodeConfig::default();
    config.agent.codex_app_server.command = workspace.path().join("missing-codex").display().to_string();

    let error = handle_login_command(Some(&config), workspace.path(), "openai", false)
        .await
        .expect_err("openai login without codex must fail");
    let message = format!("{error:#}");

    assert!(message.contains("official Codex sidecar"), "{message}");
    assert!(message.contains("OPENAI_API_KEY"), "{message}");
    assert!(!workspace.path().join("vtcode.toml").exists(), "a failed login must not switch the saved provider");
}

#[test]
#[serial]
fn openrouter_logout_clears_only_configured_storage_mode() {
    let _ = clear_oauth_token_with_mode(AuthCredentialsStoreMode::File);
    let _ = clear_oauth_token_with_mode(AuthCredentialsStoreMode::Keyring);

    let file_token = sample_openrouter_token("file-token");
    let keyring_token = sample_openrouter_token("keyring-token");
    if save_oauth_token_with_mode(&file_token, AuthCredentialsStoreMode::File).is_err() {
        return;
    }

    if save_oauth_token_with_mode(&keyring_token, AuthCredentialsStoreMode::Keyring).is_err() {
        let _ = clear_oauth_token_with_mode(AuthCredentialsStoreMode::File);
        return;
    }

    let Some(loaded_keyring_token) =
        load_oauth_token_with_mode(AuthCredentialsStoreMode::Keyring).expect("load keyring token after save")
    else {
        let _ = clear_oauth_token_with_mode(AuthCredentialsStoreMode::File);
        let _ = clear_oauth_token_with_mode(AuthCredentialsStoreMode::Keyring);
        return;
    };
    if loaded_keyring_token.api_key != "keyring-token" {
        let _ = clear_oauth_token_with_mode(AuthCredentialsStoreMode::File);
        let _ = clear_oauth_token_with_mode(AuthCredentialsStoreMode::Keyring);
        return;
    }

    let config = config_with_storage_mode(AuthCredentialsStoreMode::File);
    clear_openrouter_login(Some(&config)).expect("clear openrouter login");

    assert!(
        load_oauth_token_with_mode(AuthCredentialsStoreMode::File)
            .expect("load file token")
            .is_none()
    );
    assert_eq!(
        load_oauth_token_with_mode(AuthCredentialsStoreMode::Keyring)
            .expect("load keyring token")
            .expect("keyring token should remain")
            .api_key,
        "keyring-token"
    );

    let _ = clear_oauth_token_with_mode(AuthCredentialsStoreMode::File);
    let _ = clear_oauth_token_with_mode(AuthCredentialsStoreMode::Keyring);
}
