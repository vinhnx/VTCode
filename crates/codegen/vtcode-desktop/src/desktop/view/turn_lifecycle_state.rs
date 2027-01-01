//! Turn lifecycle state: the active and last-finished turn ids, the running
//! turn's start instant, per-turn undo flights, and the cancel handshake.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;
use crate::desktop::transcript::LiveTurn;

/// Retained per-view state owned by `DesktopView` as `turn_lifecycle`; field
/// doc comments carry the invariants. `running` stays on the root view: every
/// writer that clears it must also drain or drop the armed running switch.
#[derive(Default)]
pub(crate) struct TurnLifecycleState {
    /// Turn the backend is running; events for any other turn are dropped.
    pub(super) active_turn_id: Option<String>,
    /// Id the running turn is recorded under, from its start event. The only
    /// identity of a turn the agent started on its own, which the service
    /// gives no id.
    pub(super) recorded_turn_id: Option<String>,
    /// Monotonic start of the running turn for the completion footer's
    /// elapsed stamp; set on `TurnStarted`, consumed on `TurnCompleted`.
    pub(super) active_turn_started_at: Option<Instant>,
    /// Last turn that reached a terminal event, so its late events and a
    /// duplicate submit acceptance are ignored while the next turn starts.
    pub(super) finished_turn_id: Option<String>,
    /// Per-turn file-change undo flight state, keyed by canonical turn id.
    /// Absent means idle; cleared on session switch (see `turn_undo`).
    pub(super) turn_undos: HashMap<String, turn_undo::TurnUndoState>,
    /// Last turn that stopped without completing and the transcript notice
    /// that says so. A second terminal event of that turn updates the notice.
    /// The service gives a turn it continued by itself no id, so the start of
    /// the next turn clears this.
    pub(super) stop_notice: Option<(Option<String>, String)>,
    /// The user asked to stop the running turn; kept until the turn ends
    /// so a send that could not be addressed yet is retried on later events.
    pub(super) cancel_requested: bool,
    /// A `turn/cancel` went out for the current request. A second press
    /// while this is set escalates to a forced cancel.
    pub(super) cancel_request_sent: bool,
    /// Turn id named by the last `turn/cancel` send, so a late error cannot
    /// reconcile a newer turn that started since. Overwritten on every send;
    /// self-invalidating as `active_turn_id` moves on.
    pub(super) cancel_sent_turn_id: Option<String>,
    /// Retained 1s shimmer-timer loop. Dropping a GPUI `Task` cancels it, so
    /// a missing retention would freeze the elapsed suffix exactly like the
    /// goal bar freezes without its tick task.
    pub(super) shimmer_tick_task: Option<Task<()>>,
}

impl TurnLifecycleState {
    /// The turn that runs now; the empty identity when none does.
    pub(super) fn live_turn(&self) -> LiveTurn {
        LiveTurn::new(self.active_turn_id.as_deref(), self.recorded_turn_id.as_deref())
    }
}
