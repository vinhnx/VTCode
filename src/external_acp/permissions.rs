//! Fail-closed resolution of agent `session/request_permission` requests.
//!
//! One predicate turns whatever the user interface produced into the outcome
//! sent back to the agent. Anything other than an explicit choice of an
//! offered option (no terminal, timeout, EOF, unknown option id) resolves to a
//! one-time rejection, or to `cancelled` when the agent offered none: VT Code
//! never invents an allow and never answers with a persistent "always" rule
//! the user did not pick.

use std::sync::Mutex;

use agent_client_protocol::v1::schema::{
    PermissionOption, PermissionOptionId, PermissionOptionKind, RequestPermissionOutcome, SelectedPermissionOutcome,
};
use tokio_util::sync::CancellationToken;
use vtcode_core::exec::events::PermissionDecision;

/// What the permission prompt produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PermissionVerdict {
    /// The user picked this option id.
    Selected(PermissionOptionId),
    /// No usable answer: non-interactive session, timeout, prompt failure.
    Denied,
    /// The turn was cancelled while the request was pending.
    TurnCancelled,
}

/// Outcome to send to the agent plus the decision to record in `ThreadEvent`s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedPermission {
    pub(crate) outcome: RequestPermissionOutcome,
    pub(crate) decision: PermissionDecision,
}

/// Resolve a verdict against the options the agent offered.
#[must_use]
pub(crate) fn resolve_permission(options: &[PermissionOption], verdict: &PermissionVerdict) -> ResolvedPermission {
    if let PermissionVerdict::Selected(option_id) = verdict
        && let Some(option) = options.iter().find(|option| &option.option_id == option_id)
    {
        let decision = match option.kind {
            PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways => PermissionDecision::Allow,
            // `PermissionOptionKind` is non-exhaustive: treat any future kind
            // as a denial so an unknown option can never read as approval.
            _ => PermissionDecision::Deny,
        };
        return ResolvedPermission {
            outcome: selected(option.option_id.clone()),
            decision,
        };
    }
    if matches!(verdict, PermissionVerdict::TurnCancelled) {
        return cancelled();
    }
    match options.iter().find(|option| option.kind == PermissionOptionKind::RejectOnce) {
        Some(reject) => ResolvedPermission {
            outcome: selected(reject.option_id.clone()),
            decision: PermissionDecision::Deny,
        },
        None => cancelled(),
    }
}

fn selected(option_id: PermissionOptionId) -> RequestPermissionOutcome {
    RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(option_id))
}

fn cancelled() -> ResolvedPermission {
    ResolvedPermission {
        outcome: RequestPermissionOutcome::Cancelled,
        decision: PermissionDecision::Cancelled,
    }
}

/// Per-turn cancellation shared by every pending permission request.
///
/// ACP requires that cancelling a turn answers all pending permission requests
/// with `cancelled`. Each request races its prompt against the current turn's
/// token; [`Self::cancel_turn`] trips it and [`Self::begin_turn`] installs a
/// fresh one so a cancelled turn never poisons the next.
#[derive(Debug, Default)]
pub(crate) struct PermissionGate {
    turn: Mutex<CancellationToken>,
}

impl PermissionGate {
    /// Start a new turn: requests from now on wait on a fresh token.
    pub(crate) fn begin_turn(&self) {
        *self.lock() = CancellationToken::new();
    }

    /// Cancel the current turn, resolving every pending request as cancelled.
    pub(crate) fn cancel_turn(&self) {
        self.lock().cancel();
    }

    /// Token for a request that arrives now.
    #[must_use]
    pub(crate) fn current(&self) -> CancellationToken {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CancellationToken> {
        self.turn.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests;
