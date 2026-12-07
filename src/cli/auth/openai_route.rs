//! `vtcode login openai`: ChatGPT plan sign-in through the official Codex
//! sidecar.
//!
//! VT Code does not sign in to ChatGPT itself. A ChatGPT plan is used only
//! through the official `codex app-server` sidecar, so this login runs the
//! Codex login and saves `provider = "codex"`. OpenAI API access uses an API
//! key. Sessions stored by older releases' built-in ChatGPT login are only
//! detected (for migration guidance) and deleted on `vtcode logout openai`.

use super::{
    CODEX_PROVIDER, CodexAppServerClient, CodexLoginAccountResponse, open_browser_or_print_url,
    print_codex_login_summary, print_existing_codex_auth_summary, wait_for_codex_account_login_completion,
};
use anyhow::{Context, Result, anyhow};
use std::path::Path;
use vtcode_config::VTCodeConfig;

/// Shown when ChatGPT plan login is requested but `codex` is not available.
pub(crate) const CODEX_REQUIRED_FOR_CHATGPT: &str = "Signing in with a ChatGPT plan uses the official Codex \
     sidecar, and the `codex` CLI was not found. Install Codex, then rerun `vtcode login openai`. To use the \
     OpenAI API instead, set OPENAI_API_KEY or run `vtcode secret add openai`.";

/// Shown inside the TUI, where the sidecar login cannot run inline.
pub(crate) const OPENAI_LOGIN_TUI_HINT: &str = "To use a ChatGPT plan, run `vtcode login openai` in a terminal: \
     it signs in through the official Codex sidecar and switches VT Code to the `codex` provider. To use the \
     OpenAI API, add a key with `/secret` or set OPENAI_API_KEY.";

/// Whether the configured Codex sidecar command resolves on `$PATH`.
pub(crate) fn codex_sidecar_installed(vt_cfg: Option<&VTCodeConfig>) -> bool {
    crate::codex_app_server::ensure_codex_sidecar_available(vt_cfg).is_ok()
}

/// Error for `vtcode login openai` when the Codex sidecar is unavailable.
fn codex_required_error() -> anyhow::Error {
    anyhow!("{CODEX_REQUIRED_FOR_CHATGPT} {}", crate::codex_app_server::codex_sidecar_requirement_note())
}

/// Run the official Codex sidecar ChatGPT login (`vtcode login codex`).
pub(super) async fn run_codex_sidecar_login(vt_cfg: Option<&VTCodeConfig>, device_code: bool) -> Result<()> {
    let client = CodexAppServerClient::connect(vt_cfg).await?;
    let status = client.account_read().await?;
    if status.account.is_some() {
        print_existing_codex_auth_summary(&status);
        return Ok(());
    }
    if !status.requires_openai_auth {
        println!("Codex does not currently require OpenAI authentication for this setup.");
        return Ok(());
    }

    let response = if device_code {
        client.account_login_chatgpt_device_code().await?
    } else {
        client.account_login_chatgpt().await?
    };
    let login_id = match response {
        CodexLoginAccountResponse::ChatGpt { auth_url, login_id } => {
            println!("Starting Codex ChatGPT authentication...");
            open_browser_or_print_url(&auth_url)?;
            login_id
        }
        CodexLoginAccountResponse::ChatGptDeviceCode { verification_url, user_code, login_id } => {
            println!("Starting Codex ChatGPT device-code authentication...");
            println!("Enter this code after signing in:");
            println!("{user_code}");
            vtcode_commons::ansi_codes::notify_attention(true, Some(&format!("Codex device code: {user_code}")));
            open_browser_or_print_url(&verification_url)?;
            login_id
        }
        CodexLoginAccountResponse::ApiKey => {
            println!("Codex is configured with API key authentication.");
            return Ok(());
        }
        CodexLoginAccountResponse::ChatGptAuthTokens => {
            return Err(anyhow!(
                "Codex requested externally managed ChatGPT tokens; `vtcode login codex` supports only Codex-managed ChatGPT login flows"
            ));
        }
    };
    let mut events = client.subscribe();
    let completion = wait_for_codex_account_login_completion(&mut events, Some(&login_id)).await?;
    if !completion.success {
        return Err(anyhow!(completion.error.unwrap_or_else(|| "Codex ChatGPT login failed".to_string())));
    }
    let updated = client.account_read().await?;
    print_codex_login_summary(&updated);
    Ok(())
}

/// `vtcode login openai`: sign in through the Codex sidecar and make `codex`
/// the saved provider so the session uses the official runtime.
pub(super) async fn login_openai_via_codex_sidecar(vt_cfg: Option<&VTCodeConfig>, workspace: &Path) -> Result<()> {
    if !codex_sidecar_installed(vt_cfg) {
        return Err(codex_required_error());
    }
    println!("Signing in with your ChatGPT plan through the official Codex sidecar.");
    run_codex_sidecar_login(vt_cfg, false).await?;
    if save_codex_provider(workspace).await? {
        println!("Saved `codex` as the VT Code provider for this workspace.");
    }
    if vtcode_auth::legacy_openai_chatgpt_session_present() {
        println!(
            "A ChatGPT session from an older VT Code release is still stored; run `vtcode logout openai` to delete it."
        );
    }
    Ok(())
}

/// `vtcode logout openai`: delete the ChatGPT session an older release stored.
/// API keys are untouched; they are managed with `vtcode secret`.
///
/// Cleanup always runs: the presence probe treats unreadable entries (for
/// example an undecryptable file) as absent, and those must still be deleted.
pub(super) fn logout_openai_legacy_session() -> Result<()> {
    let was_present = vtcode_auth::legacy_openai_chatgpt_session_present();
    vtcode_auth::clear_legacy_openai_chatgpt_session()?;
    if was_present {
        println!("Removed the ChatGPT session stored by an older VT Code release.");
    } else {
        println!("No stored ChatGPT session to remove. OpenAI API keys are managed with `vtcode secret`.");
    }
    Ok(())
}

/// Switch the workspace's saved provider to `codex`, touching nothing else.
///
/// Edits the on-disk workspace config rather than the runtime config, so CLI
/// overrides are not persisted and unrelated settings (such as the OpenAI
/// service tier) survive a later switch back. Returns whether it changed.
async fn save_codex_provider(workspace: &Path) -> Result<bool> {
    let Some(model) = write_codex_provider(workspace)? else {
        return Ok(false);
    };
    if let Err(err) = vtcode_core::update_model_preference(CODEX_PROVIDER, &model).await {
        tracing::warn!(error = %err, "failed to record codex model preference");
    }
    Ok(true)
}

/// Persist `provider = "codex"` in the workspace config. Returns the saved
/// default model when the provider changed, `None` when it was already codex.
fn write_codex_provider(workspace: &Path) -> Result<Option<String>> {
    let mut manager = crate::main_helpers::load_workspace_config(workspace)?;
    let mut config = manager.config().clone();
    if config.agent.provider.eq_ignore_ascii_case(CODEX_PROVIDER) {
        return Ok(None);
    }
    config.agent.provider = CODEX_PROVIDER.to_string();
    manager
        .save_config(&config)
        .with_context(|| format!("Failed to save `codex` as the provider in '{}'", workspace.display()))?;
    Ok(Some(config.agent.default_model))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_required_message_names_both_supported_paths() {
        let message = codex_required_error().to_string();
        assert!(message.contains("rerun `vtcode login openai`"), "{message}");
        assert!(message.contains("OPENAI_API_KEY"), "{message}");
        assert!(!message.contains("--unofficial"), "{message}");
    }

    #[test]
    fn write_codex_provider_switches_only_the_provider() {
        let workspace = tempfile::TempDir::new().expect("tempdir");
        std::fs::write(
            workspace.path().join("vtcode.toml"),
            "[agent]\nprovider = \"openai\"\ndefault_model = \"gpt-5\"\n\n[provider.openai]\nservice_tier = \"priority\"\n",
        )
        .expect("write config");

        let changed = write_codex_provider(workspace.path()).expect("write succeeds");
        assert_eq!(changed.as_deref(), Some("gpt-5"));

        let saved = crate::main_helpers::load_workspace_config(workspace.path()).expect("reload");
        assert_eq!(saved.config().agent.provider, CODEX_PROVIDER);
        assert_eq!(saved.config().agent.default_model, "gpt-5");
        assert!(saved.config().provider.openai.service_tier.is_some(), "service tier must survive");

        assert_eq!(write_codex_provider(workspace.path()).expect("second write"), None);
    }
}
