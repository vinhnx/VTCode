//! What a parked thread does, followed from its events.

use super::*;

/// What other surfaces show about a parked thread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in super::super) struct LaneProgress {
    pub(super) running: bool,
    /// The turn that runs. A late status of an earlier turn must not end it.
    pub(super) turn: Option<String>,
    /// Prompts that wait for the running turn.
    pub(super) queued: usize,
    /// Agents and commands that outlive the turn.
    pub(super) background: bool,
    /// The agent continues by itself while a goal is active.
    pub(super) goal_active: bool,
    pub(super) attention: Option<protocol::SessionAttentionKind>,
    /// A prompt went out and the service has not answered yet.
    pub(super) submitting: bool,
    /// The service did not take a prompt. The replay gives it back as a draft.
    pub(super) unsent: bool,
}

impl LaneProgress {
    /// Whether stopping the service would lose work.
    pub(super) fn holds_work(&self) -> bool {
        self.running
            || self.queued > 0
            || self.background
            || self.goal_active
            || self.attention == Some(protocol::SessionAttentionKind::AwaitingInput)
    }

    /// Follow one event, and say what the user should hear about it.
    pub(super) fn observe(&mut self, event: &BackendEvent) -> Option<BackgroundAgentActivity> {
        use protocol::SessionAttentionKind;
        match event {
            BackendEvent::ThreadEvent(notification) => match notification.event.event() {
                ThreadEvent::TurnStarted(_) => {
                    self.running = true;
                    self.turn = notification.turn_id.clone();
                    self.submitting = false;
                    self.attention = None;
                    None
                }
                ThreadEvent::TurnCompleted(_) => {
                    let finished = std::mem::take(&mut self.running);
                    self.attention = None;
                    finished.then_some(BackgroundAgentActivity::Completed)
                }
                ThreadEvent::TurnFailed(_) => {
                    let finished = std::mem::take(&mut self.running);
                    self.attention = Some(SessionAttentionKind::Failed);
                    finished.then_some(BackgroundAgentActivity::NeedsAttention)
                }
                ThreadEvent::TurnBlocked(_) => {
                    let finished = std::mem::take(&mut self.running);
                    self.attention = Some(SessionAttentionKind::Blocked);
                    finished.then_some(BackgroundAgentActivity::NeedsAttention)
                }
                ThreadEvent::GoalUpdated(update) => {
                    self.goal_active = update
                        .goal
                        .as_ref()
                        .is_some_and(|goal| goal.state == vtcode_exec_events::goal::GoalState::Active);
                    None
                }
                _ => None,
            },
            BackendEvent::TurnStatus(status) => self.observe_status(status),
            BackendEvent::TurnBlockedByStartupInteraction { .. } => {
                self.running = false;
                self.submitting = false;
                self.unsent = true;
                None
            }
            BackendEvent::TurnQueueStatus(status) => {
                if let Ok(status) = serde_json::from_value::<protocol::TurnQueueStatus>(status.clone()) {
                    self.queued = status.queue_depth;
                }
                None
            }
            BackendEvent::Subagents(changed) => {
                self.background = changed.entries.iter().any(|entry| entry.state.is_live());
                None
            }
            BackendEvent::Interaction(interaction) => {
                let news = self.attention != Some(SessionAttentionKind::AwaitingInput);
                self.attention = Some(SessionAttentionKind::AwaitingInput);
                news.then(|| super::super::super::notifications::activity_for_interaction_kind(interaction.kind))
            }
            BackendEvent::InteractionResponded { error: None, .. } => {
                self.attention = None;
                None
            }
            BackendEvent::Response { method, result, error } if method == protocol::method::TURN_SUBMIT => {
                let starting = std::mem::take(&mut self.submitting);
                if error.is_none() {
                    let accepted = result
                        .as_ref()
                        .and_then(|result| serde_json::from_value::<protocol::TurnAccepted>(result.clone()).ok())
                        .filter(|accepted| !accepted.queued && !accepted.turn_id.is_empty());
                    if starting && let Some(accepted) = accepted {
                        self.turn = Some(accepted.turn_id);
                    }
                    return None;
                }
                self.unsent = true;
                if starting {
                    // The turn counted as running from the moment it was sent.
                    self.running = false;
                } else {
                    self.queued = self.queued.saturating_sub(1);
                }
                self.attention = Some(SessionAttentionKind::Failed);
                Some(BackgroundAgentActivity::NeedsAttention)
            }
            BackendEvent::Exited { .. } | BackendEvent::LaunchFailed(_) => {
                // The replay gives back the prompt that was on its way.
                self.unsent |= std::mem::take(&mut self.submitting);
                if !self.holds_work() {
                    return None;
                }
                *self = Self {
                    attention: Some(SessionAttentionKind::Failed),
                    unsent: self.unsent,
                    ..Self::default()
                };
                Some(BackgroundAgentActivity::ServiceDisconnected)
            }
            _ => None,
        }
    }

    fn observe_status(&mut self, status: &Value) -> Option<BackgroundAgentActivity> {
        let flag = |key: &str| status.get(key).and_then(Value::as_bool) == Some(true);
        let label = status.get(keys::STATUS).and_then(Value::as_str).unwrap_or_default();
        let turn = status.get(keys::TURN_ID).and_then(Value::as_str);
        if label.eq_ignore_ascii_case(tool_status::RUNNING) {
            self.running = true;
            self.turn = turn.map(str::to_owned);
            return None;
        }
        // A runtime that had to be aborted sends no other end of its turn.
        let failed = label.eq_ignore_ascii_case(tool_status::FAILED) && turn.is_some() && turn == self.turn.as_deref();
        let refused = flag(keys::SETTLED) && flag(keys::RESTORE_DRAFT);
        if !failed && !flag(keys::SETTLED) {
            return None;
        }
        self.unsent |= refused;
        self.submitting = false;
        self.turn = None;
        let finished = std::mem::take(&mut self.running);
        if !failed && !refused {
            return None;
        }
        self.attention = Some(protocol::SessionAttentionKind::Failed);
        finished.then_some(BackgroundAgentActivity::NeedsAttention)
    }
}
