//! Reversible ordinary-quit gate for `CtrlCState`: pending intent,
//! generation-guarded commit, Stay release, and the emergency force
//! path. Split from the Ctrl+C phase machine to respect the src
//! file-length budget; methods live here, fields stay in `ctrl_c`.

use std::sync::atomic::Ordering;

use super::CtrlCState;

/// Reversible quit-confirmation state. `Pending` is dismissible;
/// `Confirmed` is the one-way commit that also latches exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QuitGateState {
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

impl CtrlCState {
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
                self.mid_turn_quit.clear_answered_quit();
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
        self.mid_turn_quit.wake();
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

    pub(crate) fn pending_quit_generation(&self) -> Option<u64> {
        match *self.quit_gate_lock() {
            QuitGateState::Pending { generation } => Some(generation),
            QuitGateState::Idle | QuitGateState::Confirmed { .. } => None,
        }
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
}
