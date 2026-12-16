//! Ctrl+C signal state machine for session runloops.
//!
//! Extracted from `state.rs` beside the pre-existing `preflight_recovery`
//! and `request_envelope` submodules. No behavior change: phase transitions,
//! debounce/window timing, and steer-delivery accounting are verbatim, and the
//! `pub(crate)` surface re-exported from `state.rs` is unchanged.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use vtcode_core::core::agent::steering::SteerReceipt;
use vtcode_ui::tui::app::{InlineHandle, SubmittedInput};
use vtcode_ui::tui::queue::{MAX_QUEUED_INPUTS, QueueEntryKind, QueueEntrySnapshot};

/// One live steer registered by the UI callback in send order. The entry
/// is the TUI queue's pending row for the steer: it stays visible from
/// submission until the admitted intent enters model-facing history
/// (application), until the runtime rejects it, or until the user edits
/// it back into the composer. `seq` is the stable identity shared with
/// the core intent (`QueuedFollowUpIntent::client_id`), so retirement is
/// by identity, never by text matching.
pub(crate) struct PendingSteerEntry {
    pub(crate) seq: u64,
    pub(crate) input: SubmittedInput,
    /// Taken by the runloop watcher once it processes the Steer event;
    /// `None` afterwards while the entry awaits application.
    pub(crate) receipt: Option<SteerReceipt>,
    /// Set when the runtime admits the steer (receipt `Accepted`).
    pub(crate) intent_id: Option<String>,
    pub(crate) queued_at: Instant,
    /// The row left the visible list (its intent entered history, or the
    /// user cancelled it via queue-edit) but its Steer event has not been
    /// processed yet, so the entry stays as a pairing record: when the
    /// stale event drains, the take pairs it and the watcher completes it
    /// silently instead of queueing an already-delivered message twice.
    pub(crate) row_retired: bool,
}

/// A pending steer's receipt handed to the runloop outcome watcher.
pub(crate) struct TakenPendingSteer {
    pub(crate) seq: u64,
    pub(crate) receipt: SteerReceipt,
    pub(crate) input: SubmittedInput,
    /// The row was already retired before this event drained (its intent
    /// entered history, or the user cancelled it). An accepted outcome
    /// then only discards the pairing record; a rejection still falls
    /// back to the ordinary queue unless the seq was cancelled.
    pub(crate) row_retired: bool,
}

/// Wire identity for one pending-steer row, derived from its registry
/// sequence so steer rows and queued inputs share one snapshot-id space.
pub(crate) fn steer_entry_id(seq: u64) -> String {
    format!("steer-{seq}")
}

/// Inverse of [`steer_entry_id`]: the registry sequence a queue-edit
/// targets, or `None` for queued-input and optimistic local ids.
pub(crate) fn steer_seq_from_entry_id(entry_id: &str) -> Option<u64> {
    entry_id.strip_prefix("steer-")?.parse().ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CtrlCSignal {
    Cancel,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
enum CtrlCPhase {
    #[default]
    Idle = 0,
    CancelRequested = 1,
    ExitArmed = 2,
    ExitRequested = 3,
}

impl CtrlCPhase {
    fn from_raw(value: u8) -> Self {
        match value {
            1 => Self::CancelRequested,
            2 => Self::ExitArmed,
            3 => Self::ExitRequested,
            _ => Self::Idle,
        }
    }

    fn signal(self) -> CtrlCSignal {
        match self {
            Self::ExitRequested => CtrlCSignal::Exit,
            Self::Idle | Self::CancelRequested | Self::ExitArmed => CtrlCSignal::Cancel,
        }
    }
}

/// State machine for handling Ctrl+C signals with priority guarantees.
///
/// # Priority Guarantees
///
/// This state machine ensures that Ctrl+C (SIGINT) is always the highest priority
/// and cannot be blocked by any other process. The following guarantees are enforced:
///
/// 1. **First Ctrl+C**: Immediately cancels the current operation (Cancel signal)
/// 2. **Second Ctrl+C (within 1 second)**: Escalates to exit; a 200ms debounce
///    sub-window suppresses accidental double-taps so a rapid second tap returns
///    `Cancel` (debounced) rather than `Exit` (see State Machine below)
/// 3. **Emergency exit path**: On double Ctrl+C, the program calls `emergency_exit(130)`
///    which bypasses all other operations and cleanup routines
/// 4. **No signal masking**: SIGINT is never blocked or masked anywhere in the codebase
/// 5. **Atomic operations**: All state transitions use lock-free atomic operations,
///    ensuring no mutex contention can block signal handling
///
/// # Ordinary quit requests
///
/// Interactive `/exit`, `/quit`, `exit`, and `quit` commands (and second
/// Ctrl+C / Ctrl+D in the raw-mode UI) record a reversible pending
/// intent on the quit gate below; the runloop confirms against live
/// owned work before committing this latch. Only confirmation,
/// host-forced exit, or the OS-signal emergency path latches
/// `ExitRequested`. See `quit_guard`.
///
/// # State Machine
///
/// The state machine transitions through four phases:
/// - `Idle` → First Ctrl+C → `CancelRequested` (returns `CtrlCSignal::Cancel`)
/// - `CancelRequested` → Second Ctrl+C within 200ms → `CancelRequested` (returns `CtrlCSignal::Cancel`, debounced)
/// - `CancelRequested` → Second Ctrl+C between 200ms and 1s → `ExitRequested` (returns `CtrlCSignal::Exit`)
/// - `CancelRequested` → Second Ctrl+C after 1s → `CancelRequested` (returns `CtrlCSignal::Cancel`, window expired)
/// - `ExitArmed` → Second Ctrl+C within 1s → `ExitRequested` (returns `CtrlCSignal::Exit`)
/// - `ExitRequested` → Any subsequent Ctrl+C → `ExitRequested` (returns `CtrlCSignal::Exit`)
///
/// # Debounce Mechanism
///
/// A 200ms debounce window prevents rapid repeated signals from prematurely
/// escalating the state machine. This ensures that accidental double-taps
/// don't immediately exit the program. Only after 200ms has elapsed since
/// the first signal will a second signal trigger escalation to exit.
pub(crate) struct CtrlCState {
    phase: AtomicU8,
    exit_started: std::sync::OnceLock<Instant>,
    signal_clock_origin: Instant,
    last_signal_time: AtomicU64,
    /// Pending steers registered by the UI callback in send order, and
    /// the TUI queue's pending rows for them. The runloop takes the
    /// first untaken receipt matching each Steer event's submitted input
    /// (FIFO, so duplicates and bursts pair correctly); no match means no
    /// live channel accepted the message, so it falls through to the
    /// durable queue. Entries are retired by `seq` at application,
    /// rejection, or queue-edit — never cleared wholesale by a queue flush.
    pending_steers: std::sync::Mutex<VecDeque<PendingSteerEntry>>,
    /// Next pending-steer identity. Starts at 1 so 0 is never a valid
    /// client id; monotonic for the life of this state.
    next_steer_seq: AtomicU64,
    /// Seqs the user edited back into the composer while their intent was
    /// still pending. The next steering boundary drops these intents
    /// instead of applying them. Bounded FIFO; seqs are never reused.
    cancelled_steer_seqs: std::sync::Mutex<VecDeque<(u64, String)>>,
    /// Last authoritative runloop queue snapshot `(enqueued_at, label)`
    /// published through `flush_sync`. Merged with pending steers whenever
    /// the visible queue is (re)published, so one publisher can never
    /// clobber the other's rows.
    last_queue_entries: std::sync::Mutex<Vec<(Instant, QueueEntrySnapshot)>>,
    /// Serializes merged publications across concurrent publishers (run-loop
    /// flush vs steer-outcome watcher) so an older snapshot can never be
    /// sent after a newer one and leave the mirror stale.
    publish_lock: std::sync::Mutex<()>,
    /// Stop-signal escalation: set only by a host's forced stop (desktop
    /// force stop, forced watchdog). The runloop's cancel paths widen the
    /// exec-session teardown from foreground-only to every session —
    /// including background ones — when this is set. Cleared by both reset
    /// paths so a later cooperative stop never inherits stale force.
    force_kill: AtomicBool,
    /// Reversible ordinary-quit gate, deliberately separate from the
    /// terminal `ExitRequested` latch above: an interactive exit intent
    /// (bare/slash command, second Ctrl+C, Ctrl+D) records a pending
    /// request first so the runloop can confirm against live work and
    /// Stay can undo it without touching background jobs. Only an
    /// explicit confirmation (or the emergency force path) commits the
    /// latch via [`Self::confirm_quit`]/[`Self::force_quit`].
    quit_gate: std::sync::Mutex<QuitGateState>,
    /// Set together with a pending gate; wakes overlay/init waits that
    /// poll stop state so a queued quit intent is never trapped behind
    /// a modal. Cleared only by Stay ([`Self::cancel_quit`]).
    quit_requested: AtomicBool,
    /// Monotonic generation source; never reused across Stay/requit.
    next_quit_generation: AtomicU64,
    /// True only while the quit-confirmation overlay owns input; lets
    /// overlay waits tell the quit dialog apart from unrelated modals.
    quit_dialog_open: AtomicBool,
    /// Generation already warned about in no-inline-UI text mode, so a
    /// callback-recorded intent cannot commit without the warning.
    quit_text_warned_generation: AtomicU64,
}

/// Reversible quit-confirmation state. `Pending` is dismissible;
/// `Confirmed` is the one-way commit that also latches exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuitGateState {
    Idle,
    Pending { generation: u64 },
    Confirmed { generation: u64 },
}

/// Outcome of recording an ordinary interactive quit intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuitIntent {
    /// New pending request; caller assesses work and asks.
    Requested { generation: u64 },
    /// A confirmation is already on screen; coalesce, never stack dialogs.
    AlreadyPending { generation: u64 },
    /// Exit already committed (confirmed or emergency latch).
    AlreadyConfirmed,
}

const DOUBLE_CTRL_C_WINDOW: Duration = Duration::from_millis(1000);

impl Default for CtrlCState {
    fn default() -> Self {
        Self {
            phase: AtomicU8::default(),
            exit_started: std::sync::OnceLock::new(),
            signal_clock_origin: Instant::now(),
            last_signal_time: AtomicU64::default(),
            pending_steers: std::sync::Mutex::new(VecDeque::new()),
            next_steer_seq: AtomicU64::new(1),
            cancelled_steer_seqs: std::sync::Mutex::new(VecDeque::new()),
            last_queue_entries: std::sync::Mutex::new(Vec::new()),
            publish_lock: std::sync::Mutex::new(()),
            force_kill: AtomicBool::default(),
            quit_gate: std::sync::Mutex::new(QuitGateState::Idle),
            quit_requested: AtomicBool::default(),
            next_quit_generation: AtomicU64::new(1),
            quit_dialog_open: AtomicBool::default(),
            quit_text_warned_generation: AtomicU64::default(),
        }
    }
}

impl CtrlCState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn phase(&self) -> CtrlCPhase {
        CtrlCPhase::from_raw(self.phase.load(Ordering::SeqCst))
    }

    fn set_phase(&self, phase: CtrlCPhase) {
        if phase == CtrlCPhase::ExitRequested {
            self.exit_started.get_or_init(Instant::now);
        }
        // Exit is terminal for this session, including when a UI reset races
        // the callback that accepts exit.
        let _ = self.phase.try_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
            (current != CtrlCPhase::ExitRequested as u8).then_some(phase as u8)
        });
    }

    /// Register a Ctrl+C signal and return the appropriate signal type.
    ///
    /// # Priority Guarantee
    ///
    /// This method is called from the signal handler and is guaranteed to:
    /// 1. Always process the signal immediately (no blocking)
    /// 2. Never be blocked by any other operation
    /// 3. Return `CtrlCSignal::Exit` on double Ctrl+C; the OS-signal
    ///    handler then takes the emergency path (see `session_setup::signal`)
    ///
    /// # Debounce Behavior
    ///
    /// Rapid repeated signals (within 200ms) are debounced to prevent
    /// accidental state escalation. However, if already in `ExitArmed` or
    /// `ExitRequested` phase, rapid signals immediately escalate to exit.
    ///
    /// # Window Behavior
    ///
    /// The second Ctrl+C must arrive within 1 second of the first to trigger
    /// exit. After this window, the state machine resets to `CancelRequested`
    /// on the next signal.
    pub(crate) fn register_signal(&self) -> CtrlCSignal {
        // Zero is reserved for no previous signal, including immediately after construction.
        let now = self.signal_clock_origin.elapsed().as_millis().min(u128::from(u64::MAX - 1)) as u64 + 1;
        self.register_signal_at(now)
    }

    fn register_signal_at(&self, now: u64) -> CtrlCSignal {
        let last = self.last_signal_time.swap(now, Ordering::SeqCst);
        let current_phase = self.phase();

        // Debounce repeated cancel signals, but allow an already-armed stop to
        // escalate immediately so a quick second press can still exit.
        if last > 0 && now.saturating_sub(last) < 200 {
            if matches!(current_phase, CtrlCPhase::ExitArmed | CtrlCPhase::ExitRequested) {
                self.set_phase(CtrlCPhase::ExitRequested);
                return CtrlCSignal::Exit;
            }
            return current_phase.signal();
        }

        let window_ms = DOUBLE_CTRL_C_WINDOW.as_millis() as u64;
        let is_within_window = last > 0 && now.saturating_sub(last) <= window_ms;

        if matches!(current_phase, CtrlCPhase::CancelRequested | CtrlCPhase::ExitArmed) && is_within_window {
            self.set_phase(CtrlCPhase::ExitRequested);
            return CtrlCSignal::Exit;
        }

        if matches!(current_phase, CtrlCPhase::ExitRequested) {
            return CtrlCSignal::Exit;
        }

        self.set_phase(CtrlCPhase::CancelRequested);
        CtrlCSignal::Cancel
    }

    /// Request cancellation from the local TUI without arming the emergency
    /// double-signal exit path used by the OS signal handler.
    pub(crate) fn request_local_cancel(&self) {
        if !matches!(self.phase(), CtrlCPhase::ExitRequested) {
            self.set_phase(CtrlCPhase::CancelRequested);
        }
        self.last_signal_time.store(0, Ordering::SeqCst);
    }

    /// Record that the outstanding stop was forced. A TUI Ctrl+C never sets
    /// this; only the host's force path (desktop force stop, forced watchdog
    /// escalation) does.
    pub(crate) fn mark_force_kill(&self) {
        self.force_kill.store(true, Ordering::SeqCst);
    }

    /// Whether the outstanding stop was forced: exec-session teardown widens
    /// to every session instead of foreground-only.
    pub(crate) fn is_force_kill(&self) -> bool {
        self.force_kill.load(Ordering::SeqCst)
    }

    pub(crate) fn request_exit(&self) {
        self.exit_started.get_or_init(Instant::now);
        self.phase.store(CtrlCPhase::ExitRequested as u8, Ordering::SeqCst);
    }

    pub(crate) fn exit_deadline(&self) -> Option<tokio::time::Instant> {
        self.exit_started
            .get()
            .map(|started| tokio::time::Instant::from_std(*started + Duration::from_millis(1500)))
    }

    pub(crate) fn exit_elapsed_ms(&self) -> Option<u64> {
        self.exit_started
            .get()
            .map(|started| started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64)
    }

    pub(crate) fn reset(&self) {
        self.set_phase(CtrlCPhase::Idle);
        self.last_signal_time.store(0, Ordering::SeqCst);
        self.force_kill.store(false, Ordering::SeqCst);
    }

    /// Clear only a cancellation already consumed by the runloop. A new
    /// cancellation racing a submission must remain pending.
    pub(crate) fn reset_handled_cancel(&self) -> bool {
        let cleared = self
            .phase
            .compare_exchange(CtrlCPhase::ExitArmed as u8, CtrlCPhase::Idle as u8, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
        if cleared {
            self.last_signal_time.store(0, Ordering::SeqCst);
            self.force_kill.store(false, Ordering::SeqCst);
        }
        cleared
    }

    fn pending_steers_lock(&self) -> std::sync::MutexGuard<'_, VecDeque<PendingSteerEntry>> {
        self.pending_steers.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Register a steer the UI callback is about to hand to the live
    /// channel, before the event reaches the runloop. Returns the entry's
    /// stable `seq`; the callback stamps it onto the `FollowUpSteer` as
    /// `client_id` so the admitted intent can retire this entry by
    /// identity at application time.
    pub(crate) fn register_pending_steer(&self, receipt: SteerReceipt, input: SubmittedInput) -> u64 {
        // Bounded like every other queue surface: past the cap the caller
        // skips the live handoff (seq 0, never a valid identity) and the
        // message takes the ordinary queue path exactly once instead.
        if self.pending_steers_lock().len() >= MAX_QUEUED_INPUTS {
            return 0;
        }
        let seq = self.next_steer_seq.fetch_add(1, Ordering::SeqCst);
        self.pending_steers_lock().push_back(PendingSteerEntry {
            seq,
            input,
            receipt: Some(receipt),
            intent_id: None,
            queued_at: Instant::now(),
            row_retired: false,
        });
        seq
    }

    /// Undo a registration whose channel send failed, so no phantom row
    /// or orphaned receipt survives. Returns whether an entry was removed.
    pub(crate) fn unregister_pending_steer(&self, seq: u64) -> bool {
        let mut pending = self.pending_steers_lock();
        let Some(position) = pending.iter().position(|entry| entry.seq == seq) else {
            return false;
        };
        pending.remove(position);
        true
    }

    /// Take the first still-untaken receipt matching this Steer event's
    /// submitted input. Registration stores the exact input the callback
    /// sent, so equality pairs event and receipt precisely (two steers
    /// with the same text but different inputs never cross). Registration
    /// order is channel order, so the oldest untaken match belongs to
    /// this event; a taken entry keeps its row until application or
    /// rejection but never hands its receipt twice. `None` means no live
    /// channel accepted this message and the caller must queue the input.
    pub(crate) fn take_pending_steer(&self, input: &SubmittedInput) -> Option<TakenPendingSteer> {
        let mut pending = self.pending_steers_lock();
        let entry = pending
            .iter_mut()
            .find(|entry| entry.input == *input && entry.receipt.is_some())?;
        // Re-stamp at drain time: merged-order comparisons must use one
        // clock domain. Queued inputs stamp at runloop push (also drain
        // time); the register-time stamp would always lose to any queued
        // input pushed in the same drain batch, misrouting queue-edits.
        entry.queued_at = Instant::now();
        let receipt = entry.receipt.take()?;
        Some(TakenPendingSteer {
            seq: entry.seq,
            receipt,
            input: entry.input.clone(),
            row_retired: entry.row_retired,
        })
    }

    /// Record the admitted intent id for a pending steer. The entry stays
    /// visible until the intent is applied to history.
    pub(crate) fn mark_pending_steer_accepted(&self, seq: u64, intent_id: &str) {
        let mut pending = self.pending_steers_lock();
        if let Some(entry) = pending.iter_mut().find(|entry| entry.seq == seq) {
            entry.intent_id = Some(intent_id.to_string());
        }
    }

    /// Remove a pending-steer entry by identity, unconditionally. Only for
    /// entries whose Steer event was already processed (a watcher owns the
    /// receipt) or never sent (a failed channel send): removing an entry
    /// whose event is still buffered would make the stale event fall
    /// through to the queue and deliver an already-delivered message twice.
    /// Delivery and cancel paths must use [`Self::retire_pending_steer_row`].
    pub(crate) fn remove_pending_steer(&self, seq: u64) -> bool {
        let mut pending = self.pending_steers_lock();
        let Some(position) = pending.iter().position(|entry| entry.seq == seq) else {
            return false;
        };
        pending.remove(position);
        true
    }

    /// Retire a pending-steer row by identity when its intent entered
    /// history (mid-turn application, turn-boundary pop) or the user
    /// cancelled it via queue-edit. When the Steer event is still
    /// buffered the entry stays as an invisible pairing record so the
    /// stale event completes silently instead of queueing twice; only an
    /// already-processed entry is removed outright. Returns whether the
    /// visible list changed.
    pub(crate) fn retire_pending_steer_row(&self, seq: u64) -> bool {
        let mut pending = self.pending_steers_lock();
        let Some(position) = pending.iter().position(|entry| entry.seq == seq) else {
            return false;
        };
        let Some(entry) = pending.get_mut(position) else {
            return false;
        };
        if entry.row_retired {
            return false;
        }
        entry.row_retired = true;
        // Retirement by delivery settles any stale cancel tombstone for
        // this seq; queue-edit calls retire first and tombstones after,
        // so a live cancellation is never cleared here.
        self.cancelled_steer_seqs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(cancelled_seq, _)| *cancelled_seq != seq);
        // The entry borrow ends here (NLL): an already-processed entry is
        // removed outright below, a buffered one stays as a pairing record.
        let remove_outright = entry.receipt.is_none();
        if remove_outright {
            pending.remove(position);
        }
        true
    }

    /// Retire the row for one turn-boundary delivery, publishing the
    /// merged visible list when the retirement changed it. Intents without
    /// a client row (synthetic, recovered, goal) are a no-op.
    pub(crate) fn retire_delivered_follow_up(&self, client_id: Option<u64>, handle: &InlineHandle) {
        if client_id.is_some_and(|seq| self.retire_pending_steer_row(seq)) {
            self.publish_merged_queued_inputs(handle);
        }
    }

    /// The newest VISIBLE pending steer still carrying `text`, for
    /// queue-edit routing: editing the last visible row must retire a
    /// steer row instead of popping an older queued message. Retired
    /// pairing records are invisible and never match.
    pub(crate) fn newest_pending_steer(&self, text: &str) -> Option<(u64, Instant)> {
        let pending = self.pending_steers_lock();
        pending
            .iter()
            .rev()
            .find(|entry| !entry.row_retired && entry.input.text == text)
            .map(|entry| (entry.seq, entry.queued_at))
    }

    /// Retire a steer row the user edited back into the composer and
    /// tombstone its seq so the next steering boundary drops the intent
    /// instead of applying it, and so a later rejection of this steer
    /// stays silent instead of re-queueing a cancelled message. Returns
    /// whether the visible list changed.
    pub(crate) fn cancel_pending_steer(&self, seq: u64, text: &str) -> bool {
        let retired = self.retire_pending_steer_row(seq);
        let mut cancelled = self
            .cancelled_steer_seqs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !cancelled.iter().any(|(cancelled_seq, _)| *cancelled_seq == seq) {
            cancelled.push_back((seq, text.to_string()));
            while cancelled.len() > MAX_QUEUED_INPUTS {
                cancelled.pop_front();
            }
        }
        retired
    }

    /// Whether any cancelled steer carried this text. The send-time
    /// callback tombstones steer-row edits before the between-turns poll
    /// drains them; the poll-side handler uses this to tell an
    /// already-handled steer edit apart from a queued-row edit that
    /// merely shares the text.
    pub(crate) fn has_cancelled_steer_text(&self, text: &str) -> bool {
        self.cancelled_steer_seqs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|(_, cancelled_text)| cancelled_text == text)
    }

    /// Whether the user cancelled this steer via queue-edit before its
    /// intent was applied; the steering boundary must drop such intents.
    pub(crate) fn is_steer_cancelled(&self, seq: u64) -> bool {
        self.cancelled_steer_seqs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|(cancelled_seq, _)| *cancelled_seq == seq)
    }

    /// Display rows for every VISIBLE pending steer: `(queued_at, snapshot)`
    /// carrying the steer wire identity. Retired pairing records are
    /// invisible and excluded.
    pub(crate) fn pending_steer_snapshots(&self) -> Vec<(Instant, QueueEntrySnapshot)> {
        self.pending_steers_lock()
            .iter()
            .filter(|entry| !entry.row_retired)
            .map(|entry| {
                (
                    entry.queued_at,
                    QueueEntrySnapshot {
                        kind: QueueEntryKind::Steer,
                        id: steer_entry_id(entry.seq),
                        label: entry.input.text.clone(),
                    },
                )
            })
            .collect()
    }

    /// Visible queued-work count for quit assessment: authoritative
    /// runloop queue rows plus visible pending-steer rows. Bounded by
    /// the queue caps; used only for the confirmation message.
    pub(crate) fn visible_queued_count(&self) -> usize {
        let queued = self
            .last_queue_entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        let steers = self.pending_steers_lock().iter().filter(|entry| !entry.row_retired).count();
        queued.saturating_add(steers)
    }

    /// Backstop retirement: drop rows whose admitted intent is no longer
    /// pending (applied and acknowledged, or dropped by the runtime).
    /// Rows with no known intent yet are kept — their watcher or the
    /// application boundary retires them. Returns whether any row changed.
    pub(crate) fn prune_applied_pending_steers(&self, applied_ids: &[String], pending_ids: &[String]) -> bool {
        let mut pending = self.pending_steers_lock();
        let before = pending.len();
        pending.retain(|entry| match entry.intent_id.as_deref() {
            Some(intent_id) => {
                applied_ids.iter().any(|id| id == intent_id) || pending_ids.iter().any(|id| id == intent_id)
            }
            None => true,
        });
        pending.len() != before
    }

    /// Cache the authoritative runloop queue snapshot that merged queue
    /// publications are built from. Callers go through
    /// [`Self::publish_merged_with_queue`]; this stays private so no
    /// publisher can refresh the cache without also publishing.
    fn set_last_queue_entries(&self, entries: Vec<(Instant, QueueEntrySnapshot)>) {
        *self
            .last_queue_entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = entries;
    }

    /// Publish the single visible pending list: authoritative queue rows
    /// merged with pending-steer rows in enqueue order. Every publisher
    /// (queue flush, steer outcome, steering application) goes through
    /// here with the cached queue snapshot, so no publication can wipe
    /// rows owned by the other side.
    /// Refresh the cached queue snapshot from the caller's authoritative
    /// queue and publish the merged visible list in one step, so the cache
    /// and the publication can never diverge by one site forgetting a half.
    pub(crate) fn publish_merged_with_queue(
        &self,
        handle: &InlineHandle,
        queue_entries: Vec<(Instant, QueueEntrySnapshot)>,
    ) {
        let _guard = self.publish_lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.set_last_queue_entries(queue_entries);
        self.publish_merged_locked(handle);
    }

    pub(crate) fn publish_merged_queued_inputs(&self, handle: &InlineHandle) {
        let _guard = self.publish_lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.publish_merged_locked(handle);
    }

    fn publish_merged_locked(&self, handle: &InlineHandle) {
        let mut merged = self
            .last_queue_entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        merged.extend(self.pending_steer_snapshots());
        merged.sort_by_key(|(queued_at, _)| *queued_at);
        handle.set_queued_inputs(merged.into_iter().map(|(_, entry)| entry).collect());
    }

    /// Retire unprocessed, never-admitted rows at turn preparation as
    /// invisible pairing records. The prep drain rejects their channel
    /// steers; keeping the entry (instead of dropping it) means the
    /// buffered Steer event still pairs on drain and its watcher routes
    /// the rejection to the ordinary queue exactly once — even when a
    /// registration raced the drain snapshot and the runtime admits the
    /// steer after all (acceptance on a retired record completes
    /// silently instead of queueing a delivered message twice). Rows
    /// stay visible when their seq has an admitted intent
    /// (`admitted_seqs` from the runtime pending snapshot: admission
    /// alone does not mark the entry, because `intent_id` is set only
    /// when the watcher drains the Steer event, which can lag admission
    /// by a turn), when registered after the prep watermark, when taken
    /// (their watcher owns the outcome), or when already retired.
    /// No publication: rows return as queue rows when their events
    /// drain, so the visible text normally never flickers.
    pub(crate) fn abandon_unadmitted_pending_steers(&self, admitted_seqs: &[u64], registered_after: u64) {
        let mut pending = self.pending_steers_lock();
        for entry in pending.iter_mut() {
            if !entry.row_retired
                && entry.intent_id.is_none()
                && entry.receipt.is_some()
                && entry.seq <= registered_after
                && !admitted_seqs.contains(&entry.seq)
            {
                entry.row_retired = true;
            }
        }
    }

    /// Highest steer sequence assigned so far. Turn preparation captures
    /// this before draining the steering channel: entries registered
    /// after the watermark arrived after the drain snapshot and must
    /// survive abandonment (their steers were neither rejected by the
    /// drain nor visible in the admitted snapshot).
    pub(crate) fn pending_steer_watermark(&self) -> u64 {
        self.next_steer_seq.load(Ordering::SeqCst).saturating_sub(1)
    }

    /// Drop pending intents the user cancelled via queue-edit. The
    /// mid-turn boundary already retains with this predicate; the
    /// turn-boundary pop must apply it too, or a tombstoned steer still
    /// delivers as a full turn once its row is gone.
    pub(crate) fn drop_cancelled_pending_intents(
        &self,
        steering: &mut vtcode_core::core::agent::runtime::RuntimeSteering,
    ) {
        steering.retain_pending_follow_up_intents(|intent| {
            !intent.client_id().is_some_and(|seq| self.is_steer_cancelled(seq))
        });
    }

    pub(crate) fn mark_cancel_handled(&self) {
        let _ = self.phase.compare_exchange(
            CtrlCPhase::CancelRequested as u8,
            CtrlCPhase::ExitArmed as u8,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
    }

    /// Record a stop as consumed. Only a fresh submission clears a handled
    /// stop, so no later turn inherits it; exit stays terminal. A pending
    /// stop keeps its signal time so an OS double-SIGINT can still escalate.
    ///
    /// One atomic transition (`Idle | CancelRequested` -> handled). The earlier
    /// check-then-set form could overwrite a concurrent exit request that the
    /// OS signal thread stored between the check and the write.
    pub(crate) fn settle_cancel(&self) {
        let settled =
            self.phase
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |raw| match CtrlCPhase::from_raw(raw) {
                    CtrlCPhase::Idle | CtrlCPhase::CancelRequested => Some(CtrlCPhase::ExitArmed as u8),
                    CtrlCPhase::ExitArmed | CtrlCPhase::ExitRequested => None,
                });
        // A stop settled from Idle never had an OS signal time, so it must not
        // inherit an escalation window; a pending stop keeps its own.
        if matches!(settled, Ok(previous) if CtrlCPhase::from_raw(previous) == CtrlCPhase::Idle) {
            self.last_signal_time.store(0, Ordering::SeqCst);
        }
    }

    pub(crate) fn is_cancel_requested(&self) -> bool {
        matches!(self.phase(), CtrlCPhase::CancelRequested)
    }

    pub(crate) fn is_exit_requested(&self) -> bool {
        matches!(self.phase(), CtrlCPhase::ExitRequested)
    }

    pub(crate) fn is_cancel_handled(&self) -> bool {
        matches!(self.phase(), CtrlCPhase::ExitArmed)
    }

    fn quit_gate_lock(&self) -> std::sync::MutexGuard<'_, QuitGateState> {
        self.quit_gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Record an ordinary interactive quit intent without latching exit.
    /// Repeated intents coalesce onto the pending generation.
    pub(crate) fn request_quit_intent(&self) -> QuitIntent {
        if self.is_exit_requested() {
            return QuitIntent::AlreadyConfirmed;
        }
        let mut gate = self.quit_gate_lock();
        match *gate {
            QuitGateState::Confirmed { .. } => QuitIntent::AlreadyConfirmed,
            QuitGateState::Pending { generation } => {
                self.quit_requested.store(true, Ordering::SeqCst);
                QuitIntent::AlreadyPending { generation }
            }
            QuitGateState::Idle => {
                // Generation 0 is never valid (mirrors steer seqs), so a
                // stale dialog answer can never match a fresh request.
                let generation = self.next_quit_generation.fetch_add(1, Ordering::SeqCst);
                *gate = QuitGateState::Pending { generation };
                self.quit_requested.store(true, Ordering::SeqCst);
                QuitIntent::Requested { generation }
            }
        }
    }

    fn next_quit_generation(&self, gate: &QuitGateState) -> u64 {
        match *gate {
            QuitGateState::Idle => self.next_quit_generation.fetch_add(1, Ordering::SeqCst),
            QuitGateState::Pending { generation } | QuitGateState::Confirmed { generation } => generation,
        }
    }

    /// Commit a pending quit: close admission and latch the terminal exit
    /// phase. Only the generation the dialog was shown for may commit, so
    /// a Stay-then-requit race cannot resurrect a stale confirmation.
    pub(crate) fn confirm_quit(&self, generation: u64) -> bool {
        {
            let mut gate = self.quit_gate_lock();
            match *gate {
                QuitGateState::Pending { generation: pending } if pending == generation => {
                    *gate = QuitGateState::Confirmed { generation };
                }
                QuitGateState::Confirmed { generation: confirmed } if confirmed == generation => {}
                _ => return false,
            }
        }
        self.request_exit();
        true
    }

    /// Emergency escape: commit exit immediately, bypassing any pending
    /// confirmation. Reserved for a second quit intent while the dialog
    /// is open and the OS-signal emergency path; never for ordinary quit.
    pub(crate) fn force_quit(&self) {
        let generation = {
            let mut gate = self.quit_gate_lock();
            let generation = self.next_quit_generation(&gate);
            *gate = QuitGateState::Confirmed { generation };
            generation
        };
        let _ = generation;
        self.quit_requested.store(true, Ordering::SeqCst);
        self.request_exit();
    }

    /// Stay: release the pending intent. Background work, queued input,
    /// and the stop phase are untouched — only the gate reopens.
    pub(crate) fn cancel_quit(&self, generation: u64) -> bool {
        let mut gate = self.quit_gate_lock();
        match *gate {
            QuitGateState::Pending { generation: pending } if pending == generation => {
                *gate = QuitGateState::Idle;
                self.quit_requested.store(false, Ordering::SeqCst);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn is_quit_pending(&self) -> bool {
        matches!(*self.quit_gate_lock(), QuitGateState::Pending { .. })
    }

    pub(crate) fn is_quit_confirmed(&self) -> bool {
        matches!(*self.quit_gate_lock(), QuitGateState::Confirmed { .. }) || self.is_exit_requested()
    }

    /// Whether an ordinary quit intent is awaiting its decision.
    pub(crate) fn is_quit_requested(&self) -> bool {
        self.quit_requested.load(Ordering::SeqCst)
    }

    pub(crate) fn set_quit_dialog_open(&self, open: bool) {
        self.quit_dialog_open.store(open, Ordering::SeqCst);
    }

    pub(crate) fn is_quit_dialog_open(&self) -> bool {
        self.quit_dialog_open.load(Ordering::SeqCst)
    }

    /// Whether a text-mode quit warning was already shown this session.
    /// Sticky on purpose: the warning clears the pending intent (so
    /// queued work keeps flowing), and the next quit intent commits.
    pub(crate) fn quit_text_ever_warned(&self) -> bool {
        self.quit_text_warned_generation.load(Ordering::SeqCst) != 0
    }

    /// Clear the text-mode warning memory once an idle assessment
    /// passes, so a later work episode warns again before committing.
    pub(crate) fn clear_quit_text_warned(&self) {
        self.quit_text_warned_generation.store(0, Ordering::SeqCst);
    }

    pub(crate) fn mark_quit_text_warned(&self, generation: u64) {
        self.quit_text_warned_generation.store(generation, Ordering::SeqCst);
    }

    /// Check if cancellation or exit has been requested and return an error if so
    pub(crate) fn check_cancellation(&self) -> anyhow::Result<()> {
        if self.is_exit_requested() {
            anyhow::bail!("Exit requested");
        }
        if self.is_cancel_requested() {
            anyhow::bail!("Operation cancelled");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_c_monotonic_window_boundaries() {
        for (second, expected) in [
            (200, CtrlCSignal::Cancel),
            (201, CtrlCSignal::Exit),
            (1001, CtrlCSignal::Exit),
            (1002, CtrlCSignal::Cancel),
        ] {
            let state = CtrlCState::new();
            assert_eq!(state.register_signal_at(1), CtrlCSignal::Cancel);
            assert_eq!(state.register_signal_at(second), expected);
        }
    }
}
