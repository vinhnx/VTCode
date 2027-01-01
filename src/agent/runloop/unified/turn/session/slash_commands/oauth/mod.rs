use crate::agent::runloop::ui_list;
use crate::agent::runloop::ui_list::Tone;
use anstyle::{AnsiColor, Color, Effects, Style as AnsiStyle};
use anyhow::Result;
use vtcode_auth::{AuthCredentialsStoreMode, AuthStatus};
use vtcode_core::copilot::{
    COPILOT_AUTH_DOC_PATH, CopilotAuthEvent, CopilotAuthStatus, CopilotAuthStatusKind, login_with_events,
    logout_with_events, probe_auth_status,
};
use vtcode_core::hooks::SessionEndReason;
use vtcode_core::llm::factory::{ProviderConfig, create_provider_with_config};
use vtcode_core::utils::ansi_codes::notify_attention;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineListSelection;

use super::{Session, SlashCommandControl, ui};
use crate::agent::runloop::slash_commands::OAuthAction;
use crate::agent::runloop::ui::build_inline_header_context;
use crate::agent::runloop::unified::external_url_guard::{
    ExternalUrlGuardContext, ExternalUrlOpenOutcome, request_external_url_open,
};
use crate::cli::auth::openai_route::OPENAI_LOGIN_TUI_HINT;
use crate::cli::auth::{
    COPILOT_PROVIDER, OPENAI_PROVIDER, OPENROUTER_PROVIDER, begin_openrouter_login, clear_openrouter_login,
    complete_openrouter_login_with_tui_cancel, is_oauth_flow_cancelled, openrouter_auth_status,
    prepare_openrouter_login, supports_auth_provider,
};

const OAUTH_PROVIDER_PREFIX: &str = "oauth-provider:";
const OAUTH_PROVIDER_BACK: &str = "oauth-provider:back";

fn credential_storage_mode(s: &Session<'_>) -> AuthCredentialsStoreMode {
    s.vt_cfg
        .as_ref()
        .map(|cfg| cfg.agent.credential_storage_mode)
        .unwrap_or_default()
}

pub(super) async fn handle_oauth(
    s: &mut Session<'_>,
    action: OAuthAction,
    provider: Option<String>,
) -> Result<SlashCommandControl> {
    let Some(provider) = (match provider {
        Some(provider) => Some(provider),
        None => pick_oauth_provider(s, action).await?,
    }) else {
        return Ok(SlashCommandControl::Continue);
    };
    match action {
        OAuthAction::Login => handle_oauth_login(s, &provider).await,
        OAuthAction::Logout => handle_oauth_logout(s, &provider).await,
    }
}

async fn pick_oauth_provider(s: &mut Session<'_>, action: OAuthAction) -> Result<Option<String>> {
    let verb = match action {
        OAuthAction::Login => "login",
        OAuthAction::Logout => "logout",
    };
    if !s.renderer.supports_inline_ui() {
        let usage = format!("Usage: /{verb} <{OPENAI_PROVIDER}|{OPENROUTER_PROVIDER}|{COPILOT_PROVIDER}>");
        s.renderer.line(MessageStyle::Info, &usage)?;
        return Ok(None);
    }
    if !ui::ensure_selection_ui_available(s, &format!("opening authentication {verb}"))? {
        return Ok(None);
    }

    show_oauth_provider_modal(s, action).await?;
    Ok(match ui::wait_for_list_modal_selection(s).await {
        Some(InlineListSelection::ConfigAction(key)) if key != OAUTH_PROVIDER_BACK => {
            key.strip_prefix(OAUTH_PROVIDER_PREFIX).map(str::to_string)
        }
        _ => None,
    })
}

pub(crate) async fn handle_oauth_login(s: &mut Session<'_>, provider: &str) -> Result<SlashCommandControl> {
    // ChatGPT plans sign in through the Codex sidecar, which runs from the
    // terminal (`vtcode login openai`); VT Code has no in-session ChatGPT login.
    if provider == OPENAI_PROVIDER {
        s.renderer.line(MessageStyle::Info, OPENAI_LOGIN_TUI_HINT)?;
        return Ok(SlashCommandControl::Continue);
    }
    // The OpenRouter browser flow needs a round-trip plus modal input, neither
    // of which exists without inline UI. Copilot stays available: it shells
    // out to the `copilot` CLI with text-driven events.
    if !s.renderer.supports_inline_ui() && provider != COPILOT_PROVIDER {
        s.renderer.line(
            MessageStyle::Info,
            &format!("OAuth login for {provider} needs a browser flow. Run `vtcode login {provider}` in a terminal."),
        )?;
        return Ok(SlashCommandControl::Continue);
    }
    let vt_cfg = s.vt_cfg.as_ref();

    match provider {
        COPILOT_PROVIDER => {
            s.renderer
                .line(MessageStyle::Info, "Starting GitHub Copilot authentication via the official `copilot` CLI...")?;
            render_copilot_auth_intro(&mut s.renderer, CopilotAuthAction::Login)?;
            let workspace = s.config.workspace.clone();
            let auth_cfg = s.vt_cfg.as_ref().map(|cfg| cfg.auth.copilot.clone()).unwrap_or_default();
            login_with_events(&auth_cfg, &workspace, |event| render_copilot_auth_event(&mut s.renderer, event)).await?;
            sync_copilot_runtime_if_active(s).await?;
            s.renderer
                .line(MessageStyle::Info, "Successfully authenticated with GitHub Copilot.")?;
            if s.config.provider.eq_ignore_ascii_case(COPILOT_PROVIDER) {
                s.renderer
                    .line(MessageStyle::Output, "Switched the current session to GitHub Copilot.")?;
            }
        }
        OPENROUTER_PROVIDER => {
            s.renderer
                .line(MessageStyle::Info, "Starting OpenRouter OAuth authentication...")?;
            let prepared = prepare_openrouter_login(vt_cfg)?;
            let auth_url = prepared.auth_url.clone();
            if let Some(control) = open_browser_with_guidance(s, &auth_url).await? {
                return Ok(control);
            }
            let started = begin_openrouter_login(prepared).await?;
            s.renderer
                .line(MessageStyle::Info, "Waiting for OpenRouter OAuth callback...")?;
            let api_key =
                match complete_openrouter_login_with_tui_cancel(started, &s.ctrl_c_state, &s.ctrl_c_notify).await {
                    Ok(api_key) => api_key,
                    Err(err) if is_oauth_flow_cancelled(&err) => {
                        if s.ctrl_c_state.is_exit_requested() {
                            return Ok(SlashCommandControl::BreakWithReason(SessionEndReason::Exit));
                        }
                        s.renderer
                            .line(MessageStyle::Info, "OpenRouter OAuth authentication cancelled.")?;
                        return Ok(SlashCommandControl::Continue);
                    }
                    Err(err) => return Err(err),
                };
            s.renderer
                .line(MessageStyle::Info, "Successfully authenticated with OpenRouter.")?;
            s.renderer
                .line(MessageStyle::Output, "Stored the OAuth token using your configured credential storage mode.")?;
            s.renderer.line(
                MessageStyle::Output,
                &format!(
                    "Key preview: {}",
                    crate::startup::first_run_prompts::secret_input::key_preview_head(&api_key)
                ),
            )?;
        }
        _ => {}
    }

    Ok(SlashCommandControl::Continue)
}

async fn handle_oauth_logout(s: &mut Session<'_>, provider: &str) -> Result<SlashCommandControl> {
    let vt_cfg = s.vt_cfg.as_ref();

    match provider {
        COPILOT_PROVIDER => {
            s.renderer
                .line(MessageStyle::Info, "Starting GitHub Copilot logout via the official `copilot` CLI...")?;
            render_copilot_auth_intro(&mut s.renderer, CopilotAuthAction::Logout)?;
            let auth_cfg = vt_cfg.map(|cfg| cfg.auth.copilot.clone()).unwrap_or_default();
            logout_with_events(&auth_cfg, &s.config.workspace, |event| {
                render_copilot_auth_event(&mut s.renderer, event)
            })
            .await?;
            sync_copilot_runtime_if_active(s).await?;
            s.renderer
                .line(MessageStyle::Info, "GitHub Copilot authentication cleared successfully.")?;
            if s.config.provider.eq_ignore_ascii_case(COPILOT_PROVIDER) {
                s.renderer.line(
                    MessageStyle::Output,
                    "The current GitHub Copilot session no longer has active credentials.",
                )?;
            }
        }
        OPENROUTER_PROVIDER => {
            if matches!(openrouter_auth_status(vt_cfg)?, AuthStatus::NotAuthenticated) {
                if vtcode_core::config::api_keys::get_api_key_with_mode(OPENROUTER_PROVIDER, credential_storage_mode(s))
                    .is_ok()
                {
                    s.renderer.line(
                        MessageStyle::Info,
                        "OpenRouter OAuth token already cleared; using OPENROUTER_API_KEY.",
                    )?;
                } else {
                    s.renderer
                        .line(MessageStyle::Info, "No stored OpenRouter OAuth token to clear.")?;
                }
                return Ok(SlashCommandControl::Continue);
            }
            clear_openrouter_login(vt_cfg)?;
            s.renderer
                .line(MessageStyle::Info, "OpenRouter OAuth token cleared successfully.")?;
        }
        OPENAI_PROVIDER => {
            // Always clear: the presence probe treats unreadable entries as
            // absent, and those must still be deleted.
            let was_present = vtcode_auth::legacy_openai_chatgpt_session_present();
            vtcode_auth::clear_legacy_openai_chatgpt_session()?;
            let message = if was_present {
                "Removed the ChatGPT session stored by an older VT Code release."
            } else {
                "No stored ChatGPT session to remove. OpenAI API keys are managed with /secret."
            };
            s.renderer.line(MessageStyle::Info, message)?;
        }
        _ => {}
    }

    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_show_auth_status(
    s: &mut Session<'_>,
    provider: Option<String>,
) -> Result<SlashCommandControl> {
    let provider = provider.map(|value| value.trim().to_ascii_lowercase());
    if let Some(provider_name) = provider.as_deref()
        && !supports_auth_provider(provider_name)
    {
        s.renderer.line(
            MessageStyle::Error,
            &format!(
                "Authentication status not supported for provider: {provider_name}. Supported providers: openai, openrouter, copilot"
            ),
        )?;
        return Ok(SlashCommandControl::Continue);
    }

    s.renderer.line(MessageStyle::Info, "Authentication Status")?;
    s.renderer.line(MessageStyle::Output, "")?;
    let vt_cfg = s.vt_cfg.as_ref();
    let storage_mode = credential_storage_mode(s);

    if provider.is_none() || provider.as_deref() == Some(OPENROUTER_PROVIDER) {
        render_openrouter_auth_status(&mut s.renderer, openrouter_auth_status(vt_cfg)?, storage_mode)?;
    }

    if provider.is_none() {
        s.renderer.line(MessageStyle::Output, "")?;
    }

    if provider.is_none() || provider.as_deref() == Some(OPENAI_PROVIDER) {
        render_openai_auth_status(
            &mut s.renderer,
            storage_mode,
            s.config.provider.eq_ignore_ascii_case(OPENAI_PROVIDER),
        )?;
    }

    if provider.is_none() {
        s.renderer.line(MessageStyle::Output, "")?;
    }

    if provider.is_none() || provider.as_deref() == Some(COPILOT_PROVIDER) {
        let auth_cfg = vt_cfg.map(|cfg| cfg.auth.copilot.clone()).unwrap_or_default();
        let status = probe_auth_status(&auth_cfg, Some(&s.config.workspace)).await;
        render_copilot_auth_status(&mut s.renderer, status)?;
    }

    if provider.is_none() {
        s.renderer.line(MessageStyle::Output, "")?;
        s.renderer
            .line(MessageStyle::Output, "Use /login or /logout to manage stored authentication.")?;
    }

    Ok(SlashCommandControl::Continue)
}

async fn open_browser_with_guidance(s: &mut Session<'_>, auth_url: &str) -> Result<Option<SlashCommandControl>> {
    match request_external_url_open(
        ExternalUrlGuardContext::new(&s.handle, &mut s.session, &s.ctrl_c_state, &s.ctrl_c_notify),
        auth_url,
    )
    .await?
    {
        ExternalUrlOpenOutcome::Opened => {
            s.renderer.line(MessageStyle::Info, "Opening browser for authentication...")?;
            s.renderer.hyperlink_line(MessageStyle::Response, auth_url)?;
            Ok(None)
        }
        ExternalUrlOpenOutcome::OpenFailed(err) => {
            s.renderer.line(MessageStyle::Info, "Opening browser for authentication...")?;
            s.renderer.hyperlink_line(MessageStyle::Response, auth_url)?;
            s.renderer
                .line(MessageStyle::Error, &format!("Failed to open browser automatically: {err}"))?;
            s.renderer
                .line(MessageStyle::Info, "Please open the URL manually in your browser.")?;
            Ok(None)
        }
        ExternalUrlOpenOutcome::Cancelled => {
            s.renderer.line(MessageStyle::Info, "Cancelled opening authentication link.")?;
            Ok(Some(SlashCommandControl::Continue))
        }
        ExternalUrlOpenOutcome::Exit => Ok(Some(SlashCommandControl::BreakWithReason(SessionEndReason::Exit))),
        ExternalUrlOpenOutcome::Unsupported => {
            s.renderer
                .line(MessageStyle::Error, "Blocked unsupported authentication link target.")?;
            Ok(Some(SlashCommandControl::Continue))
        }
    }
}

async fn show_oauth_provider_modal(s: &mut Session<'_>, action: OAuthAction) -> Result<()> {
    let vt_cfg = s.vt_cfg.as_ref();
    let openrouter_status = openrouter_auth_status(vt_cfg)?;
    let openai_legacy_session = vtcode_auth::legacy_openai_chatgpt_session_present();
    let copilot_auth_cfg = vt_cfg.map(|cfg| cfg.auth.copilot.clone()).unwrap_or_default();
    let copilot_status = probe_auth_status(&copilot_auth_cfg, Some(&s.config.workspace)).await;

    let items = vec![
        ui_list::action(
            "GitHub Copilot",
            copilot_modal_subtitle(action, &copilot_status),
            Some(copilot_modal_badge(&copilot_status)),
            Tone::Accent,
            Some(InlineListSelection::ConfigAction(format!("{OAUTH_PROVIDER_PREFIX}{COPILOT_PROVIDER}"))),
        )
        .with_search_value("github copilot cli auth".to_string()),
        ui_list::action(
            "OpenAI ChatGPT plan",
            openai_modal_subtitle(action, openai_legacy_session),
            Some(openai_modal_badge(action, openai_legacy_session)),
            Tone::Accent,
            Some(InlineListSelection::ConfigAction(format!("{OAUTH_PROVIDER_PREFIX}{OPENAI_PROVIDER}"))),
        )
        .with_search_value("openai chatgpt codex subscription".to_string()),
        ui_list::action(
            "OpenRouter",
            openrouter_modal_subtitle(action, &openrouter_status),
            Some(openrouter_modal_badge(&openrouter_status)),
            Tone::Accent,
            Some(InlineListSelection::ConfigAction(format!("{OAUTH_PROVIDER_PREFIX}{OPENROUTER_PROVIDER}"))),
        )
        .with_search_value("openrouter oauth".to_string()),
        ui_list::action(
            "Back",
            "Close this dialog".to_string(),
            None,
            Tone::Neutral,
            Some(InlineListSelection::ConfigAction(OAUTH_PROVIDER_BACK.to_string())),
        )
        .with_search_value("back close cancel".to_string()),
    ];

    s.renderer.show_list_modal(
        oauth_modal_title(action),
        oauth_modal_lines(action),
        items,
        Some(InlineListSelection::ConfigAction(format!("{OAUTH_PROVIDER_PREFIX}{COPILOT_PROVIDER}"))),
        None,
    );
    Ok(())
}

fn oauth_modal_title(action: OAuthAction) -> &'static str {
    match action {
        OAuthAction::Login => "Authentication login",
        OAuthAction::Logout => "Authentication logout",
    }
}

fn oauth_modal_lines(action: OAuthAction) -> Vec<String> {
    match action {
        OAuthAction::Login => vec![
            "Choose a provider to connect.".to_string(),
            "Credentials stay in secure storage; GitHub Copilot uses the official CLI.".to_string(),
        ],
        OAuthAction::Logout => vec![
            "Choose a provider to disconnect.".to_string(),
            "This removes the stored authentication session for the selected provider.".to_string(),
        ],
    }
}

mod status;

use status::{
    CopilotAuthAction, copilot_modal_badge, copilot_modal_subtitle, openai_modal_badge, openai_modal_subtitle,
    openrouter_modal_badge, openrouter_modal_subtitle, render_copilot_auth_event, render_copilot_auth_intro,
    render_copilot_auth_status, render_openai_auth_status, render_openrouter_auth_status,
    sync_copilot_runtime_if_active,
};

#[cfg(test)]
mod tests;
