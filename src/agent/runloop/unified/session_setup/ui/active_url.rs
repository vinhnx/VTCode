//! Link confirmation while a turn runs. The interaction loop cannot show it
//! then, because it is parked until the turn ends.

use std::sync::Arc;

use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{InlineEvent, InlineHandle, TransientEvent, TransientSubmission};

use crate::agent::runloop::unified::state::{CtrlCState, MidTurnDialog};
use crate::agent::runloop::unified::url_guard::{
    UrlGuardDecision, UrlGuardPrompt, open_external_url, url_guard_decision,
};

pub(super) struct BusyUrl {
    state: Arc<CtrlCState>,
    /// A link that a prompt keeps from being asked about yet.
    waiting: Option<String>,
    dialog: Option<(UrlGuardPrompt, MidTurnDialog)>,
    open: fn(&str) -> anyhow::Result<()>,
}

impl BusyUrl {
    pub(super) fn new(state: Arc<CtrlCState>) -> Self {
        Self {
            state,
            waiting: None,
            dialog: None,
            open: open_external_url,
        }
    }

    /// Resolves with a link that could not be asked about yet and now can.
    pub(super) async fn retry(&mut self) -> String {
        if self.waiting.is_some() {
            self.state.mid_turn_surface_released().await;
            if let Some(url) = self.waiting.take() {
                return url;
            }
        }
        std::future::pending().await
    }

    /// Ask about `url`. Returns whether the dialog was opened.
    pub(super) fn ask(&mut self, url: String, renderer: &mut AnsiRenderer, handle: &InlineHandle) -> bool {
        if self.dialog.is_some() {
            return false;
        }
        if !self.state.is_turn_active() {
            // The turn ended first, so the interaction loop is awake again.
            if let Err(error) = handle.defer_event(InlineEvent::OpenUrl(url)) {
                tracing::warn!(%error, "Dropped a link click");
            }
            return false;
        }
        let Some(prompt) = UrlGuardPrompt::parse(url.clone()) else {
            let _ = renderer.line(MessageStyle::Error, "Blocked unsupported external link target.");
            return false;
        };
        let Some(surface) = self.state.open_mid_turn_dialog() else {
            self.waiting = Some(url);
            return false;
        };
        handle.show_transient(prompt.request());
        handle.force_redraw();
        self.dialog = Some((prompt, surface));
        true
    }

    /// Apply the dialog's answer. Returns whether `event` was that answer.
    pub(super) fn answer(&mut self, event: &InlineEvent, handle: &InlineHandle) -> bool {
        if self.dialog.is_none() {
            return false;
        }
        let approved = match event {
            InlineEvent::Transient(TransientEvent::Submitted(submission)) => {
                matches!(submission, TransientSubmission::Selection(selection)
                    if url_guard_decision(selection) == Some(UrlGuardDecision::Approve))
            }
            InlineEvent::Transient(TransientEvent::Cancelled) | InlineEvent::Interrupt => false,
            _ => return false,
        };
        let Some(prompt) = self.close(handle) else { return true };
        if approved {
            let open = self.open;
            let handle = handle.clone();
            // Starting a browser can take a while, and this task also asks
            // about quitting.
            tokio::task::spawn_blocking(move || {
                if let Err(error) = open(prompt.url()) {
                    let _ = AnsiRenderer::with_inline_ui_aside(handle)
                        .line(MessageStyle::Error, &format!("Failed to open link: {error:#}"));
                }
            });
        }
        true
    }

    /// Close the dialog without opening the link.
    pub(super) fn close(&mut self, handle: &InlineHandle) -> Option<UrlGuardPrompt> {
        self.waiting = None;
        let (prompt, surface) = self.dialog.take()?;
        // Close before the surface is released: a waiting prompt opens then.
        handle.close_modal();
        handle.force_redraw();
        drop(surface);
        Some(prompt)
    }
}

#[cfg(test)]
mod tests;
