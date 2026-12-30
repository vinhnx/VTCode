//! Where each TUI event goes, decided while the click is handled.
//!
//! The interaction loop reads the session channel only between turns. An event
//! that it owns therefore waits for the running turn to end, which looks like a
//! hung UI. Everything that can run beside a turn leaves here for a task that
//! is always awake: the live action lane, the settings task, or the file-open
//! coordinator. The match has no wildcard, so a new event must pick a route.

use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedSender;
use vtcode_core::core::agent::steering::{FollowUpSteer, SteeringMessage};
use vtcode_ui::tui::app::{EventDisposition, InlineEvent, InlineEventCallback, SubmittedInput, TransientEvent};

use super::EditorOpenDispatcher;
use super::shell::SharedExecSessions;
use super::ui::{BackgroundWatchSender, LiveAction};
use crate::agent::runloop::slash_commands::{SubprocessManagerAction, parse_live_slash_command};
use crate::agent::runloop::unified::inline_events::EVIDENCE_LINK_PREFIX;
use crate::agent::runloop::unified::state::{CtrlCState, steer_seq_from_entry_id};
use crate::agent::runloop::unified::stop_requests::request_local_cancel;

pub(crate) struct SessionEventRoutes {
    pub(crate) state: Arc<CtrlCState>,
    pub(crate) notify: Arc<Notify>,
    pub(crate) steering: Option<UnboundedSender<SteeringMessage>>,
    pub(crate) settings: UnboundedSender<InlineEvent>,
    pub(crate) live: UnboundedSender<LiveAction>,
    pub(crate) editor_open: Arc<EditorOpenDispatcher>,
    pub(crate) workspace: PathBuf,
    pub(crate) exec_sessions: SharedExecSessions,
    pub(crate) background_watch: BackgroundWatchSender,
}

impl SessionEventRoutes {
    pub(crate) fn into_callback(self) -> InlineEventCallback {
        Arc::new(move |event| self.route(event))
    }

    /// Runs on the TUI thread: it must not block or await.
    fn route(&self, event: &InlineEvent) -> EventDisposition {
        match event {
            InlineEvent::Submit(input) => match self.live_slash_command(input) {
                Some(disposition) => disposition,
                None => self.note_new_submission(),
            },
            InlineEvent::QueueSubmit(_) => self.note_new_submission(),
            InlineEvent::Steer(input) => {
                self.steer(event, input);
                EventDisposition::Forward
            }
            InlineEvent::GoalCommand(_) => {
                self.to_settings(event.clone());
                EventDisposition::Forward
            }
            InlineEvent::EditQueue { entry_id, text, target_is_steer } => {
                // Tombstone steer-row edits at send time: the between-turns
                // poll that drains this event runs after the current turn,
                // but the mid-turn steering boundary applies intents during
                // the turn. The callback thread is the same one that
                // registers steers in submission order, so identity (ack id)
                // or newest-matching-steer routing is exact here. The event
                // still forwards; the poll-side handler is idempotent.
                if *target_is_steer {
                    let seq = entry_id
                        .as_deref()
                        .and_then(steer_seq_from_entry_id)
                        .or_else(|| self.state.newest_pending_steer(text).map(|(seq, _)| seq));
                    if let Some(seq) = seq {
                        self.state.cancel_pending_steer(seq, text);
                    }
                } else if let Some(entry_id) = entry_id {
                    self.state.forget_queue_entry(entry_id);
                }
                EventDisposition::Forward
            }
            InlineEvent::ClearQueue => {
                // Steers are cancelled only here: one that is sent after the
                // clear must survive when the poll drains this event.
                self.state.discard_visible_queue();
                EventDisposition::Forward
            }
            InlineEvent::Transient(TransientEvent::Submitted(_) | TransientEvent::Cancelled) => {
                // Queued as well, an answer to a dialog of the settings task
                // would reach a later prompt. A prompt's own answer is not the
                // settings task's business.
                let turn_active = self.state.is_turn_active();
                let answers_dialog =
                    self.state.is_mid_turn_dialog_open() || (turn_active && self.state.is_settings_dialog_open());
                if (answers_dialog || !self.state.is_prompt_open()) && self.to_settings(event.clone()) && answers_dialog
                {
                    EventDisposition::Consumed
                } else {
                    EventDisposition::Forward
                }
            }
            // Ctrl+C at the open quit dialog is the documented "quit now" escape,
            // not a cancel of whatever runs behind the dialog.
            InlineEvent::Interrupt | InlineEvent::Exit if self.state.is_quit_dialog_open() => {
                self.state.force_quit();
                self.notify.notify_one();
                self.to_settings(InlineEvent::Exit);
                EventDisposition::Forward
            }
            InlineEvent::Interrupt => {
                request_local_cancel(&self.state, &self.notify);
                // An open link dialog closes with the turn.
                self.to_settings(InlineEvent::Interrupt);
                EventDisposition::Forward
            }
            InlineEvent::Exit => {
                // Ordinary interactive quit: record the reversible intent
                // and wake waiters; the runloop confirms against live work
                // before committing the terminal exit latch. Host-forced
                // shutdown uses `fire_exit_signal` and still latches.
                let _ = self.state.request_quit_intent();
                self.notify.notify_one();
                // While a turn runs, the settings task shows the dialog.
                self.to_settings(InlineEvent::Exit);
                EventDisposition::Forward
            }
            InlineEvent::Pause => self.send_steering(SteeringMessage::Pause),
            InlineEvent::Resume => self.send_steering(SteeringMessage::Resume),
            // Served by the background transcript feeder.
            InlineEvent::WatchBackgroundTranscript(target) => {
                self.background_watch.send_replace(target.clone());
                EventDisposition::Consumed
            }
            InlineEvent::BackgroundOperation => {
                // The manager is attached after the first paint. Until then no
                // command can run.
                let Some(exec_sessions) = self.exec_sessions.get() else {
                    return EventDisposition::Forward;
                };
                let _ = exec_sessions.request_foreground_background();
                self.run(match exec_sessions.take_background_shortcut_result() {
                    Some(result) => LiveAction::ReportBackground(result),
                    None => LiveAction::Subprocess(SubprocessManagerAction::ToggleDefault),
                })
            }
            InlineEvent::ExecSessionAction { id, action } => {
                self.run(LiveAction::ExecSession { id: id.clone(), action: *action })
            }
            InlineEvent::ForceCancelPtySession => self.run(LiveAction::ForceCancel),
            InlineEvent::OpenFileInEditor(path) => {
                if self.editor_open.try_open(path, &self.workspace) {
                    EventDisposition::Consumed
                } else {
                    EventDisposition::Forward
                }
            }
            InlineEvent::OpenToolOutputInEditor(text) => self.run(LiveAction::OpenToolOutput(text.clone())),
            InlineEvent::OpenToolOutputScrollback(text) => self.run(LiveAction::ScrollToolOutput(text.clone())),
            InlineEvent::LaunchEditor { draft } => self.run(LiveAction::EditDraft(draft.clone())),
            InlineEvent::OpenUrl(url) => {
                if let Some(reference) = url.strip_prefix(EVIDENCE_LINK_PREFIX) {
                    self.run(LiveAction::ReviewEvidence(reference.to_owned()))
                } else if self.state.is_turn_active() && self.to_settings(event.clone()) {
                    EventDisposition::Consumed
                } else {
                    EventDisposition::Forward
                }
            }
            InlineEvent::ToggleToolDisplayMode if self.state.is_turn_active() => {
                self.run(LiveAction::ToggleToolDisplayMode)
            }
            InlineEvent::RequestInlinePromptSuggestion(_) if self.state.is_turn_active() => {
                self.run(LiveAction::Notice("Prompt suggestions are available when this turn ends."))
            }
            // The agent of a running turn cannot change, so the switch waits.
            InlineEvent::CyclePrimaryAgent | InlineEvent::SelectPrimaryAgent { .. } if self.state.is_turn_active() => {
                let _ = self.run(LiveAction::Notice("The agent switches when this turn ends."));
                EventDisposition::Forward
            }
            // Between turns the interaction loop is awake and owns the state
            // that these need.
            InlineEvent::ToggleToolDisplayMode
            | InlineEvent::RequestInlinePromptSuggestion(_)
            | InlineEvent::CyclePrimaryAgent
            | InlineEvent::SelectPrimaryAgent { .. } => EventDisposition::Forward,
            // Queue bookkeeping for the next turn, a prompt that is waiting for
            // its own answer, and events that hosts ignore.
            InlineEvent::WebmcpSubmit(_)
            | InlineEvent::ProcessLatestQueued
            | InlineEvent::RejectedSteerFallback { .. }
            | InlineEvent::Transient(_)
            | InlineEvent::Cancel
            | InlineEvent::ScrollLineUp
            | InlineEvent::ScrollLineDown
            | InlineEvent::ScrollPageUp
            | InlineEvent::ScrollPageDown
            | InlineEvent::JumpToLastChange
            | InlineEvent::FileSelected(_)
            | InlineEvent::HistoryPrevious
            | InlineEvent::HistoryNext => EventDisposition::Forward,
        }
    }

    fn run(&self, action: LiveAction) -> EventDisposition {
        if self.live.send(action).is_ok() {
            EventDisposition::Consumed
        } else {
            EventDisposition::Forward
        }
    }

    fn to_settings(&self, event: InlineEvent) -> bool {
        self.settings.send(event).is_ok()
    }

    fn send_steering(&self, message: SteeringMessage) -> EventDisposition {
        if let Some(sender) = self.steering.as_ref() {
            let _ = sender.send(message);
        }
        EventDisposition::Forward
    }

    fn note_new_submission(&self) -> EventDisposition {
        if self.state.reset_handled_cancel() {
            self.notify.notify_one();
        }
        EventDisposition::Forward
    }

    /// The TUI submits a slash command for some clicks and keys. Typed text
    /// steers or queues during a turn, so a submission then is one of those,
    /// unless a prompt is open: its free-text answer may start with a slash.
    fn live_slash_command(&self, input: &SubmittedInput) -> Option<EventDisposition> {
        if !self.state.is_turn_active() || self.state.is_prompt_open() {
            return None;
        }
        match input.slash_command_name()? {
            "model" => self
                .to_settings(InlineEvent::Steer(input.clone()))
                .then_some(EventDisposition::Consumed),
            "copy" => Some(self.run(LiveAction::Notice("Copy is available when this turn ends."))),
            _ => parse_live_slash_command(&input.text).map(|command| self.run(LiveAction::Slash(command))),
        }
    }

    fn steer(&self, event: &InlineEvent, input: &SubmittedInput) {
        if input.slash_command_name() == Some("model") {
            self.to_settings(event.clone());
            return;
        }
        // Hand text-only steers to the live steering channel with a
        // per-message receipt. Registering first assigns the stable seq
        // stamped onto the steer as its client id, so the visible
        // pending row can retire by identity when the intent is applied
        // after the current tool call. The runloop parks the receipt
        // until the runtime reports acceptance; a rejection (or a
        // dropped receipt on turn replacement) routes it through the
        // ordinary queue once. Without a live channel or turn nothing is
        // registered, so the runloop queues the message directly
        // instead of dropping it.
        let Some(sender) = self.steering.as_ref().filter(|_| !input.has_attachments()) else {
            return;
        };
        self.state.hand_off_steer(|| {
            let (mut steer, receipt) = FollowUpSteer::channel(input.text.clone());
            let seq = self.state.register_pending_steer(receipt, input.clone());
            // Seq 0 means the registry is at its bound: skip the live
            // handoff entirely. The Steer event still reaches the
            // runloop watcher, finds no pairing, and queues the
            // message once through the ordinary path.
            if seq != 0 {
                steer.client_id = Some(seq);
                if sender.send(SteeringMessage::FollowUpInput(steer)).is_err() {
                    self.state.unregister_pending_steer(seq);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests;
