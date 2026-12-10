//! Permission requests as a list overlay: the same approval surface the
//! unified runtime uses, so the TUI and VT Code Desktop render it natively.
//!
//! Each ACP option kind maps to one approval selection; the agent's own
//! labels are kept. Anything other than a mapped selection (dismissal, an
//! unknown kind, a closed host) rejects the request.

use std::collections::VecDeque;

use agent_client_protocol::v1::schema::{PermissionOptionId, PermissionOptionKind, RequestPermissionRequest};
use vtcode_ui::tui::app::{InlineHandle, InlineListItem, InlineListSelection, ListOverlayRequest, TransientRequest};

use super::super::handler::{
    HostPermissionRequest, permission_detail_lines, permission_option_label, permission_tool_name,
};
use crate::external_acp::permissions::PermissionVerdict;

const OVERLAY_FOOTER_HINT: &str = "Enter to choose, Esc to reject";

/// The approval selection for an option kind. Kinds ACP adds later have no
/// selection, so they are never offered.
#[must_use]
pub(super) fn selection_for_kind(kind: PermissionOptionKind) -> Option<InlineListSelection> {
    match kind {
        PermissionOptionKind::AllowOnce => Some(InlineListSelection::ToolApproval(true)),
        PermissionOptionKind::AllowAlways => Some(InlineListSelection::ToolApprovalSession),
        PermissionOptionKind::RejectOnce => Some(InlineListSelection::ToolApprovalDenyOnce),
        PermissionOptionKind::RejectAlways => Some(InlineListSelection::ToolApproval(false)),
        _ => None,
    }
}

/// The overlay for one request plus the option each selection answers with.
/// The first option of each kind is offered; a duplicate kind would map two
/// rows to one selection, so it is left out. The default row is the first
/// rejection, so a stray Enter never approves.
pub(super) struct PermissionOverlay {
    pub(super) request: ListOverlayRequest,
    choices: Vec<(InlineListSelection, PermissionOptionId)>,
}

impl PermissionOverlay {
    #[must_use]
    pub(super) fn build(agent_label: &str, request: &RequestPermissionRequest) -> Self {
        let mut choices: Vec<(InlineListSelection, PermissionOptionId)> = Vec::new();
        let mut items = Vec::new();
        for option in &request.options {
            let Some(selection) = selection_for_kind(option.kind) else {
                continue;
            };
            if choices.iter().any(|(taken, _)| taken == &selection) {
                continue;
            }
            items.push(InlineListItem::new(permission_option_label(option), Some(selection.clone())));
            choices.push((selection, option.option_id.clone()));
        }
        let selected = choices
            .iter()
            .map(|(selection, _)| selection)
            .find(|selection| !is_allow(selection))
            .cloned();
        let mut lines = vec![format!(
            "{agent_label} requests permission: {}",
            permission_tool_name(request)
        )];
        lines.extend(permission_detail_lines(request));
        Self {
            request: ListOverlayRequest {
                title: format!("{agent_label} permission"),
                lines,
                footer_hint: Some(OVERLAY_FOOTER_HINT.to_string()),
                items,
                selected,
                search: None,
                hotkeys: Vec::new(),
                status: None,
                plan_markdown: None,
            },
            choices,
        }
    }

    /// Whether the user can answer at all; with no offered option the
    /// request is rejected without showing anything.
    #[must_use]
    pub(super) fn has_choices(&self) -> bool {
        !self.choices.is_empty()
    }

    /// The verdict for a submitted selection; anything unmapped rejects.
    #[must_use]
    pub(super) fn verdict(&self, selection: &InlineListSelection) -> PermissionVerdict {
        self.choices
            .iter()
            .find(|(offered, _)| offered == selection)
            .map_or(PermissionVerdict::Denied, |(_, option_id)| PermissionVerdict::Selected(option_id.clone()))
    }
}

fn is_allow(selection: &InlineListSelection) -> bool {
    matches!(selection, InlineListSelection::ToolApproval(true) | InlineListSelection::ToolApprovalSession)
}

/// Permission requests waiting for the user. One overlay is on screen at a
/// time; the rest queue in arrival order. A request whose turn ended (its
/// reply channel closed) is dropped, and its overlay closed if shown.
#[derive(Default)]
pub(super) struct PermissionDesk {
    queue: VecDeque<HostPermissionRequest>,
    active: Option<(HostPermissionRequest, PermissionOverlay)>,
}

impl PermissionDesk {
    /// Queue a request and show it when nothing else is on screen.
    pub(super) fn push(&mut self, request: HostPermissionRequest, handle: &InlineHandle) {
        self.queue.push_back(request);
        self.show_next(handle);
    }

    /// Answer the request on screen with `selection` (`None`: dismissed).
    pub(super) fn answer(&mut self, selection: Option<&InlineListSelection>, handle: &InlineHandle) {
        let Some((request, overlay)) = self.active.take() else {
            return;
        };
        let verdict = selection.map_or(PermissionVerdict::Denied, |selection| overlay.verdict(selection));
        // The asker may have given up (timeout, cancelled turn) already.
        let _ = request.reply.send(verdict);
        handle.close_transient();
        self.show_next(handle);
    }

    /// Resolves when the request on screen no longer has a waiting asker;
    /// pending forever while nothing is shown.
    pub(super) async fn active_abandoned(&mut self) {
        match self.active.as_mut() {
            Some((request, _)) => request.reply.closed().await,
            None => std::future::pending().await,
        }
    }

    /// Close the overlay of a request nobody waits for any more.
    pub(super) fn drop_abandoned(&mut self, handle: &InlineHandle) {
        if self.active.as_ref().is_some_and(|(request, _)| request.reply.is_closed()) {
            self.active = None;
            handle.close_transient();
            self.show_next(handle);
        }
    }

    /// Reject everything still waiting (the session is ending).
    pub(super) fn reject_all(&mut self, handle: &InlineHandle) {
        if self.active.is_some() {
            self.answer(None, handle);
        }
        for request in self.queue.drain(..) {
            let _ = request.reply.send(PermissionVerdict::Denied);
        }
    }

    fn show_next(&mut self, handle: &InlineHandle) {
        while self.active.is_none() {
            let Some(request) = self.queue.pop_front() else {
                return;
            };
            if request.reply.is_closed() {
                continue;
            }
            let overlay = PermissionOverlay::build(request.agent_label, &request.request);
            if !overlay.has_choices() {
                let _ = request.reply.send(PermissionVerdict::Denied);
                continue;
            }
            handle.show_transient(TransientRequest::List(overlay.request.clone()));
            handle.force_redraw();
            self.active = Some((request, overlay));
        }
    }
}
