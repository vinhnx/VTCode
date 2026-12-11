use super::*;

pub(super) fn copilot_modal_subtitle(action: OAuthProviderAction, status: &CopilotAuthStatus) -> String {
    match action {
        OAuthProviderAction::Login => match status.kind {
            CopilotAuthStatusKind::Authenticated => {
                "Managed auth is connected; rerun the Copilot CLI login to replace the active session.".to_string()
            }
            CopilotAuthStatusKind::Unauthenticated => {
                "Sign in with your GitHub Copilot subscription through the official Copilot CLI.".to_string()
            }
            CopilotAuthStatusKind::ServerUnavailable => {
                format!(
                    "Copilot CLI unavailable; install `copilot` or configure `[auth.copilot].command`. See {COPILOT_AUTH_DOC_PATH}."
                )
            }
            CopilotAuthStatusKind::AuthFlowFailed => {
                "Authentication needs attention; rerun the Copilot CLI login flow.".to_string()
            }
        },
        OAuthProviderAction::Logout => match status.kind {
            CopilotAuthStatusKind::Authenticated => "Remove the active GitHub Copilot CLI session.".to_string(),
            _ => "No stored GitHub Copilot session to remove.".to_string(),
        },
        OAuthProviderAction::Refresh => "GitHub Copilot requires a new login instead of token refresh.".to_string(),
    }
}

pub(super) fn copilot_modal_badge(action: OAuthProviderAction, status: &CopilotAuthStatus) -> String {
    if matches!(action, OAuthProviderAction::Refresh) {
        return "Info".to_string();
    }

    match status.kind {
        CopilotAuthStatusKind::Authenticated => "Connected".to_string(),
        CopilotAuthStatusKind::ServerUnavailable => "Unavailable".to_string(),
        CopilotAuthStatusKind::AuthFlowFailed => "Attention".to_string(),
        CopilotAuthStatusKind::Unauthenticated => "Auth".to_string(),
    }
}

pub(super) fn openai_modal_subtitle(action: OAuthProviderAction, legacy_session_present: bool) -> String {
    match action {
        OAuthProviderAction::Login => {
            "ChatGPT plans sign in through the official Codex sidecar with `vtcode login openai`.".to_string()
        }
        OAuthProviderAction::Logout if legacy_session_present => {
            "Remove the ChatGPT session left by an older VT Code release.".to_string()
        }
        OAuthProviderAction::Logout => "No stored ChatGPT session to remove.".to_string(),
        OAuthProviderAction::Refresh => {
            "Nothing to refresh; ChatGPT plans sign in through the Codex sidecar.".to_string()
        }
    }
}

pub(super) fn openai_modal_badge(action: OAuthProviderAction, legacy_session_present: bool) -> String {
    match action {
        OAuthProviderAction::Login => "Codex".to_string(),
        OAuthProviderAction::Logout if legacy_session_present => "Legacy".to_string(),
        OAuthProviderAction::Logout => "None".to_string(),
        OAuthProviderAction::Refresh => "Info".to_string(),
    }
}

pub(super) fn openrouter_modal_subtitle(action: OAuthProviderAction, status: &AuthStatus) -> String {
    match action {
        OAuthProviderAction::Login => match status {
            AuthStatus::Authenticated { label, .. } => format!(
                "Connected{}; re-authenticate to replace the stored OpenRouter token.",
                label.as_deref().map(|value| format!(" as {value}")).unwrap_or_default()
            ),
            AuthStatus::NotAuthenticated => "Sign in with OpenRouter OAuth.".to_string(),
        },
        OAuthProviderAction::Logout => match status {
            AuthStatus::Authenticated { .. } => "Remove the stored OpenRouter OAuth token.".to_string(),
            AuthStatus::NotAuthenticated => "No stored OpenRouter OAuth token to remove.".to_string(),
        },
        OAuthProviderAction::Refresh => {
            "OpenRouter does not expose a refresh-token flow; reconnect with /login openrouter.".to_string()
        }
    }
}

pub(super) fn openrouter_modal_badge(action: OAuthProviderAction, status: &AuthStatus) -> String {
    if matches!(action, OAuthProviderAction::Refresh) {
        return "Info".to_string();
    }
    match status {
        AuthStatus::Authenticated { .. } => "Connected".to_string(),
        AuthStatus::NotAuthenticated => "OAuth".to_string(),
    }
}

pub(super) fn render_openrouter_auth_status(
    renderer: &mut AnsiRenderer,
    status: AuthStatus,
    storage_mode: AuthCredentialsStoreMode,
) -> Result<()> {
    match status {
        AuthStatus::Authenticated { label, age_seconds, expires_in } => {
            renderer.line(MessageStyle::Info, "OpenRouter: authenticated (OAuth)")?;
            if let Some(label) = label {
                renderer.line(MessageStyle::Output, &format!("  Label: {label}"))?;
            }
            renderer.line(
                MessageStyle::Output,
                &format!(
                    "  Token obtained: {}",
                    vtcode_commons::message_timestamp::format_turn_elapsed(std::time::Duration::from_secs(age_seconds))
                ),
            )?;
            if let Some(expires_in) = expires_in {
                renderer.line(
                    MessageStyle::Output,
                    &format!(
                        "  Expires in: {}",
                        vtcode_commons::message_timestamp::format_turn_elapsed(std::time::Duration::from_secs(
                            expires_in
                        ))
                    ),
                )?;
            }
        }
        AuthStatus::NotAuthenticated => {
            if vtcode_core::config::api_keys::get_api_key_with_mode(
                OPENROUTER_PROVIDER,
                &ApiKeySources::default(),
                storage_mode,
            )
            .is_ok()
            {
                renderer.line(MessageStyle::Info, "OpenRouter: using configured API key")?;
            } else {
                renderer.line(MessageStyle::Info, "OpenRouter: not authenticated")?;
            }
        }
    }
    Ok(())
}

pub(super) fn render_openai_auth_status(
    renderer: &mut AnsiRenderer,
    storage_mode: AuthCredentialsStoreMode,
    current_provider_is_openai: bool,
) -> Result<()> {
    let api_key_available =
        vtcode_core::config::api_keys::get_api_key_with_mode(OPENAI_PROVIDER, &ApiKeySources::default(), storage_mode)
            .is_ok();
    if api_key_available {
        renderer.line(MessageStyle::Info, "OpenAI: using configured API key")?;
    } else {
        renderer.line(MessageStyle::Info, "OpenAI: no API key configured")?;
        renderer.line(MessageStyle::Output, "  Add one with /secret or set OPENAI_API_KEY.")?;
    }
    if current_provider_is_openai {
        let usage = if api_key_available {
            "using OPENAI_API_KEY"
        } else {
            "no active OpenAI credential"
        };
        renderer.line(MessageStyle::Output, &format!("  Current session: {usage}"))?;
    }
    renderer.line(
        MessageStyle::Output,
        "  ChatGPT plan: run `vtcode login openai` in a terminal (official Codex sidecar).",
    )?;
    if vtcode_auth::legacy_openai_chatgpt_session_present() {
        renderer.line(
            MessageStyle::Output,
            "  A ChatGPT session from an older VT Code release is stored but unused; /logout openai deletes it.",
        )?;
    }
    Ok(())
}

pub(super) fn render_copilot_auth_status(renderer: &mut AnsiRenderer, status: CopilotAuthStatus) -> Result<()> {
    match status.kind {
        CopilotAuthStatusKind::Authenticated => {
            renderer.line(MessageStyle::Info, "GitHub Copilot: authenticated (managed auth via Copilot CLI)")?;
        }
        CopilotAuthStatusKind::Unauthenticated => {
            renderer.line(MessageStyle::Info, "GitHub Copilot: not authenticated")?;
        }
        CopilotAuthStatusKind::ServerUnavailable => {
            renderer.line(MessageStyle::Warning, "GitHub Copilot: CLI unavailable")?;
        }
        CopilotAuthStatusKind::AuthFlowFailed => {
            renderer.line(MessageStyle::Warning, "GitHub Copilot: auth flow failed")?;
        }
    }

    if let Some(message) = status.message.as_deref()
        && !message.trim().is_empty()
    {
        renderer.line(MessageStyle::Output, &format!("  Details: {message}"))?;
    }

    if matches!(status.kind, CopilotAuthStatusKind::ServerUnavailable) {
        renderer.line(
            MessageStyle::Output,
            &format!("  Help: install `copilot` or configure `[auth.copilot].command`; see {COPILOT_AUTH_DOC_PATH}."),
        )?;
    }

    Ok(())
}

pub(super) async fn sync_copilot_runtime_if_active(ctx: &mut SlashCommandContext<'_>) -> Result<()> {
    if !ctx.config.provider.eq_ignore_ascii_case(COPILOT_PROVIDER) {
        return Ok(());
    }

    let provider = create_provider_with_config(
        COPILOT_PROVIDER,
        ProviderConfig {
            api_key: Some(String::new()),
            copilot_auth: ctx.vt_cfg.as_ref().map(|cfg| cfg.auth.copilot.clone()),
            base_url: None,
            model: Some(ctx.config.model.clone()),
            prompt_cache: Some(ctx.config.prompt_cache.clone()),
            timeouts: None,
            openai: ctx.vt_cfg.as_ref().map(|cfg| cfg.provider.openai.clone()),
            anthropic: configured_anthropic_config(ctx.vt_cfg.as_ref()),
            openrouter: None,
            model_behavior: ctx.config.model_behavior.clone(),
            workspace_root: Some(ctx.config.workspace.clone()),
        },
    )?;
    *ctx.provider_client = provider;
    ctx.config.api_key.clear();

    let next_header_context = build_inline_header_context(
        ctx.config,
        ctx.vt_cfg.as_ref(),
        ctx.session_bootstrap,
        "GitHub Copilot".to_string(),
        ctx.config.model.clone(),
        ctx.provider_client.effective_context_size(&ctx.config.model),
        ctx.config.reasoning_effort.as_str().to_string(),
    )
    .await?;
    ctx.header_context.clone_from(&next_header_context);
    ctx.handle.set_header_context(next_header_context);

    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum CopilotAuthAction {
    Login,
    Logout,
}

pub(super) fn render_copilot_auth_intro(renderer: &mut AnsiRenderer, action: CopilotAuthAction) -> Result<()> {
    renderer.line(MessageStyle::Info, "Managed auth via GitHub Copilot CLI.")?;
    renderer.line(
        MessageStyle::Info,
        "`gh` is optional fallback only; login/logout require the official `copilot` CLI.",
    )?;
    renderer.line(
        MessageStyle::Info,
        match action {
            CopilotAuthAction::Login => "Waiting for the official Copilot CLI to start the managed login flow.",
            CopilotAuthAction::Logout => "Clearing the managed GitHub Copilot CLI session.",
        },
    )?;
    Ok(())
}

pub(super) fn render_copilot_auth_event(renderer: &mut AnsiRenderer, event: CopilotAuthEvent) -> Result<()> {
    match event {
        CopilotAuthEvent::VerificationCode { url, user_code } => {
            renderer.line(MessageStyle::Info, "Your GitHub device code — copy it before the browser opens:")?;
            let device_code_style = AnsiStyle::new()
                .fg_color(Some(Color::Ansi(AnsiColor::BrightYellow)))
                .effects(Effects::BOLD);
            renderer.line_with_style(device_code_style, &user_code)?;
            notify_attention(true, Some(&format!("GitHub device code: {user_code}")));
            renderer.line(MessageStyle::Info, "Opening browser to:")?;
            renderer.hyperlink_line(MessageStyle::Info, &url)?;
            renderer.line(MessageStyle::Info, "Enter the code above when prompted.")?;
        }
        CopilotAuthEvent::Progress { message } => renderer.line(MessageStyle::Info, &message)?,
        CopilotAuthEvent::Success { account } => {
            if let Some(account) = account.as_deref() {
                renderer.line(MessageStyle::Output, &format!("Account: {account}"))?;
            }
        }
        CopilotAuthEvent::Failure { message } => {
            renderer.line(MessageStyle::Info, &format!("Failure: {message}"))?;
        }
    }

    Ok(())
}
