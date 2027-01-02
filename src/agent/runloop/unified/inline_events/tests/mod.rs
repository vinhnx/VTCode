//! Input events against a whole idle [`Session`].

use std::ops::{Deref, DerefMut};
use std::time::Duration;

use tokio::sync::mpsc::UnboundedSender;
use vtcode_ui::tui::app::{
    InlineCommand, InlineEvent, InlineListSelection, TransientEvent, TransientRequest, TransientSubmission,
};

use super::events::process_event;
use super::{InlineLoopAction, poll_input};
use crate::agent::runloop::unified::stop_requests::{await_with_stop, request_local_cancel};
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::turn::turn_processing::test_support::TestTurnProcessingBacking;

mod dialogs;
mod events;
mod idle;
mod steering;

/// An idle session and the sending side of its UI.
struct Idle {
    backing: TestTurnProcessingBacking,
    ui: Option<UnboundedSender<InlineEvent>>,
}

impl Deref for Idle {
    type Target = Session<'static>;

    fn deref(&self) -> &Self::Target {
        &self.backing.session
    }
}

impl DerefMut for Idle {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.backing.session
    }
}

impl Idle {
    async fn new() -> Self {
        let mut backing = TestTurnProcessingBacking::new().await;
        let (ui, events) = tokio::sync::mpsc::unbounded_channel();
        backing.session.session.events = events;
        Self { backing, ui: Some(ui) }
    }

    /// After a turn that the user stopped, with these prompts still waiting.
    async fn after_stopped_turn(waiting: &[&str]) -> Self {
        let mut idle = Self::new().await;
        idle.queue_all(waiting);
        idle.ctrl_c_state.request_local_cancel();
        idle.ctrl_c_state.mark_cancel_handled();
        idle
    }

    /// The same once the idle loop has paused the queue and said so.
    async fn paused(waiting: &[&str]) -> Self {
        let mut idle = Self::after_stopped_turn(waiting).await;
        idle.queue.pause();
        idle.ctrl_c_notice_displayed = true;
        idle
    }

    fn queue_all(&mut self, prompts: &[&str]) {
        for prompt in prompts {
            self.queue.push((*prompt).into(), None);
        }
    }

    /// Send events as the TUI does: an interrupt latches the stop when it is sent.
    fn send(&self, events: impl IntoIterator<Item = InlineEvent>) {
        let ui = self.ui.as_ref().expect("the UI is still there");
        for event in events {
            if matches!(event, InlineEvent::Interrupt) {
                request_local_cancel(&self.ctrl_c_state, &self.ctrl_c_notify);
            }
            ui.send(event).expect("the session reads its events");
        }
    }

    async fn handle(&mut self, event: InlineEvent) -> InlineLoopAction {
        process_event(self, event).await.expect("the event is handled")
    }

    /// Handle an event that leaves the loop nothing to run.
    async fn absorb(&mut self, event: InlineEvent) {
        let action = self.handle(event).await;
        assert!(matches!(action, InlineLoopAction::Continue), "{action:?}");
    }

    async fn select(&mut self, selection: InlineListSelection) -> InlineLoopAction {
        let submission = TransientSubmission::Selection(selection);
        self.handle(InlineEvent::Transient(TransientEvent::Submitted(submission))).await
    }

    async fn select_action(&mut self, action: &str) -> InlineLoopAction {
        self.select(InlineListSelection::ConfigAction(action.to_string())).await
    }

    async fn poll(&mut self) -> InlineLoopAction {
        self.poll_for(Duration::from_millis(5)).await
    }

    async fn poll_for(&mut self, idle_wait: Duration) -> InlineLoopAction {
        tokio::time::timeout(Duration::from_secs(5), poll_input(self, idle_wait))
            .await
            .expect("the poll ends")
            .expect("the poll succeeds")
    }

    fn queued(&self) -> Vec<&str> {
        self.queue.entries.iter().map(|queued| queued.input.text.as_str()).collect()
    }

    /// The next dialog the session showed.
    fn shown(&mut self) -> Option<TransientRequest> {
        std::iter::from_fn(|| self.backing.command_receiver.try_recv().ok()).find_map(|command| match command {
            InlineCommand::ShowTransient { request } => Some(*request),
            _ => None,
        })
    }

    /// Whether the preparation of a turn goes through, or a stop cancels it.
    async fn admits_turn(&self) -> bool {
        await_with_stop(&self.ctrl_c_state, &self.ctrl_c_notify, async {})
            .await
            .is_some()
    }
}

/// The text of composer input that the loop runs.
fn submitted(action: InlineLoopAction) -> String {
    match action {
        InlineLoopAction::Submit(input) => input.text,
        other => panic!("expected a submission, got {other:?}"),
    }
}

/// The text of a prompt that is never read as a command.
fn submitted_prompt(action: InlineLoopAction) -> String {
    match action {
        InlineLoopAction::SubmitPrompt(input) => input.text,
        other => panic!("expected a prompt, got {other:?}"),
    }
}
