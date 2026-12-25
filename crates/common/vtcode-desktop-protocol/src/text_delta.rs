//! Incremental message text for the live stream.
//!
//! `item.updated` carries a whole message, so sending one per provider chunk
//! costs quadratic bytes and the runtime throttles them. A text delta carries
//! only the new text. Each delta names the byte offset it extends, so a client
//! that missed one ignores the rest until the next snapshot restores it.
use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use vtcode_exec_events::{ThreadEvent, ThreadItem, ThreadItemDetails};

/// New text for a message the client already shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemTextDelta {
    /// Session that owns the message.
    pub session_id: String,
    /// Active turn, when there is one.
    pub turn_id: Option<String>,
    /// Item whose text grows.
    pub item_id: String,
    /// UTF-8 byte length of the text this delta extends.
    pub offset: usize,
    /// Text to append at `offset`.
    pub delta: String,
}

/// Borrowed text of an item that streams as plain text.
pub(crate) fn streamed_text(item: &ThreadItem) -> Option<&String> {
    match &item.details {
        ThreadItemDetails::AgentMessage(message) => Some(&message.text),
        ThreadItemDetails::Reasoning(reasoning) if reasoning.diagnostic.is_none() => Some(&reasoning.text),
        _ => None,
    }
}

/// Mutable text of an item that streams as plain text.
pub(crate) fn streamed_text_mut(item: &mut ThreadItem) -> Option<&mut String> {
    match &mut item.details {
        ThreadItemDetails::AgentMessage(message) => Some(&mut message.text),
        ThreadItemDetails::Reasoning(reasoning) if reasoning.diagnostic.is_none() => Some(&mut reasoning.text),
        _ => None,
    }
}

/// How a runtime event reaches a client that also receives text deltas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDelivery<'a> {
    /// The client needs the whole event.
    Event,
    /// The event only adds `text` to `item_id` at byte `offset`. `text` is empty when the
    /// client already holds everything the event carries.
    Suffix {
        /// Item whose text grows.
        item_id: &'a str,
        /// UTF-8 byte length of the text the client holds.
        offset: usize,
        /// Text to append at `offset`.
        text: &'a str,
    },
}

#[derive(Debug)]
struct HeldText {
    /// Text the client holds.
    text: String,
    /// Reasoning stage the client shows with it.
    stage: Option<String>,
    /// Bytes in the last snapshot the client received.
    snapshot: usize,
}

/// Tracks the text of each streaming message the client holds, so the service
/// sends only text that extends it.
#[derive(Debug, Default)]
pub struct TextStreamCursor {
    held: HashMap<String, HeldText>,
}

impl TextStreamCursor {
    /// Record `event` and return what the client needs from it.
    ///
    /// A message snapshot that extends the text the client holds is reduced to
    /// its new text. The whole snapshot is still sent each time the message
    /// doubles, which bounds how long a client that lost a delta stays behind
    /// while keeping total bytes linear.
    pub fn observe<'a>(&mut self, event: &'a ThreadEvent) -> TextDelivery<'a> {
        match event {
            ThreadEvent::ItemStarted(started) => self.hold(&started.item),
            ThreadEvent::ItemUpdated(updated) => {
                if let Some((offset, text)) = self.suffix(&updated.item) {
                    return TextDelivery::Suffix { item_id: &updated.item.id, offset, text };
                }
                self.hold(&updated.item);
            }
            ThreadEvent::ItemCompleted(completed) => {
                let _finished = self.held.remove(&completed.item.id);
            }
            ThreadEvent::TurnCompleted(_) | ThreadEvent::TurnFailed(_) | ThreadEvent::TurnBlocked(_) => {
                self.held.clear();
            }
            _ => {}
        }
        TextDelivery::Event
    }

    /// Record a delta and return the part that extends the client's text, as
    /// its offset and text. `None` means the client cannot use it: the text is
    /// already there, or an earlier delta is missing.
    pub fn extend<'a>(&mut self, item_id: &str, offset: usize, delta: &'a str) -> Option<(usize, &'a str)> {
        let held = self.held.get_mut(item_id)?;
        let start = held.text.len();
        let fresh = delta.get(start.checked_sub(offset)?..).filter(|fresh| !fresh.is_empty())?;
        held.text.push_str(fresh);
        Some((start, fresh))
    }

    /// Text `item` adds to what the client holds, or `None` when the client
    /// needs the whole snapshot.
    fn suffix<'a>(&mut self, item: &'a ThreadItem) -> Option<(usize, &'a str)> {
        let text = streamed_text(item)?;
        let held = self.held.get_mut(&item.id)?;
        if text.len() >= held.snapshot.saturating_mul(2) || held.stage.as_deref() != stage(item) {
            return None;
        }
        let fresh = text.strip_prefix(held.text.as_str())?;
        let offset = held.text.len();
        held.text.push_str(fresh);
        Some((offset, fresh))
    }

    fn hold(&mut self, item: &ThreadItem) {
        if let Some(text) = streamed_text(item) {
            let held = HeldText {
                text: text.clone(),
                stage: stage(item).map(str::to_owned),
                snapshot: text.len(),
            };
            let _previous = self.held.insert(item.id.clone(), held);
        }
    }
}

fn stage(item: &ThreadItem) -> Option<&str> {
    match &item.details {
        ThreadItemDetails::Reasoning(reasoning) => reasoning.stage.as_deref(),
        _ => None,
    }
}
