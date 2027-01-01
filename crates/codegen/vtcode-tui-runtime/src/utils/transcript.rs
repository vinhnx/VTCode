use parking_lot::RwLock;
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::LazyLock;

use crate::ui::{InlineHandle, InlineMessageKind, InlineSegment, InlineTextStyle};
pub use crate::utils::message_style::MessageStyle;

const MAX_LINES: usize = 4000;

static TRANSCRIPT: LazyLock<RwLock<Vec<String>>> = LazyLock::new(|| RwLock::new(Vec::new()));
static INLINE_HANDLE: LazyLock<RwLock<Option<Arc<InlineHandle>>>> = LazyLock::new(|| RwLock::new(None));
/// Session-scoped replaceable tracker transcript block. Shared by every tracker
/// writer (pipeline + plan-approval handoff) so one surface owns replace/dedupe.
static REPLACEABLE_TRACKER_BLOCK: LazyLock<RwLock<Option<Vec<String>>>> = LazyLock::new(|| RwLock::new(None));
/// UI line count last written to `InlineHandle` by the tracker transcript
/// helper. Used instead of deriving a UI `replace_last` count from TRANSCRIPT
/// (the two stores can diverge when other writers hit only one side).
static REPLACEABLE_TRACKER_UI_LEN: LazyLock<RwLock<Option<usize>>> = LazyLock::new(|| RwLock::new(None));

thread_local! {
    static SUPPRESSED: Cell<bool> = const { Cell::new(false) };
}

fn is_suppressed() -> bool {
    SUPPRESSED.get()
}

struct SuspensionGuard {
    previously_suppressed: bool,
}

impl Drop for SuspensionGuard {
    fn drop(&mut self) {
        SUPPRESSED.set(self.previously_suppressed);
    }
}

pub(crate) fn with_suppressed<F, R>(operation: F) -> R
where
    F: FnOnce() -> R,
{
    let _guard = SuspensionGuard { previously_suppressed: SUPPRESSED.replace(true) };
    operation()
}

/// Structured message with metadata for queuing
#[derive(Clone, Debug)]
struct QueuedMessage {
    text: String,
    kind: InlineMessageKind,
    style: InlineTextStyle,
}

/// Messages enqueued while no inline handle was attached. Drained FIFO on
/// `set_inline_handle` so none are lost. Bounded like `MESSAGE_QUEUE`.
static PENDING_QUEUE: LazyLock<RwLock<VecDeque<QueuedMessage>>> = LazyLock::new(|| RwLock::new(VecDeque::new()));

pub fn append(line: &str) {
    if is_suppressed() || line.trim().is_empty() {
        return;
    }
    let mut log = TRANSCRIPT.write();
    if log.last().is_some_and(|last| last == line) {
        return;
    }
    if log.len() == MAX_LINES {
        let drop_count = MAX_LINES / 5;
        log.drain(0..drop_count);
    }
    log.push(line.to_string());
}

pub fn replace_last(count: usize, lines: &[String]) {
    if is_suppressed() {
        return;
    }
    let mut log = TRANSCRIPT.write();
    let new_len = log.len().saturating_sub(count);
    log.truncate(new_len);
    for line in lines {
        if log.len() == MAX_LINES {
            let drop_count = MAX_LINES / 5;
            log.drain(0..drop_count);
        }
        log.push(line.clone());
    }
}

pub fn tail_matches(lines: &[String]) -> bool {
    if lines.is_empty() {
        return false;
    }

    let log = TRANSCRIPT.read();
    if lines.len() > log.len() {
        return false;
    }

    log[log.len() - lines.len()..]
        .iter()
        .zip(lines.iter())
        .all(|(left, right)| left == right)
}

/// Remember the current user-facing tracker transcript block.
///
/// `ui_line_count` is how many UI lines the tracker helper last wrote to
/// `InlineHandle` for this block (used for tail-safe UI replace).
pub fn remember_tracker_block_with_ui_len(lines: Vec<String>, ui_line_count: usize) {
    let has_lines = !lines.is_empty();
    *REPLACEABLE_TRACKER_BLOCK.write() = has_lines.then_some(lines);
    *REPLACEABLE_TRACKER_UI_LEN.write() = has_lines.then_some(ui_line_count);
}

/// UI write length last recorded for the tracker block, if any.
pub fn tracker_ui_write_len() -> Option<usize> {
    *REPLACEABLE_TRACKER_UI_LEN.read()
}

/// Length of the remembered tracker block **only if** it is still the transcript tail.
pub fn tracker_block_len_if_at_tail() -> Option<usize> {
    let remembered = REPLACEABLE_TRACKER_BLOCK.read().clone()?;
    if tail_matches(&remembered) {
        Some(remembered.len())
    } else {
        None
    }
}

/// Clear remembered tracker replace state (tests / session teardown).
fn clear_tracker_block() {
    *REPLACEABLE_TRACKER_BLOCK.write() = None;
    *REPLACEABLE_TRACKER_UI_LEN.write() = None;
}

/// Last non-empty transcript line, if any.
pub fn last_line() -> Option<String> {
    TRANSCRIPT.read().iter().rev().find(|line| !line.trim().is_empty()).cloned()
}

pub fn snapshot() -> Vec<String> {
    TRANSCRIPT.read().clone()
}

pub fn len() -> usize {
    TRANSCRIPT.read().len()
}

pub fn clear() {
    TRANSCRIPT.write().clear();
    clear_tracker_block();
}

/// Set the inline handle for immediate message display.
///
/// Any messages enqueued while no handle was attached are replayed FIFO
/// exactly once, in order, so none are lost. The handle is captured before
/// the drain so a concurrent `clear_inline_handle` cannot drop already-taken
/// pending messages.
pub fn set_inline_handle(handle: Arc<InlineHandle>) {
    *INLINE_HANDLE.write() = Some(handle.clone());
    let pending: Vec<QueuedMessage> = PENDING_QUEUE.write().drain(..).collect();
    for msg in pending {
        display_message_to(&handle, &msg.text, msg.kind, &msg.style);
    }
}

/// Remove the inline handle
pub fn clear_inline_handle() {
    *INLINE_HANDLE.write() = None;
}

/// Append one message to a specific handle. Used by drain paths that already
/// captured the handle so a concurrent detach cannot swallow the message.
fn display_message_to(handle: &InlineHandle, text: &str, kind: InlineMessageKind, style: &InlineTextStyle) {
    handle.append_line(
        kind,
        vec![InlineSegment {
            text: text.to_string(),
            style: Arc::new(style.clone()),
        }],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[serial_test::serial(transcript_state)]
    fn append_and_snapshot_store_lines() {
        clear();
        append("first");
        append("second");
        assert_eq!(len(), 2);
        let snap = snapshot();
        assert_eq!(snap, vec!["first".to_owned(), "second".to_owned()]);
        clear();
    }

    #[test]
    #[serial_test::serial(transcript_state)]
    fn append_skips_adjacent_duplicate_lines() {
        clear();
        append("duplicate");
        append("duplicate");
        append("different");
        append("duplicate");
        let snap = snapshot();
        assert_eq!(snap, vec!["duplicate".to_owned(), "different".to_owned(), "duplicate".to_owned()]);
        clear();
    }

    #[test]
    #[serial_test::serial(transcript_state)]
    fn transcript_drops_oldest_chunk_when_full() {
        clear();
        for idx in 0..MAX_LINES {
            append(&format!("line {idx}"));
        }
        assert_eq!(len(), MAX_LINES);
        append(&format!("line {}", MAX_LINES - 1));
        assert_eq!(len(), MAX_LINES, "an adjacent duplicate must not evict older lines");
        for extra in 0..10 {
            append(&format!("extra {extra}"));
        }
        assert_eq!(len(), MAX_LINES - (MAX_LINES / 5) + 10);
        let snap = snapshot();
        assert_eq!(snap.first().unwrap(), &format!("line {}", MAX_LINES / 5).to_owned());
        clear();
    }

    #[test]
    #[serial_test::serial(transcript_state)]
    fn suppressed_scope_skips_transcript_entries() {
        clear();
        with_suppressed(|| {
            append("hidden");
            with_suppressed(|| append("also hidden"));
            append("still hidden after the nested scope");
        });
        append("visible");
        let snap = snapshot();
        assert_eq!(snap, vec!["visible".to_owned()]);
        clear();
    }
}
