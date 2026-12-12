//! The one shared pending-input queue implementation.
//!
//! Three surfaces hold queue state at process or protocol boundaries: the
//! TUI session mirror (`core_tui::session`), the inline run loop
//! (`InlineQueueState` in the binary crate), and the desktop service
//! (`ServerState` in the binary crate). They must never reimplement cap,
//! batching, or identity semantics separately, because drift between copies
//! is exactly how a visible row and the dispatched message desync. This
//! module is the single implementation; each surface keeps only its own
//! instance and its own publication channel.

use std::collections::VecDeque;
use std::time::Instant;

use vtcode_commons::ui_protocol::SubmittedInput;

/// Which pending list an entry belongs to. A steer enters model history
/// through the deferred steering boundary; a queued input dispatches as
/// its own turn. The distinction travels with the wire snapshot so the
/// TUI mirror never has to guess it from position or text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueEntryKind {
    Queued,
    Steer,
}

/// One visible pending row as published to the TUI mirror. `id` is the
/// stable identity the run loop assigns at enqueue (or the steer
/// registry's sequence for steer rows); queue-edit routes by it first and
/// falls back to label matching only for optimistic rows the run loop has
/// not acknowledged yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueEntrySnapshot {
    pub kind: QueueEntryKind,
    pub id: String,
    pub label: String,
}

/// Mint a fresh bounded entry id for a queue entry.
pub fn mint_entry_id() -> String {
    format!("qe-{}", uuid::Uuid::new_v4())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedInput {
    pub input: SubmittedInput,
    pub primary_agent: Option<String>,
    /// Only Ctrl+Enter submissions are batchable; plain-Enter submissions
    /// queued while busy must dispatch as their own turn.
    pub batchable: bool,
    /// Service-minted bounded token addressing this entry on the wire.
    /// Generated lazily by the desktop service (via [`Self::entry_id`]) so the
    /// TUI's shared queue stays wire-agnostic.
    entry_id: Option<String>,
    /// When this input was queued; powers the desktop queue UI's wait time.
    pub queued_at: Option<Instant>,
}

impl QueuedInput {
    pub fn new(input: SubmittedInput, primary_agent: Option<String>) -> Self {
        Self {
            batchable: input.batchable,
            input,
            primary_agent: primary_agent.filter(|name| !name.trim().is_empty()),
            // Mint eagerly so the identity is stable from construction:
            // every reader (snapshot, status previews, queue-edit) must
            // address this one entry by the same id.
            entry_id: Some(mint_entry_id()),
            queued_at: Some(Instant::now()),
        }
    }

    /// Stamp this entry with a service-minted wire identity, replacing
    /// the construction-time id. Restore paths that re-enter an entry
    /// under a previously published id must address that same entry, so
    /// the explicit stamp wins. The enqueue instant always comes from
    /// construction, so restores also preserve the original wait time.
    pub fn stamped(mut self, entry_id: String) -> Self {
        self.entry_id = Some(entry_id);
        self
    }

    /// The wire identity assigned at construction (or by [`Self::stamped`]
    /// for entries that arrived with a service-minted id).
    pub fn entry_id(&self) -> String {
        self.entry_id.clone().unwrap_or_else(mint_entry_id)
    }

    /// Seconds since the enqueue instant, floored at zero when never stamped.
    pub fn wait_secs(&self) -> u64 {
        self.queued_at.map(|at| at.elapsed().as_secs()).unwrap_or(0)
    }

    pub fn display_label(&self) -> String {
        match self.primary_agent.as_deref() {
            Some(agent) => format!("{agent}: {}", self.input.text),
            None => self.input.text.clone(),
        }
    }
}

/// Soft cap on concurrently queued user inputs. Under a paste-storm the
/// oldest entry is dropped once the cap is exceeded so a queue cannot grow
/// without bound; the newest submissions are kept. Drops are coalesced into
/// one visible warning per flush by the owning surface, so a discard is
/// never silent.
pub const MAX_QUEUED_INPUTS: usize = 256;

/// Push one item with the soft FIFO cap, returning the number of oldest
/// items discarded. Shared by every queue surface so cap semantics cannot
/// drift: the newest submission is always kept.
pub fn push_capped<T>(queue: &mut VecDeque<T>, item: T) -> usize {
    queue.push_back(item);
    let mut dropped = 0;
    while queue.len() > MAX_QUEUED_INPUTS {
        queue.pop_front();
        dropped += 1;
    }
    dropped
}

/// Move pending entries captured under `previous` onto `agent` after a
/// harness-driven primary-agent switch, so a tag recorded before the switch
/// cannot revert it on dispatch. Untagged entries and entries the user tagged
/// with some other agent keep their meaning. Tags compare case-insensitively.
/// Returns whether any entry changed, letting the caller skip a redundant
/// overlay refresh.
pub fn retag_pending_primary_agent(queue: &mut VecDeque<QueuedInput>, previous: &str, agent: &str) -> bool {
    let previous = previous.trim();
    let agent = agent.trim();
    if previous.is_empty() || agent.is_empty() || previous == agent {
        return false;
    }
    let mut changed = false;
    for entry in queue.iter_mut() {
        if entry
            .primary_agent
            .as_deref()
            .is_some_and(|tag| tag.trim().eq_ignore_ascii_case(previous))
        {
            entry.primary_agent = Some(agent.to_owned());
            changed = true;
        }
    }
    changed
}

/// Pop the next submission plus every following batchable text-only
/// submission for the same agent, joined into ONE combined prompt so several
/// queued Ctrl+Enter messages reach the model in a single turn instead of one
/// turn each. Non-batchable items (plain Enter, attachments, agent changes)
/// stop the batch and dispatch alone on their own turns.
///
/// This is the shared drain core behind the run loop's
/// `InlineQueueState::take_batched_submission` and the desktop service
/// queue; both surfaces dispatch identical batches.
pub fn pop_batched_submission(queue: &mut VecDeque<QueuedInput>, prefer_latest_once: &mut bool) -> Option<QueuedInput> {
    pop_batched_submission_recording(queue, prefer_latest_once, |_| {})
}

pub fn pop_batched_submission_recording(
    queue: &mut VecDeque<QueuedInput>,
    prefer_latest_once: &mut bool,
    mut record: impl FnMut(&QueuedInput),
) -> Option<QueuedInput> {
    // A Ctrl+Enter "run the latest now" promotion must stay a single-turn
    // dispatch: merging the newest item with older FIFO items would batch
    // turns the user asked to run individually.
    let promoted_latest = *prefer_latest_once;
    let mut batch = if promoted_latest {
        *prefer_latest_once = false;
        queue.pop_back()?
    } else {
        queue.pop_front()?
    };
    record(&batch);
    // Only batchable (Ctrl+Enter) submissions coalesce, and never a
    // submission carrying attachments — the association between an image
    // and its message must stay intact. A plain Enter that reached the
    // front must also dispatch alone and never absorb following items.
    if !batch.batchable || promoted_latest || batch.input.has_attachments() {
        tracing::debug!(
            target: "vtcode_ui::queue",
            batched_count = 1,
            text_bytes = batch.input.text.len(),
            "queue submission drained (single, non-batchable)"
        );
        return Some(batch);
    }
    let primary_agent = batch.primary_agent.clone();
    let mut batched_count = 1usize;
    const MAX_BATCH_ITEMS: usize = 32;
    // Cap the combined prompt so a user hammering Ctrl+Enter hundreds of
    // times cannot build one unbounded message.
    const MAX_BATCH_BYTES: usize = 64 * 1024;
    while batched_count < MAX_BATCH_ITEMS {
        let Some(next) = queue.front() else {
            break;
        };
        if !next.batchable || next.input.has_attachments() || next.primary_agent != primary_agent {
            break;
        }
        // Cap the COMBINED prompt: merging `next` must not exceed the
        // budget, otherwise one large queued message could overshoot it.
        let needs_separator = !batch.input.text.trim().is_empty() && !next.input.text.trim().is_empty();
        let merged_len = batch.input.text.len() + usize::from(needs_separator) * 2 + next.input.text.len();
        if merged_len > MAX_BATCH_BYTES {
            break;
        }
        let Some(next) = queue.pop_front() else {
            break;
        };
        record(&next);
        batched_count += 1;
        if needs_separator {
            batch.input.text.push_str("\n\n");
        }
        batch.input.text.push_str(&next.input.text);
    }
    tracing::debug!(
        target: "vtcode_ui::queue",
        batched_count,
        text_bytes = batch.input.text.len(),
        "queue submission drained"
    );
    Some(batch)
}

/// Enqueue-ordered `(queued_at, snapshot)` rows for one authoritative
/// queue. Entries never stamped with an instant fall back to now, which
/// keeps them at the tail where they were just observed. Every publisher
/// merges this snapshot with pending-steer rows the same way.
pub fn queue_snapshot(queue: &VecDeque<QueuedInput>) -> Vec<(Instant, QueueEntrySnapshot)> {
    let now = Instant::now();
    queue
        .iter()
        .map(|queued| {
            (
                queued.queued_at.unwrap_or(now),
                QueueEntrySnapshot {
                    kind: QueueEntryKind::Queued,
                    id: queued.entry_id(),
                    label: queued.display_label(),
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_capped_keeps_newest_at_the_cap() {
        let mut queue: VecDeque<String> = VecDeque::new();
        let mut dropped = 0;
        for index in 0..(MAX_QUEUED_INPUTS + 3) {
            dropped += push_capped(&mut queue, format!("msg {index}"));
        }
        assert_eq!(queue.len(), MAX_QUEUED_INPUTS);
        assert_eq!(dropped, 3);
        assert_eq!(queue.front().map(String::as_str), Some("msg 3"));
        assert_eq!(queue.back().map(String::as_str), Some(format!("msg {}", MAX_QUEUED_INPUTS + 2).as_str()));
    }

    #[test]
    fn queue_snapshot_preserves_order_labels_and_instants() {
        let mut queue: VecDeque<QueuedInput> = VecDeque::new();
        push_capped(&mut queue, QueuedInput::new("first".into(), None));
        push_capped(&mut queue, QueuedInput::new("second".into(), Some("duck".to_string())));
        let snapshot = queue_snapshot(&queue);
        let labels: Vec<&str> = snapshot.iter().map(|(_, entry)| entry.label.as_str()).collect();
        assert_eq!(labels, ["first", "duck: second"]);
        assert!(snapshot.iter().all(|(_, entry)| entry.kind == QueueEntryKind::Queued));
        // Identity is stable: a second snapshot addresses the same ids.
        let again = queue_snapshot(&queue);
        assert_eq!(snapshot[0].1.id, again[0].1.id);
        assert_eq!(snapshot[0].1.id, queue.front().expect("one entry").entry_id());
        assert!(snapshot[0].0 <= snapshot[1].0);
    }
}
