use anyhow::Result;
use crossterm::style::Stylize;
use std::env;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use super::{Session, SlashCommandControl};
use crate::agent::runloop::slash_commands::UpdateAction;
use crate::updater::{InlineUpdateOutcome, Updater, execute_inline_update, run_inline_update_prompt};

fn control_for_update_outcome(outcome: InlineUpdateOutcome) -> SlashCommandControl {
    match outcome {
        InlineUpdateOutcome::Continue => SlashCommandControl::Continue,
        InlineUpdateOutcome::RestartRequested => {
            SlashCommandControl::BreakWithReason(vtcode_core::hooks::SessionEndReason::Completed)
        }
    }
}

pub(crate) async fn handle_update(s: &mut Session<'_>, action: UpdateAction) -> Result<SlashCommandControl> {
    let current_version = env!("CARGO_PKG_VERSION");
    let mut updater = Updater::new(current_version)?;

    s.renderer
        .line(MessageStyle::Info, &format!("Checking for updates (current: v{current_version})..."))?;

    match updater.check_for_updates().await {
        Ok(Some(update)) => {
            s.renderer
                .line(MessageStyle::Info, &format!("New version available: v{}", update.version))?;

            if !update.release_notes.trim().is_empty() {
                s.renderer.line(MessageStyle::Info, "Release notes:")?;
                for line in update.release_notes.lines().take(8) {
                    s.renderer.line(MessageStyle::Output, line)?;
                }
            }

            if action == UpdateAction::Check {
                s.renderer
                    .line(MessageStyle::Info, &format!("Run {} to apply this release.", "/update install".green()))?;
                return Ok(SlashCommandControl::Continue);
            }

            // The install prompt is a modal: without inline UI it would wedge the
            // turn until cancel, and replacing the serving binary mid-session
            // is not something a headless turn should do unprompted.
            if !s.renderer.supports_inline_ui() {
                s.renderer
                    .line(MessageStyle::Info, "Run `vtcode update install` in a terminal to apply this release.")?;
                return Ok(SlashCommandControl::Continue);
            }

            let notice = updater.notice_for_version(update.version.clone());
            run_inline_update_prompt(
                &mut s.renderer,
                &s.handle,
                &mut s.session,
                &s.ctrl_c_state,
                &s.ctrl_c_notify,
                s.config.workspace.as_path(),
                &notice,
            )
            .await
            .map(control_for_update_outcome)
        }
        Ok(None) => {
            s.renderer.line(MessageStyle::Info, "Already on the latest version.")?;
            // Clear any stale "Update" highlight from the header so the UI
            // does not appear stuck on "Checking for updates...".
            s.header_context.highlights.retain(|h| h.title != "Update");
            s.handle.set_header_context(s.header_context.clone());

            if action == UpdateAction::Reinstall {
                s.renderer
                    .line(MessageStyle::Info, "Force reinstall requested; running the current install command.")?;
                let notice = updater.notice_for_version(updater.current_version().clone());
                execute_inline_update(&mut s.renderer, &s.handle, s.config.workspace.as_path(), &notice)
                    .await
                    .map(control_for_update_outcome)
            } else {
                Ok(SlashCommandControl::Continue)
            }
        }
        Err(err) => {
            s.renderer
                .line(MessageStyle::Error, &format!("Failed to check updates: {err}"))?;
            s.header_context.highlights.retain(|h| h.title != "Update");
            s.handle.set_header_context(s.header_context.clone());
            Ok(SlashCommandControl::Continue)
        }
    }
}
