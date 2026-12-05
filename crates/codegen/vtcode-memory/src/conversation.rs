//! User-facing conversation derived from a session event log.
//!
//! The event log records everything a turn did: commentary, tool calls, and
//! posts. The conversation keeps only what was said to and by the user, one
//! turn at a time:
//!
//! 1. The turn's goal (`TurnStarted.context.goal`) becomes a user entry.
//! 2. Every completed `message_user` post (`UserMessage` item) becomes an agent
//!    entry, in recorded order.
//! 3. A turn without posts falls back to the agent message named by
//!    `TurnCompleted.final_response_item_id`, then to the turn's last agent
//!    message. Other agent messages are commentary and are left out.
//!
//! A turn that failed, was blocked, or was cut off by the end of the log uses
//! the same rules, but its fallback answer is not marked final. The model is
//! computed on demand from one ordered snapshot; `revision` changes whenever
//! the retained records do.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use vtcode_exec_events::{ThreadEvent, ThreadItemDetails, VersionedThreadEvent};

use crate::explanation::hex;
use crate::{SessionEventLog, SessionStoreError};

/// Who an entry is attributed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationRole {
    /// The person driving the session.
    User,
    /// The agent, through a post or its closing answer.
    Agent,
}

/// One message in the user-facing conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationEntry {
    /// Who said it.
    pub role: ConversationRole,
    /// Markdown text as recorded.
    pub text: String,
    /// Whether this agent entry is the turn's closing answer.
    pub is_final: bool,
    /// Turn the entry belongs to, when the log recorded one.
    pub turn_id: Option<String>,
    /// Thread item id of an agent entry; `None` for user entries.
    pub item_id: Option<String>,
}

/// The conversation projected from one retained snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationModel {
    /// Session the log belongs to.
    pub session_id: String,
    /// SHA-256 over the retained records, in order.
    pub revision: String,
    /// Entries in recorded order.
    pub entries: Vec<ConversationEntry>,
    /// Records that could not be decoded and were skipped.
    pub malformed_records: usize,
}

/// Project the user-facing conversation from `log`.
pub fn query_conversation(log: &SessionEventLog) -> Result<ConversationModel, SessionStoreError> {
    let mut reducer = Reducer::default();
    let mut revision = Sha256::new();
    let mut malformed_records = 0;
    let manifest = log.visit_snapshot(|_, bytes| {
        revision.update(bytes);
        match serde_json::from_slice::<VersionedThreadEvent>(bytes) {
            Ok(event) => reducer.push(event.into_event()),
            Err(_) => malformed_records += 1,
        }
    })?;
    Ok(ConversationModel {
        session_id: manifest.session_id,
        revision: hex(&revision.finalize()),
        entries: reducer.finish(),
        malformed_records,
    })
}

#[derive(Default)]
struct TurnState {
    turn_id: Option<String>,
    /// Completed agent messages as (item id, text).
    agent_messages: Vec<(String, String)>,
    /// Completed posts as (item id, text, is_final).
    posts: Vec<(String, String, bool)>,
}

#[derive(Default)]
struct Reducer {
    entries: Vec<ConversationEntry>,
    turn: Option<TurnState>,
}

/// How a turn ended, which decides its fallback answer.
enum TurnEnd {
    Completed { final_response_item_id: Option<String> },
    Unfinished,
}

impl Reducer {
    fn push(&mut self, event: ThreadEvent) {
        match event {
            ThreadEvent::TurnStarted(started) => {
                self.close_turn(TurnEnd::Unfinished);
                let context = started.context;
                let turn_id = context.as_ref().map(|context| context.turn_id.clone());
                if let Some(goal) = context.and_then(|context| context.goal)
                    && !goal.trim().is_empty()
                {
                    self.entries.push(ConversationEntry {
                        role: ConversationRole::User,
                        text: goal,
                        is_final: false,
                        turn_id: turn_id.clone(),
                        item_id: None,
                    });
                }
                self.turn = Some(TurnState { turn_id, ..TurnState::default() });
            }
            ThreadEvent::ItemCompleted(completed) => {
                let item = completed.item;
                let turn = self.turn.get_or_insert_with(TurnState::default);
                match item.details {
                    ThreadItemDetails::AgentMessage(message) => turn.agent_messages.push((item.id, message.text)),
                    ThreadItemDetails::UserMessage(post) => turn.posts.push((item.id, post.text, post.is_final)),
                    _ => {}
                }
            }
            ThreadEvent::TurnCompleted(completed) => self.close_turn(TurnEnd::Completed {
                final_response_item_id: completed.final_response_item_id.map(|id| *id),
            }),
            ThreadEvent::TurnFailed(_) | ThreadEvent::TurnBlocked(_) => self.close_turn(TurnEnd::Unfinished),
            _ => {}
        }
    }

    fn close_turn(&mut self, end: TurnEnd) {
        let Some(turn) = self.turn.take() else {
            return;
        };
        if !turn.posts.is_empty() {
            let turn_id = turn.turn_id;
            self.entries
                .extend(turn.posts.into_iter().map(|(item_id, text, is_final)| ConversationEntry {
                    role: ConversationRole::Agent,
                    text,
                    is_final,
                    turn_id: turn_id.clone(),
                    item_id: Some(item_id),
                }));
            return;
        }
        let (named, is_final) = match end {
            TurnEnd::Completed { final_response_item_id } => (final_response_item_id, true),
            TurnEnd::Unfinished => (None, false),
        };
        let mut messages = turn.agent_messages;
        let index = named
            .and_then(|id| messages.iter().position(|(item_id, _)| *item_id == id))
            .or_else(|| messages.len().checked_sub(1));
        if let Some(index) = index {
            let (item_id, text) = messages.swap_remove(index);
            self.entries.push(ConversationEntry {
                role: ConversationRole::Agent,
                text,
                is_final,
                turn_id: turn.turn_id,
                item_id: Some(item_id),
            });
        }
    }

    fn finish(mut self) -> Vec<ConversationEntry> {
        self.close_turn(TurnEnd::Unfinished);
        self.entries
    }
}

#[cfg(test)]
mod tests;
