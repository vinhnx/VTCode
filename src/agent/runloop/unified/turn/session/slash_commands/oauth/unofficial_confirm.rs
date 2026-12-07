//! Confirmation gate for the unofficial in-process ChatGPT login in `/login`.

use crate::agent::runloop::ui_list;
use crate::agent::runloop::ui_list::Tone;
use crate::cli::auth::openai_route::{codex_sidecar_installed, unofficial_login_notice_lines};
use anyhow::Result;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::InlineListSelection;

use super::super::{SlashCommandContext, ui};

const UNOFFICIAL_LOGIN_CONTINUE_ACTION: &str = "oauth-openai-unofficial:continue";
const UNOFFICIAL_LOGIN_CANCEL_ACTION: &str = "oauth-openai-unofficial:cancel";

/// Warn about the unofficial ChatGPT login and require an explicit choice.
///
/// Cancel is preselected so Enter and Escape both keep the user off the
/// unofficial path. Without selection UI this fails closed.
pub(super) async fn confirm_unofficial_openai_login(ctx: &mut SlashCommandContext<'_>) -> Result<bool> {
    let codex_installed = codex_sidecar_installed(ctx.vt_cfg.as_ref());
    let notice: Vec<String> = unofficial_login_notice_lines(codex_installed)
        .into_iter()
        .map(str::to_string)
        .collect();

    if !ui::ensure_selection_ui_available(ctx, "confirm the unofficial ChatGPT login")? {
        for line in &notice {
            ctx.renderer.line(MessageStyle::Info, line)?;
        }
        ctx.renderer
            .line(MessageStyle::Info, "Run `vtcode login openai --unofficial` in a terminal to continue anyway.")?;
        return Ok(false);
    }

    ctx.handle.show_list_modal(
        "Unofficial ChatGPT login".to_string(),
        notice,
        vec![
            ui_list::action(
                "Continue with unofficial login",
                "Use VT Code's built-in ChatGPT subscription login".to_string(),
                Some("Unofficial".to_string()),
                Tone::Warning,
                Some(InlineListSelection::ConfigAction(UNOFFICIAL_LOGIN_CONTINUE_ACTION.to_string())),
            )
            .with_search_value("continue unofficial".to_string()),
            ui_list::action(
                "Cancel",
                if codex_installed {
                    "Run `vtcode login openai` in a terminal to switch to the Codex sidecar".to_string()
                } else {
                    "Install Codex or use an OpenAI API key instead".to_string()
                },
                None,
                Tone::Neutral,
                Some(InlineListSelection::ConfigAction(UNOFFICIAL_LOGIN_CANCEL_ACTION.to_string())),
            )
            .with_search_value("cancel".to_string()),
        ],
        Some(InlineListSelection::ConfigAction(UNOFFICIAL_LOGIN_CANCEL_ACTION.to_string())),
        None,
    );
    let Some(selection) = ui::wait_for_list_modal_selection(ctx).await else {
        return Ok(false);
    };
    Ok(matches!(selection, InlineListSelection::ConfigAction(action) if action == UNOFFICIAL_LOGIN_CONTINUE_ACTION))
}
