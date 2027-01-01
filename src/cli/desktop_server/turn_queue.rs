//! Turn lifecycle: submit, queue, drain, and take-latest.
//!
//! Busy-time submissions queue behind the running turn and drain FIFO one
//! entry per turn on terminal events through the same queue core as the TUI
//! (`vtcode_ui::tui::queue::{push_capped, pop_next_submission}`).

use super::*;
use crate::agent::runloop::unified::stop_requests;
use vtcode_ui::tui::app::SubmittedInput;
use vtcode_ui::tui::queue::{MAX_QUEUED_INPUTS, pop_next_submission, push_capped};

/// How a turn submission behaves when another turn is already running.
#[derive(Debug, Clone, Copy)]
pub(super) enum EnqueueMode {
    /// Reject a busy session. WebMCP turns carry a runtime turn id the
    /// browser tracks, so they cannot wait in the queue.
    Immediate,
    /// Queue behind the running turn. `batchable` is retained for wire
    /// compatibility only; every queued submission drains as its own turn.
    Queueable {
        /// Legacy Ctrl+Enter-style marker ignored by the FIFO drain.
        batchable: bool,
    },
}

impl EnqueueMode {
    fn queueable(self) -> bool {
        matches!(self, Self::Queueable { .. })
    }
}

/// Busy/idle decision made under the state lock. Its notifications are published
/// under the same lock, so they precede anything the submission causes.
enum EnqueuePlan {
    Immediate {
        turn_id: String,
    },
    Queued {
        status: protocol::TurnQueueStatus,
        dropped: usize,
        entry_id: String,
    },
}

/// A queued entry popped for dispatch, with its recorded turn id and the live
/// runtime input it must cross.
pub(super) struct DrainedTurn {
    pub(super) turn_id: String,
    pub(super) batch: QueuedInput,
    pub(super) input: mpsc::UnboundedSender<InlineEvent>,
}

impl ServerState {
    /// Snapshot the authoritative queue state for `turn/queue-status`.
    pub(super) fn queue_status(&self, session_id: &str) -> protocol::TurnQueueStatus {
        let bounded = self.queue.iter().take(protocol::MAX_QUEUE_STATUS_PREVIEWS);
        protocol::TurnQueueStatus {
            session_id: session_id.to_string(),
            queue_depth: self.queue.len(),
            previews: bounded
                .clone()
                .map(|queued| protocol::queue_preview_label(&queued.input.text))
                .collect(),
            entry_ids: bounded.clone().map(|queued| queued.entry_id()).collect(),
            queued_for_secs: bounded.map(|queued| queued.wait_secs()).collect(),
            dropped_total: self.queue_dropped_total,
            dispatched_entry_ids: Some(Vec::new()),
            discarded_entry_ids: Vec::new(),
            paused: self.queue_is_paused(),
        }
    }

    pub(super) fn queue_is_paused(&self) -> bool {
        self.queue_paused && !self.queue.is_empty()
    }

    /// Take the active turn exactly once: clears the cancel request and
    /// resolves the turn's interactions. Whoever takes `Some` owns the single
    /// terminal emission for the turn — the pump terminal path, pump exit, and
    /// cancel escalation race through here.
    pub(super) fn take_active_turn(&mut self, session_id: &str) -> Option<String> {
        let turn_id = self.active_turn_id.take()?;
        self.cancel_requested_turn = None;
        self.interaction_registry.finish_turn(session_id, &turn_id);
        self.browser_calls.clear();
        self.pending_interactions
            .retain(|_, interaction| interaction.session_id != session_id || interaction.turn_id != turn_id);
        Some(turn_id)
    }

    /// Pop the next queued entry for dispatch after a terminal event,
    /// recording its fresh turn id. Returns the dispatch or `None` when there
    /// is nothing to dispatch or the session is busy again. Callers send
    /// `Submit` after releasing the lock.
    pub(super) fn pop_next_queued_turn(&mut self) -> Option<DrainedTurn> {
        let input = self
            .runtime
            .as_ref()
            .filter(|runtime| !runtime.input.is_closed())
            .map(|runtime| runtime.input.clone())?;
        if self.session_transitioning
            || self.active_turn_id.is_some()
            || self.queued_steer_entry_id.is_some()
            || self.queue_is_paused()
        {
            return None;
        }
        let batch = pop_next_submission(&mut self.queue, &mut false)?;
        let turn_id = uuid::Uuid::new_v4().to_string();
        self.cancel_requested_turn = None;
        self.active_turn_id = Some(turn_id.clone());
        Some(DrainedTurn { turn_id, batch, input })
    }
}

pub(super) async fn enqueue_turn(
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
    session_id: &str,
    prompt: String,
    attachment_parts: Vec<ContentPart>,
    mode: EnqueueMode,
) -> Result<protocol::TurnAccepted> {
    if prompt.trim().is_empty() {
        bail!("prompt must not be empty");
    }
    let turn_id = uuid::Uuid::new_v4().to_string();
    let mut submission = SubmittedInput::new(prompt, attachment_parts);
    if matches!(mode, EnqueueMode::Queueable { batchable: true }) {
        // Preserve the legacy marker on the submission for wire
        // compatibility; the drain ignores it and dispatches one per turn.
        submission = submission.batchable();
    }
    // The busy/idle decision and its mutation share one lock acquisition so a
    // concurrent submit cannot slip an immediate turn ahead of a queued one.
    let plan = {
        let mut state = state.lock().await;
        if state.session_transitioning {
            bail!("a session change is in progress");
        }
        if state.session_id.as_deref() != Some(session_id) {
            bail!("session is not selected");
        }
        // A slash command leaves a paused queue paused, as in the TUI.
        let keeps_pause = submission.text.trim_start().starts_with('/') && state.queue_is_paused();
        // A turn just ended and the queue driver has not taken the next prompt
        // yet. That prompt owns the next turn.
        let next_is_queued = !state.queue.is_empty() && !state.queue_is_paused();
        if state.active_turn_id.is_none()
            && state.queued_steer_entry_id.is_none()
            && (mode.queueable() || !next_is_queued)
        {
            if !state.pending_interactions.is_empty() {
                if state.pending_interactions.values().all(|interaction| {
                    interaction.session_id == session_id && interaction.turn_id == protocol::SESSION_START_TURN_ID
                }) {
                    return Err(StartupInteractionPending.into());
                }
                bail!("resolve the pending CLI interaction before submitting a turn");
            }
            let runtime = state
                .runtime
                .as_ref()
                .ok_or_else(|| anyhow!("selected session is not running"))?;
            if runtime.input.is_closed() {
                bail!("selected session runtime has stopped; reload the session to continue");
            }
            let input = runtime.input.clone();
            // Clear the previous turn's handled stop before exposing the new
            // turn to cancellation, and preserve Submit/Cancel ordering.
            stop_requests::reset_handled_stop(&runtime.stop);
            if mode.queueable() && !state.queue.is_empty() && !keeps_pause {
                // A fresh prompt joins the back and the oldest prompt runs
                // first. It also resumes a paused queue (same rule as the TUI's
                // `InlineEvent::Submit` handling). The oldest prompt leaves
                // first, so a full queue has room for the fresh one.
                let next = pop_next_submission(&mut state.queue, &mut false)
                    .ok_or_else(|| anyhow!("the queue has no prompt to run"))?;
                let next_entry_id = next.entry_id();
                if input.send(InlineEvent::Submit(next.input.clone())).is_err() {
                    state.queue.push_front(next);
                    bail!("selected session runtime has stopped; reload the session to continue");
                }
                let queued = QueuedInput::new(submission, None);
                let entry_id = queued.entry_id();
                state.queue.push_back(queued);
                state.queue_paused = false;
                state.cancel_requested_turn = None;
                state.active_turn_id = Some(turn_id.clone());
                let mut status = state.queue_status(session_id);
                status.dispatched_entry_ids = Some(vec![next_entry_id]);
                publish_running_status_sync(notifications, session_id, &turn_id);
                publish_queue_status_sync(notifications, &status);
                EnqueuePlan::Queued { status, dropped: 0, entry_id }
            } else {
                input.send(InlineEvent::Submit(submission)).map_err(|_error| {
                    anyhow!("selected session runtime has stopped; reload the session to continue")
                })?;
                state.cancel_requested_turn = None;
                state.active_turn_id = Some(turn_id.clone());
                publish_running_status_sync(notifications, session_id, &turn_id);
                EnqueuePlan::Immediate { turn_id }
            }
        } else if mode.queueable() {
            // A turn is running: queue behind it with CLI FIFO semantics
            // instead of rejecting. Pending interactions do not block
            // queueing; the prompt dispatches once the turn ends (CLI parity:
            // the TUI queues regardless of overlays).
            let runtime = state.runtime.as_ref().filter(|runtime| !runtime.input.is_closed());
            if runtime.is_none() {
                bail!("selected session runtime has stopped; reload the session to continue");
            }
            if state.queue.len() >= MAX_QUEUED_INPUTS && state.queued_steer_entry_id.is_some() {
                bail!("the queue is full while a steering request is pending");
            }
            // The shared queue core mints the entry id at construction, so
            // the id returned here is the id every later status snapshot
            // and discard request addresses.
            let queued = QueuedInput::new(submission, None);
            let entry_id = queued.entry_id();
            let discarded_entry_ids = state
                .queue
                .iter()
                .take(state.queue.len().saturating_add(1).saturating_sub(MAX_QUEUED_INPUTS))
                .map(QueuedInput::entry_id)
                .collect();
            let dropped = push_capped(&mut state.queue, queued);
            state.queue_dropped_total += dropped;
            // A prompt sent after the stop is a fresh submission: it resumes.
            state.queue_paused = keeps_pause;
            let mut status = state.queue_status(session_id);
            status.discarded_entry_ids = discarded_entry_ids;
            publish_queue_status_sync(notifications, &status);
            EnqueuePlan::Queued { status, dropped, entry_id }
        } else {
            bail!("another turn is already running");
        }
    };
    match plan {
        EnqueuePlan::Queued { status, dropped, entry_id } => Ok(protocol::TurnAccepted {
            session_id: session_id.to_string(),
            // A queued prompt owns no turn yet; the dispatch turn id is
            // minted when its entry leaves the queue. Clients branch on
            // `queued` before reading `turn_id`.
            turn_id: String::new(),
            queued: true,
            queue_depth: status.queue_depth,
            dropped,
            entry_id: Some(entry_id),
            discarded_entry_ids: status.discarded_entry_ids,
        }),
        EnqueuePlan::Immediate { turn_id } => Ok(protocol::TurnAccepted {
            session_id: session_id.to_string(),
            turn_id,
            queued: false,
            queue_depth: 0,
            dropped: 0,
            entry_id: None,
            discarded_entry_ids: Vec::new(),
        }),
    }
}

/// Publish a running turn without awaiting. The prompt has already crossed the
/// runtime boundary, so status is advisory: waiting for this queue here can
/// deadlock the request loop, and reporting failure after delivery could cause
/// a client to submit the same prompt twice.
fn publish_running_status_sync(notifications: &mpsc::Sender<OutboundNotification>, session_id: &str, turn_id: &str) {
    if let Err(error) = notifications.try_send(OutboundNotification::Value(protocol::Notification {
        jsonrpc: "2.0".to_string(),
        method: protocol::method::TURN_STATUS.to_string(),
        params: json!({ "sessionId": session_id, "turnId": turn_id, "status": "running" }),
    })) {
        tracing::warn!(target: "vtcode.desktop", %error, "could not publish turn status");
    }
}

/// Resume a queue paused by a stop. The persistent FIFO driver dispatches the
/// next entry once the turn slot is free, so a turn that is still winding down
/// keeps its slot.
pub(super) async fn resume_queue(context: &ServiceContext, params: protocol::SessionIdParams) -> Result<Value> {
    let status = {
        let mut state = context.state.lock().await;
        if state.session_id.as_deref() != Some(params.session_id.as_str()) {
            bail!("session is not selected");
        }
        state.queue_paused = false;
        state.queue_status(&params.session_id)
    };
    publish_queue_status_sync(&context.notifications, &status);
    context.turn_finished.notify_waiters();
    Ok(serde_json::to_value(status)?)
}

/// Publish a queue snapshot without awaiting: the request loop must never
/// block on the bounded notification queue (see `enqueue_turn`).
pub(super) fn publish_queue_status_sync(
    notifications: &mpsc::Sender<OutboundNotification>,
    status: &protocol::TurnQueueStatus,
) {
    let params = serde_json::to_value(status).unwrap_or(Value::Null);
    debug_assert!(params.is_object(), "queue status must serialize to an object");
    if let Err(error) = notifications.try_send(OutboundNotification::Value(protocol::Notification {
        jsonrpc: "2.0".to_string(),
        method: protocol::method::TURN_QUEUE_STATUS.to_string(),
        params,
    })) {
        tracing::warn!(target: "vtcode.desktop", %error, "could not publish turn queue status");
    }
}

/// Persistent FIFO driver for a runtime's queued turns.
///
/// One task owns queue advancement for the lifetime of the runtime. It wakes
/// on every `turn_finished` notification and drains as many queued turns as
/// the idle turn slot allows. It must never exit on an empty queue: a queued
/// prompt can be restored to the front after a failed handoff, or stranded by
/// a session transition that has since completed, and losing the watcher would
/// leave those prompts displayed but never executed.
pub(super) fn spawn_resume_queue(
    session_id: String,
    generation: uuid::Uuid,
    stop: StopHandleSlot,
    input: mpsc::UnboundedSender<InlineEvent>,
    state: std::sync::Arc<Mutex<ServerState>>,
    notifications: mpsc::Sender<OutboundNotification>,
    turn_finished: std::sync::Arc<Notify>,
) {
    tokio::spawn(async move {
        tokio::select! {
            _ = stop_requests::wait_for_host_turns_ready(&stop) => {}
            _ = input.closed() => return,
        }
        loop {
            // Register before draining so a terminal event fired mid-drain is
            // never lost between the state check and the select below.
            let notified = turn_finished.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            loop {
                let drained = {
                    let mut state = state.lock().await;
                    if state.session_id.as_deref() != Some(session_id.as_str())
                        || state.runtime_generation != Some(generation)
                    {
                        return;
                    }
                    if state.session_transitioning
                        || state.active_turn_id.is_some()
                        || state.queued_steer_entry_id.is_some()
                        || !state.pending_interactions.is_empty()
                    {
                        break;
                    }
                    state.pop_next_queued_turn()
                };
                let Some(drained) = drained else {
                    break;
                };
                if let Err(error) =
                    dispatch_drained_turn(&state, &notifications, &turn_finished, &session_id, drained).await
                {
                    tracing::warn!(target: "vtcode.desktop", %error, "failed to resume queued turn");
                    // The queued entry was restored to the front. Wait for the next
                    // wake rather than spinning against a closed runtime.
                    break;
                }
            }

            tokio::select! {
                _ = &mut notified => {}
                _ = input.closed() => return,
            }
        }
    });
}

/// Submit the queued entry drained after a terminal event. The turn id is
/// already recorded under the state lock; this only crosses the runtime
/// boundary and publishes the new turn plus the updated queue state. On
/// delivery failure the entry is restored at the front so no queued prompt is
/// lost.
pub(super) async fn dispatch_drained_turn(
    state: &Mutex<ServerState>,
    notifications: &mpsc::Sender<OutboundNotification>,
    turn_finished: &Notify,
    session_id: &str,
    DrainedTurn { turn_id, batch, input }: DrainedTurn,
) -> Result<()> {
    // Room for both notifications first. They are published under the turn
    // lock, before a prompt that starts no turn can settle, so the client
    // always sees the prompt leave the queue before it sees it end. `None`
    // means the client disconnected; it reconciles on reconnect.
    let room = notifications.reserve_many(2).await.ok();
    // Recheck ownership and deliver while holding the turn lock. A session
    // transition may have started while the terminal notification was queued.
    let mut guard = state.lock().await;
    let current = guard.session_id.as_deref() == Some(session_id)
        && !guard.session_transitioning
        && guard.active_turn_id.as_deref() == Some(turn_id.as_str())
        && guard.runtime.as_ref().is_some_and(|runtime| runtime.input.same_channel(&input));
    if !current || input.send(InlineEvent::Submit(batch.input.clone())).is_err() {
        if guard.active_turn_id.as_deref() == Some(turn_id.as_str()) {
            guard.active_turn_id = None;
            guard.cancel_requested_turn = None;
        }
        // Restore unless the session moved on: teardown intentionally drops
        // ephemeral queue state with the session, but a changed turn slot
        // (e.g. a duplicate terminal event cleared it) must not lose the
        // prompt. The entry left from the front; restoring it there preserves
        // order. A concurrent refill can temporarily exceed the soft cap;
        // the next accept trims from the front with exact accounting.
        if guard.session_id.as_deref() == Some(session_id) {
            guard.queue.push_front(batch);
            let status = guard.queue_status(session_id);
            drop(guard);
            drop(room);
            publish_queue_status_sync(notifications, &status);
        }
        turn_finished.notify_waiters();
        bail!("selected session runtime has stopped; reload the session to continue");
    }
    let generation = guard.runtime_generation;
    let mut status = guard.queue_status(session_id);
    status.dispatched_entry_ids = Some(vec![batch.entry_id()]);
    // The entry has already crossed the runtime boundary. A notification
    // failure here must not be reported as a dispatch failure, or a caller
    // could restore the entry and execute it twice.
    let updates = [
        (
            protocol::method::TURN_STATUS,
            Ok(json!({ "sessionId": session_id, "turnId": turn_id, "status": "running" })),
        ),
        (protocol::method::TURN_QUEUE_STATUS, serde_json::to_value(status)),
    ];
    for ((method, params), permit) in updates.into_iter().zip(room.into_iter().flatten()) {
        match params
            .map_err(anyhow::Error::from)
            .and_then(|params| runtime_notification(method, params, generation))
        {
            Ok(notification) => permit.send(notification),
            Err(error) => {
                tracing::warn!(target: "vtcode.desktop", %error, method, "queued turn dispatched but its status could not be published");
            }
        }
    }
    Ok(())
}

pub(super) async fn edit_queued_turn(context: &ServiceContext, params: protocol::TurnQueueEditParams) -> Result<Value> {
    // Keep the wire bounded: a queued prompt uses the same per-message
    // budget as the queued drain so one edit cannot grow the queue
    // without limit.
    const MAX_EDIT_BYTES: usize = 64 * 1024;
    if params.entry_id.is_empty() || params.entry_id.len() > protocol::MAX_QUEUE_ENTRY_ID_LEN {
        bail!("invalid queue entry identity");
    }
    if params.text.is_empty() || params.text.len() > MAX_EDIT_BYTES {
        bail!("edited prompt is empty or too long");
    }
    let (result, status) = {
        let mut state = context.state.lock().await;
        if state.session_id.as_deref() != Some(params.session_id.as_str()) {
            bail!("session is not selected");
        }
        if state.queued_steer_entry_id.as_deref() == Some(params.entry_id.as_str()) {
            bail!("the queued prompt is awaiting a steering result");
        }
        let edited = state
            .queue
            .iter_mut()
            .find(|queued| queued.entry_id() == params.entry_id)
            .is_some_and(|queued| {
                queued.input.text = params.text.clone();
                true
            });
        let status = edited.then(|| state.queue_status(&params.session_id));
        (
            protocol::TurnQueueEditResult {
                session_id: params.session_id,
                edited,
                queue_depth: state.queue.len(),
            },
            status,
        )
    };
    if let Some(status) = status {
        publish_queue_status_sync(&context.notifications, &status);
    }
    Ok(serde_json::to_value(result)?)
}

pub(super) async fn take_latest_queued_turn(
    context: &ServiceContext,
    params: protocol::TurnQueueTakeLatestParams,
) -> Result<Value> {
    let (result, status) = {
        let mut state = context.state.lock().await;
        if state.session_id.as_deref() != Some(params.session_id.as_str()) {
            bail!("session is not selected");
        }
        if state.queued_steer_entry_id.is_some() {
            bail!("the queued prompt is awaiting a steering result");
        }
        // Text-only restore mirrors the CLI queue edit: attachments
        // stay with their dispatched turn and the composer re-attaches
        // on resubmit.
        let popped = state.queue.pop_back();
        let result = protocol::TurnQueueTakeLatestResult {
            session_id: params.session_id,
            queue_depth: state.queue.len(),
            entry_id: popped.as_ref().map(QueuedInput::entry_id),
            text: popped.map(|entry| entry.input.text),
        };
        let status = result.text.is_some().then(|| state.queue_status(&result.session_id));
        (result, status)
    };
    if let Some(status) = status {
        publish_queue_status_sync(&context.notifications, &status);
    }
    Ok(serde_json::to_value(result)?)
}

pub(super) async fn remove_queued_turn(
    context: &ServiceContext,
    params: protocol::TurnQueueRemoveParams,
) -> Result<Value> {
    let (result, status) = {
        let mut state = context.state.lock().await;
        if state.session_id.as_deref() != Some(params.session_id.as_str()) {
            bail!("session is not selected");
        }
        if state.queued_steer_entry_id.as_deref() == Some(params.entry_id.as_str()) {
            bail!("the queued prompt is awaiting a steering result");
        }
        // Accepting removes never dispatch, so an empty queue stays a
        // clean `removed: false` instead of an error: a stale id (a
        // concurrent drain won the race) is a normal outcome the
        // client reconciles from the published snapshot.
        let position = state.queue.iter().position(|queued| queued.entry_id() == params.entry_id);
        let removed = position.is_some();
        if let Some(position) = position {
            state.queue.remove(position);
        }
        let status = removed.then(|| state.queue_status(&params.session_id));
        let result = protocol::TurnQueueRemoveResult {
            session_id: params.session_id,
            entry_id: Some(params.entry_id),
            removed,
            queue_depth: state.queue.len(),
        };
        (result, status)
    };
    if let Some(status) = status {
        publish_queue_status_sync(&context.notifications, &status);
    }
    Ok(serde_json::to_value(result)?)
}

/// Remove every queued prompt in one step, so no turn that ends meanwhile can
/// start one. A prompt that waits for its steering result stays.
pub(super) async fn clear_queue(context: &ServiceContext, params: protocol::SessionIdParams) -> Result<Value> {
    let status = {
        let mut state = context.state.lock().await;
        if state.session_id.as_deref() != Some(params.session_id.as_str()) {
            bail!("session is not selected");
        }
        let steered = state.queued_steer_entry_id.clone();
        let (kept, removed): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut state.queue)
            .into_iter()
            .partition(|queued| steered.as_deref() == Some(queued.entry_id().as_str()));
        state.queue = kept;
        let mut status = state.queue_status(&params.session_id);
        status.discarded_entry_ids = removed.iter().map(QueuedInput::entry_id).collect();
        status
    };
    publish_queue_status_sync(&context.notifications, &status);
    Ok(serde_json::to_value(status)?)
}
