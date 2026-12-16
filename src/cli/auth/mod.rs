use crate::agent::runloop::unified::state::CtrlCState;
use anyhow::{Context, Result, anyhow};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Notify;
use vtcode_auth::{
    AuthCallbackOutcome, AuthCodeCallbackServer, AuthCredentialsStoreMode, AuthStatus, OAuthCallbackPage,
    OAuthProvider, OpenRouterToken, PkceChallenge, clear_oauth_token_with_mode, exchange_code_for_token,
    generate_oauth_state, generate_pkce_challenge, get_auth_status_with_mode, get_auth_url, save_oauth_token_with_mode,
    start_auth_code_callback_server,
};
use vtcode_config::VTCodeConfig;
use vtcode_core::config::api_keys::ApiKeySources;
use vtcode_core::copilot::{
    COPILOT_AUTH_DOC_PATH, CopilotAuthEvent, CopilotAuthStatus, CopilotAuthStatusKind, login_with_events,
    logout_with_events, probe_auth_status,
};

use crate::agent::runloop::unified::url_guard::{UrlGuardPrompt, open_external_url};
use crate::codex_app_server::{
    CODEX_PROVIDER, CodexAccount, CodexAccountLoginCompleted, CodexAccountReadResponse, CodexAppServerClient,
    CodexLoginAccountResponse, CodexMcpServerStatus, ServerEvent, is_codex_cli_unavailable,
};

pub(crate) const OPENAI_PROVIDER: &str = "openai";
pub(crate) const OPENROUTER_PROVIDER: &str = "openrouter";
pub(crate) const COPILOT_PROVIDER: &str = "copilot";
const DEFAULT_OPENROUTER_CALLBACK_PORT: u16 = 8484;
const DEFAULT_FLOW_TIMEOUT_SECS: u64 = vtcode_config::constants::execution::DEFAULT_AUTH_FLOW_TIMEOUT_SECS;

/// Prepared OpenRouter OAuth login state.
///
/// Custom `Debug` redacts the PKCE verifier (secret) and auth URL (contains
/// the challenge + state, which are short-lived secrets).
#[derive(Clone)]
pub(crate) struct PreparedOpenRouterLogin {
    pub(crate) auth_url: String,
    callback_port: u16,
    timeout_secs: u64,
    storage_mode: AuthCredentialsStoreMode,
    pkce: PkceChallenge,
    state: String,
}

impl std::fmt::Debug for PreparedOpenRouterLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedOpenRouterLogin")
            .field("auth_url", &"<redacted>")
            .field("callback_port", &self.callback_port)
            .field("timeout_secs", &self.timeout_secs)
            .field("storage_mode", &self.storage_mode)
            .field("pkce", &self.pkce)
            .field("state", &"<redacted>")
            .finish()
    }
}

pub(crate) struct StartedOpenRouterLogin {
    prepared: PreparedOpenRouterLogin,
    callback_server: AuthCodeCallbackServer,
}

pub(crate) fn supports_oauth_provider(provider: &str) -> bool {
    provider.parse::<OAuthProvider>().is_ok()
}

pub(crate) fn supports_auth_provider(provider: &str) -> bool {
    provider.eq_ignore_ascii_case(COPILOT_PROVIDER)
        || provider.eq_ignore_ascii_case(CODEX_PROVIDER)
        || provider.eq_ignore_ascii_case(OPENAI_PROVIDER)
        || supports_oauth_provider(provider)
}

pub(crate) fn prepare_openrouter_login(vt_cfg: Option<&VTCodeConfig>) -> Result<PreparedOpenRouterLogin> {
    let callback_port = vt_cfg
        .map(|cfg| cfg.auth.openrouter.callback_port)
        .unwrap_or(DEFAULT_OPENROUTER_CALLBACK_PORT);
    let timeout_secs = vt_cfg
        .map(|cfg| cfg.auth.openrouter.flow_timeout_secs)
        .unwrap_or(DEFAULT_FLOW_TIMEOUT_SECS);
    let storage_mode = credential_storage_mode(vt_cfg);
    let pkce = generate_pkce_challenge()?;
    let state = generate_oauth_state()?;
    let auth_url = get_auth_url(&pkce, callback_port, &state);

    Ok(PreparedOpenRouterLogin {
        auth_url,
        callback_port,
        timeout_secs,
        storage_mode,
        pkce,
        state,
    })
}

pub(crate) async fn begin_openrouter_login(prepared: PreparedOpenRouterLogin) -> Result<StartedOpenRouterLogin> {
    let callback_server = start_auth_code_callback_server(
        prepared.callback_port,
        prepared.timeout_secs,
        OAuthCallbackPage::new(OAuthProvider::OpenRouter),
        prepared.state.clone(),
    )
    .await?;
    Ok(StartedOpenRouterLogin { prepared, callback_server })
}

pub(crate) async fn complete_openrouter_login(started: StartedOpenRouterLogin) -> Result<String> {
    let StartedOpenRouterLogin { prepared, callback_server } = started;

    match callback_server.wait().await? {
        AuthCallbackOutcome::Code(code) => persist_openrouter_login_code(prepared, &code).await,
        AuthCallbackOutcome::Cancelled => Err(oauth_flow_cancelled_error()),
        AuthCallbackOutcome::Error(error) => Err(anyhow!(error)),
    }
}

pub(crate) async fn complete_openrouter_login_with_tui_cancel(
    started: StartedOpenRouterLogin,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
) -> Result<String> {
    let StartedOpenRouterLogin { prepared, callback_server } = started;

    let outcome = wait_for_callback_or_cancel(callback_server.wait(), ctrl_c_state, ctrl_c_notify).await?;

    match outcome {
        AuthCallbackOutcome::Code(code) => persist_openrouter_login_code(prepared, &code).await,
        AuthCallbackOutcome::Cancelled => Err(oauth_flow_cancelled_error()),
        AuthCallbackOutcome::Error(error) => Err(anyhow!(error)),
    }
}

async fn persist_openrouter_login_code(prepared: PreparedOpenRouterLogin, code: &str) -> Result<String> {
    let api_key = exchange_code_for_token(code, &prepared.pkce).await?;
    let token = OpenRouterToken {
        api_key: api_key.clone(),
        obtained_at: now_secs(),
        expires_at: None,
        label: Some("VT Code OAuth".to_string()),
    };
    save_oauth_token_with_mode(&token, prepared.storage_mode)?;
    Ok(api_key)
}

async fn wait_for_callback_or_cancel<CallbackFut>(
    callback_future: CallbackFut,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
) -> Result<AuthCallbackOutcome>
where
    CallbackFut: Future<Output = Result<AuthCallbackOutcome>>,
{
    let cancel_future = wait_for_ctrl_c_cancel(ctrl_c_state, ctrl_c_notify);
    tokio::pin!(callback_future);
    tokio::pin!(cancel_future);

    tokio::select! {
        biased;
        _ = &mut cancel_future => {
            if ctrl_c_state.is_cancel_requested() {
                ctrl_c_state.mark_cancel_handled();
            }
            Ok(AuthCallbackOutcome::Cancelled)
        }
        outcome = &mut callback_future => outcome,
    }
}

async fn wait_for_ctrl_c_cancel(ctrl_c_state: &Arc<CtrlCState>, ctrl_c_notify: &Arc<Notify>) {
    if ctrl_c_state.is_cancel_requested() || ctrl_c_state.is_exit_requested() {
        return;
    }
    ctrl_c_notify.notified().await;
}

#[derive(Debug, thiserror::Error)]
#[error("OAuth flow was cancelled")]
struct OAuthFlowCancelled;

#[cold]
pub(crate) fn oauth_flow_cancelled_error() -> anyhow::Error {
    anyhow!(OAuthFlowCancelled)
}

pub(crate) fn is_oauth_flow_cancelled(err: &anyhow::Error) -> bool {
    err.is::<OAuthFlowCancelled>()
}

pub(crate) fn clear_openrouter_login(vt_cfg: Option<&VTCodeConfig>) -> Result<()> {
    clear_oauth_token_with_mode(credential_storage_mode(vt_cfg))
}

pub(crate) fn openrouter_auth_status(vt_cfg: Option<&VTCodeConfig>) -> Result<AuthStatus> {
    get_auth_status_with_mode(credential_storage_mode(vt_cfg))
}

pub(crate) async fn handle_login_command(
    vt_cfg: Option<&VTCodeConfig>,
    workspace: &Path,
    provider: &str,
    device_code: bool,
) -> Result<()> {
    let provider = provider.trim().to_ascii_lowercase();
    if device_code && provider != CODEX_PROVIDER {
        return Err(anyhow!("`--device-code` is currently supported only for `vtcode login codex`."));
    }

    if provider == OPENAI_PROVIDER {
        return openai_route::login_openai_via_codex_sidecar(vt_cfg, workspace).await;
    }

    if provider == CODEX_PROVIDER {
        return openai_route::run_codex_sidecar_login(vt_cfg, device_code).await;
    }

    if provider == COPILOT_PROVIDER {
        let auth_cfg = vt_cfg.map(|cfg| cfg.auth.copilot.clone()).unwrap_or_default();
        println!("Starting GitHub Copilot authentication via the official `copilot` CLI...");
        login_with_events(&auth_cfg, workspace, print_copilot_auth_event).await?;
        println!("GitHub Copilot authentication complete.");
        return Ok(());
    }

    match provider.parse::<OAuthProvider>() {
        Ok(OAuthProvider::OpenRouter) => {
            let prepared = prepare_openrouter_login(vt_cfg)?;
            let auth_url = prepared.auth_url.clone();
            let started = begin_openrouter_login(prepared).await?;
            println!("Starting OpenRouter OAuth authentication...");
            open_browser_or_print_url(&auth_url)?;
            let api_key = complete_openrouter_login(started).await?;
            println!("OpenRouter authentication complete.");
            println!(
                "Stored secure OAuth token. Key preview: {}",
                crate::startup::first_run_prompts::secret_input::key_preview_head(&api_key)
            );
            Ok(())
        }
        Err(()) => Err(anyhow!(
            "Authentication is not supported for provider '{provider}'. Supported providers: openai, openrouter, copilot, codex"
        )),
    }
}

pub(crate) async fn handle_logout_command(vt_cfg: Option<&VTCodeConfig>, provider: &str) -> Result<()> {
    let provider = provider.trim().to_ascii_lowercase();
    if provider == CODEX_PROVIDER {
        let client = CodexAppServerClient::connect(vt_cfg).await?;
        let status = client.account_read().await?;
        if status.account.is_none() {
            println!("Codex account credentials already cleared.");
            return Ok(());
        }
        client.account_logout().await?;
        println!("Codex account credentials cleared.");
        return Ok(());
    }

    if provider == OPENAI_PROVIDER {
        return openai_route::logout_openai_legacy_session();
    }

    if provider == COPILOT_PROVIDER {
        let workspace = current_auth_workspace();
        let auth_cfg = vt_cfg.map(|cfg| cfg.auth.copilot.clone()).unwrap_or_default();
        logout_with_events(&auth_cfg, &workspace, print_copilot_auth_event).await?;
        println!("GitHub Copilot authentication cleared.");
        return Ok(());
    }

    match provider.parse::<OAuthProvider>() {
        Ok(OAuthProvider::OpenRouter) => {
            if matches!(openrouter_auth_status(vt_cfg)?, AuthStatus::NotAuthenticated) {
                println!("OpenRouter OAuth token already cleared.");
                return Ok(());
            }
            clear_openrouter_login(vt_cfg)?;
            println!("OpenRouter OAuth token cleared.");
            Ok(())
        }
        Err(()) => Err(anyhow!(
            "Authentication is not supported for provider '{provider}'. Supported providers: openai, openrouter, copilot, codex"
        )),
    }
}

pub(crate) async fn handle_show_auth_command(vt_cfg: Option<&VTCodeConfig>, provider: Option<&str>) -> Result<()> {
    println!("Authentication Status");
    println!();

    match provider.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) if value.eq_ignore_ascii_case(CODEX_PROVIDER) => {
            let client = CodexAppServerClient::connect(vt_cfg).await?;
            render_codex_auth_status(
                client.account_read().await?,
                Some(client.mcp_server_status_list().await?.data.as_slice()),
            );
        }
        Some(value) if value.eq_ignore_ascii_case(COPILOT_PROVIDER) => {
            let workspace = current_auth_workspace();
            let auth_cfg = vt_cfg.map(|cfg| cfg.auth.copilot.clone()).unwrap_or_default();
            render_copilot_auth_status(probe_auth_status(&auth_cfg, Some(&workspace)).await);
        }
        Some(value) if value.eq_ignore_ascii_case(OPENAI_PROVIDER) => render_openai_auth_status(vt_cfg),
        Some(value) => match value.parse::<OAuthProvider>() {
            Ok(OAuthProvider::OpenRouter) => {
                render_openrouter_auth_status(openrouter_auth_status(vt_cfg)?, credential_storage_mode(vt_cfg))
            }
            Err(()) => {
                return Err(anyhow!(
                    "Authentication is not supported for provider '{value}'. Supported providers: openai, openrouter, copilot, codex"
                ));
            }
        },
        None => {
            match CodexAppServerClient::connect(vt_cfg).await {
                Ok(client) => {
                    let mcp_statuses = client.mcp_server_status_list().await?;
                    render_codex_auth_status(client.account_read().await?, Some(mcp_statuses.data.as_slice()));
                }
                Err(err) if is_codex_cli_unavailable(&err) => {
                    render_codex_unavailable_status();
                }
                Err(err) => return Err(err),
            }
            println!();
            render_openrouter_auth_status(openrouter_auth_status(vt_cfg)?, credential_storage_mode(vt_cfg));
            println!();
            render_openai_auth_status(vt_cfg);
            println!();
            let workspace = current_auth_workspace();
            let auth_cfg = vt_cfg.map(|cfg| cfg.auth.copilot.clone()).unwrap_or_default();
            render_copilot_auth_status(probe_auth_status(&auth_cfg, Some(&workspace)).await);
            println!();
            println!("Use `vtcode login <provider>` to authenticate.");
            println!("Use `vtcode logout <provider>` to clear stored credentials.");
        }
    }

    Ok(())
}

fn credential_storage_mode(vt_cfg: Option<&VTCodeConfig>) -> AuthCredentialsStoreMode {
    vt_cfg.map(|cfg| cfg.agent.credential_storage_mode).unwrap_or_default()
}

fn current_auth_workspace() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub(crate) fn open_browser_or_print_url(url: &str) -> Result<()> {
    println!("Open this URL to continue:");
    println!(
        "{}{}{}",
        vtcode_commons::ansi_codes::hyperlink_open(url),
        url,
        vtcode_commons::ansi_codes::hyperlink_close(),
    );

    if !confirm_cli_browser_open(url)? {
        println!("Automatic browser launch skipped. Open the URL manually if you want to continue.");
        return Ok(());
    }

    if let Err(err) = open_external_url(url) {
        tracing::warn!("{err}");
    }

    Ok(())
}

async fn wait_for_codex_account_login_completion(
    events: &mut tokio::sync::broadcast::Receiver<ServerEvent>,
    login_id: Option<&str>,
) -> Result<CodexAccountLoginCompleted> {
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                return Err(anyhow!("lost connection while waiting for Codex login completion"));
            }
        };

        if event.method != "account/login/completed" {
            continue;
        }

        let completion: CodexAccountLoginCompleted =
            serde_json::from_value(event.params).context("invalid Codex login completion event")?;
        if login_id.is_none() || completion.login_id.as_deref() == login_id {
            return Ok(completion);
        }
    }
}

fn render_codex_auth_status(status: CodexAccountReadResponse, mcp_statuses: Option<&[CodexMcpServerStatus]>) {
    println!("Codex");
    match status.account {
        Some(CodexAccount::ApiKey) => {
            println!("  Auth: API key");
        }
        Some(CodexAccount::ChatGpt { email, plan_type }) => {
            println!("  Auth: ChatGPT");
            println!("  Account: {email}");
            println!("  Plan: {plan_type}");
        }
        None if status.requires_openai_auth => {
            println!("  Auth: not authenticated");
        }
        None => {
            println!("  Auth: not required");
        }
    }

    if let Some(mcp_statuses) = mcp_statuses
        && !mcp_statuses.is_empty()
    {
        println!("  MCP:");
        for server in mcp_statuses {
            println!("    {}: {}", server.name, server.auth_status);
        }
    }
}

fn render_codex_unavailable_status() {
    println!("Codex");
    println!("  Auth: sidecar unavailable");
    println!("  Help: {}", crate::codex_app_server::codex_sidecar_requirement_note());
}

fn print_codex_login_summary(status: &CodexAccountReadResponse) {
    println!("Codex authentication complete.");
    if let Some(CodexAccount::ChatGpt { email, plan_type }) = &status.account {
        println!("Account: {email}");
        println!("Plan: {plan_type}");
    }
}

fn print_existing_codex_auth_summary(status: &CodexAccountReadResponse) {
    match &status.account {
        Some(CodexAccount::ApiKey) => println!("Codex is already authenticated with an API key."),
        Some(CodexAccount::ChatGpt { email, plan_type }) => {
            println!("Codex is already authenticated.");
            println!("Account: {email}");
            println!("Plan: {plan_type}");
        }
        None => {}
    }
}

fn confirm_cli_browser_open(url: &str) -> Result<bool> {
    let Some(prompt) = UrlGuardPrompt::parse(url.to_string()) else {
        return Ok(false);
    };

    if vtcode_tui_runtime::ui::terminal::is_piped_input() || vtcode_tui_runtime::ui::terminal::is_piped_output() {
        println!("Automatic browser launch skipped because approval requires an interactive terminal.");
        return Ok(false);
    }

    for line in prompt.cli_lines() {
        println!("{line}");
    }

    print!("Open in browser now? [y/N]: ");
    vtcode_tui_runtime::ui::terminal::flush_stdout();
    let input = vtcode_tui_runtime::ui::terminal::read_line().map_err(|err| anyhow!("stdin read failed: {err}"))?;
    Ok(cli_browser_open_approved(&input))
}
fn cli_browser_open_approved(input: &str) -> bool {
    matches!(input.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

pub(crate) mod openai_route;
mod status_render;
use status_render::{
    now_secs, print_copilot_auth_event, render_copilot_auth_status, render_openai_auth_status,
    render_openrouter_auth_status,
};
#[cfg(test)]
mod tests;
