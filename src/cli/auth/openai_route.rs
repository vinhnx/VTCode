//! OpenAI ChatGPT login routing: official Codex sidecar first, unofficial
//! in-process PKCE login as an explicit fallback.
//!
//! The in-process path reuses the Codex OAuth client identity and calls the
//! undocumented `chatgpt.com/backend-api/codex` endpoint. It stays available
//! only as an opt-in fallback: when the `codex` CLI is installed, login routes
//! through the official sidecar (`provider = "codex"`); otherwise the user must
//! confirm the unofficial path (or pass `--unofficial` when non-interactive).

use super::{
    CODEX_PROVIDER, CodexAppServerClient, CodexLoginAccountResponse, open_browser_or_print_url,
    print_codex_login_summary, print_existing_codex_auth_summary, wait_for_codex_account_login_completion,
};
use anyhow::{Context, Result, anyhow, bail};
use std::path::Path;
use vtcode_config::VTCodeConfig;

/// Shared warning shown before the unofficial ChatGPT subscription login.
pub(crate) const UNOFFICIAL_CHATGPT_WARNING: &str = "Warning: VT Code's built-in ChatGPT subscription login is \
     unofficial. It reuses the Codex OAuth client and calls an undocumented ChatGPT endpoint, so it may stop \
     working or conflict with OpenAI's terms at any time.";

/// Shared recommendation pointing at the supported alternatives.
pub(crate) const OFFICIAL_ALTERNATIVES_HINT: &str = "Recommended: install Codex, then run `vtcode login openai` to \
     sign in through the official Codex sidecar, or use an OpenAI API key (`OPENAI_API_KEY`).";

/// Shown when `codex` is installed but the user asked for the unofficial path.
pub(crate) const CODEX_INSTALLED_HINT: &str = "Codex is installed. Run `vtcode login openai` (without \
     `--unofficial`) to sign in through the official Codex sidecar and switch VT Code to it.";

const NON_INTERACTIVE_REFUSAL: &str = "The unofficial ChatGPT login needs confirmation from an interactive \
     terminal. Install Codex and rerun `vtcode login openai`, use an OpenAI API key (`OPENAI_API_KEY`), or pass \
     `--unofficial` to accept the unofficial login.";

/// How `vtcode login openai` authenticates a ChatGPT subscription.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenAiLoginRoute {
    /// Official Codex app-server sidecar; persists `provider = "codex"`.
    CodexSidecar,
    /// Unofficial in-process PKCE login against the ChatGPT backend.
    UnofficialInProcess,
}

/// Whether the configured Codex sidecar command resolves on `$PATH`.
pub(crate) fn codex_sidecar_installed(vt_cfg: Option<&VTCodeConfig>) -> bool {
    crate::codex_app_server::ensure_codex_sidecar_available(vt_cfg).is_ok()
}

/// Pick the login route. `--unofficial` always forces the in-process path.
pub(crate) fn select_openai_login_route(codex_installed: bool, unofficial: bool) -> OpenAiLoginRoute {
    if codex_installed && !unofficial {
        OpenAiLoginRoute::CodexSidecar
    } else {
        OpenAiLoginRoute::UnofficialInProcess
    }
}

/// Lines explaining the unofficial path, shared by the CLI and the TUI.
pub(crate) fn unofficial_login_notice_lines(codex_installed: bool) -> Vec<&'static str> {
    let mut lines = vec![UNOFFICIAL_CHATGPT_WARNING];
    lines.push(if codex_installed {
        CODEX_INSTALLED_HINT
    } else {
        OFFICIAL_ALTERNATIVES_HINT
    });
    lines
}

/// Outcome of gating the unofficial login before it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnofficialLoginGate {
    Proceed,
    Declined,
}

/// Decide the unofficial-login gate from the flag, terminal mode, and the
/// user's answer. `read_answer` runs only when an interactive prompt is due.
pub(crate) fn gate_unofficial_login<F>(
    unofficial: bool,
    interactive: bool,
    read_answer: F,
) -> Result<UnofficialLoginGate>
where
    F: FnOnce() -> Result<String>,
{
    if unofficial {
        return Ok(UnofficialLoginGate::Proceed);
    }
    if !interactive {
        bail!("{NON_INTERACTIVE_REFUSAL}");
    }
    let answer = read_answer()?;
    Ok(if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        UnofficialLoginGate::Proceed
    } else {
        UnofficialLoginGate::Declined
    })
}

/// Print the warning and confirm the unofficial login on the CLI.
pub(super) fn confirm_unofficial_login_cli(unofficial: bool, codex_installed: bool) -> Result<UnofficialLoginGate> {
    for line in unofficial_login_notice_lines(codex_installed) {
        println!("{line}");
    }
    println!();
    let interactive =
        !vtcode_tui_runtime::ui::terminal::is_piped_input() && !vtcode_tui_runtime::ui::terminal::is_piped_output();
    gate_unofficial_login(unofficial, interactive, || {
        print!("Continue with the unofficial ChatGPT login? [y/N]: ");
        vtcode_tui_runtime::ui::terminal::flush_stdout();
        vtcode_tui_runtime::ui::terminal::read_line().map_err(|err| anyhow!("stdin read failed: {err}"))
    })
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

/// `vtcode login openai` with Codex installed: sign in through the sidecar and
/// make `codex` the saved provider so the session uses the official runtime.
pub(super) async fn login_openai_via_codex_sidecar(vt_cfg: Option<&VTCodeConfig>, workspace: &Path) -> Result<()> {
    println!("Codex is installed; using the official Codex sidecar for ChatGPT login.");
    println!("Pass `--unofficial` to use VT Code's built-in (unofficial) ChatGPT login instead.");
    run_codex_sidecar_login(vt_cfg, false).await?;
    if save_codex_provider(workspace).await? {
        println!("Saved `codex` as the VT Code provider for this workspace.");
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
    fn route_prefers_codex_sidecar_when_installed() {
        assert_eq!(select_openai_login_route(true, false), OpenAiLoginRoute::CodexSidecar);
    }

    #[test]
    fn route_falls_back_to_unofficial_without_codex() {
        assert_eq!(select_openai_login_route(false, false), OpenAiLoginRoute::UnofficialInProcess);
    }

    #[test]
    fn unofficial_flag_overrides_installed_codex() {
        assert_eq!(select_openai_login_route(true, true), OpenAiLoginRoute::UnofficialInProcess);
        assert_eq!(select_openai_login_route(false, true), OpenAiLoginRoute::UnofficialInProcess);
    }

    #[test]
    fn notice_lines_point_to_codex_only_when_installed() {
        let installed = unofficial_login_notice_lines(true);
        let missing = unofficial_login_notice_lines(false);
        assert_eq!(installed, vec![UNOFFICIAL_CHATGPT_WARNING, CODEX_INSTALLED_HINT]);
        assert_eq!(missing, vec![UNOFFICIAL_CHATGPT_WARNING, OFFICIAL_ALTERNATIVES_HINT]);
    }

    #[test]
    fn gate_non_interactive_without_flag_fails_closed() {
        let err = gate_unofficial_login(false, false, || panic!("must not prompt")).expect_err("must refuse");
        assert!(err.to_string().contains("--unofficial"), "{err}");
        assert!(err.to_string().contains("rerun `vtcode login openai`"), "{err}");
    }

    #[test]
    fn gate_flag_skips_prompt_even_when_non_interactive() {
        let gate = gate_unofficial_login(true, false, || panic!("must not prompt")).expect("flag proceeds");
        assert_eq!(gate, UnofficialLoginGate::Proceed);
    }

    #[test]
    fn gate_interactive_requires_explicit_yes() {
        let yes = gate_unofficial_login(false, true, || Ok(" Yes\n".to_string())).expect("prompt");
        let empty = gate_unofficial_login(false, true, || Ok("\n".to_string())).expect("prompt");
        let no = gate_unofficial_login(false, true, || Ok("n".to_string())).expect("prompt");
        assert_eq!(yes, UnofficialLoginGate::Proceed);
        assert_eq!(empty, UnofficialLoginGate::Declined);
        assert_eq!(no, UnofficialLoginGate::Declined);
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

    #[test]
    fn gate_propagates_read_errors() {
        let err = gate_unofficial_login(false, true, || Err(anyhow!("stdin closed"))).expect_err("read error");
        assert!(err.to_string().contains("stdin closed"));
    }
}
