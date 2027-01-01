//! Busy-turn `/goal` execution through the live settings event channel.

use std::sync::Arc;

use anyhow::Result;
use tokio::sync::mpsc;
use vtcode_core::core::agent::steering::{FollowUpSteer, SteerOutcome, SteeringMessage};
use vtcode_desktop_protocol::slash_command::{GoalSlashCommand, GoalSlashCommandParseError, parse_goal_slash_command};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{InlineEvent, InlineHandle, InlineListSelection, SubmittedInput};

use crate::agent::runloop::unified::goal_tracker_view::present_goal_status;
use crate::agent::runloop::unified::state::CtrlCState;
use crate::agent::runloop::unified::stop_requests::{HostGoalHandles, StopHandleSlot, host_goal_handles};
use crate::agent::runloop::unified::turn::session::slash_commands::{
    GOAL_CANCEL_REPLACE_ACTION, GOAL_CONFIRM_REPLACE_ACTION, GoalOverrideConsent, commit_goal_command,
    goal_replacement_needs_confirmation, present_goal_replacement_modal,
};

struct PendingReplacement {
    command: GoalSlashCommand,
    goal_id: String,
}

/// Live goal controls run outside the interaction loop, which does not poll
/// `InlineEvent`s while a model turn is active.
pub(super) struct BusyGoal {
    goal_handles: Option<StopHandleSlot>,
    steering_sender: Option<mpsc::UnboundedSender<SteeringMessage>>,
    ctrl_c_state: Arc<CtrlCState>,
    pending: Option<PendingReplacement>,
}

impl BusyGoal {
    pub(super) fn new(
        goal_handles: Option<StopHandleSlot>,
        steering_sender: Option<mpsc::UnboundedSender<SteeringMessage>>,
        ctrl_c_state: Arc<CtrlCState>,
    ) -> Self {
        Self {
            goal_handles,
            steering_sender,
            ctrl_c_state,
            pending: None,
        }
    }

    pub(super) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }

    pub(super) async fn handle_command(
        &mut self,
        input: SubmittedInput,
        renderer: &mut AnsiRenderer,
        handle: &InlineHandle,
    ) -> Result<()> {
        if input.has_attachments() {
            renderer.line(
                MessageStyle::Warning,
                "Live goal commands support text only. Remove image attachments before using /goal.",
            )?;
            handle.restore_input_draft(input);
            return Ok(());
        }
        if self.pending.is_some() {
            renderer.line(MessageStyle::Info, "Complete or cancel the current goal replacement first.")?;
            return Ok(());
        }
        let Some(arguments) = input.text.trim().strip_prefix("/goal") else {
            return Ok(());
        };
        if !arguments.is_empty() && !arguments.starts_with(char::is_whitespace) {
            return Ok(());
        }
        let command = match parse_goal_slash_command(arguments) {
            Ok(command) => command,
            Err(GoalSlashCommandParseError::InvalidBudget) => {
                anyhow::bail!("invalid budget: expected /goal budget [<tokens>|0 to clear]");
            }
        };
        let goal = self
            .goal_handles
            .as_ref()
            .and_then(host_goal_handles)
            .ok_or_else(|| anyhow::anyhow!("goal state is not ready yet"))?;
        let tracker = goal.tracker.lock().await;
        if matches!(command, GoalSlashCommand::Set { .. }) && goal_replacement_needs_confirmation(&tracker) {
            if !renderer.supports_inline_ui() {
                renderer.line(
                    MessageStyle::Info,
                    "Replacing an unfinished goal needs inline UI confirmation; run `/goal clear` first, then set the new goal.",
                )?;
                return Ok(());
            }
            let goal_id = tracker
                .goal_id()
                .ok_or_else(|| anyhow::anyhow!("active goal has no identity; cannot confirm replacement"))?
                .to_string();
            let current = tracker.objective().unwrap_or("(no objective)").to_string();
            drop(tracker);
            present_goal_replacement_modal(handle, &current, &command)?;
            self.pending = Some(PendingReplacement { command, goal_id });
            return Ok(());
        }
        drop(tracker);
        self.apply_goal(goal, command, GoalOverrideConsent::Unconfirmed, None, renderer, handle)
            .await
    }

    async fn apply_goal(
        &self,
        goal: HostGoalHandles,
        command: GoalSlashCommand,
        consent: GoalOverrideConsent,
        expected_goal_id: Option<&str>,
        renderer: &mut AnsiRenderer,
        handle: &InlineHandle,
    ) -> Result<()> {
        let mut tracker = goal.tracker.lock().await;
        if let Some(expected_id) = expected_goal_id
            && tracker.goal_id().map(str::to_string).as_deref() != Some(expected_id)
        {
            renderer.line(
                MessageStyle::Error,
                "Goal unchanged: the confirmed goal changed; run `/goal` again and confirm the current goal.",
            )?;
            return Ok(());
        }
        let effect = commit_goal_command(
            &mut tracker,
            &command,
            goal.token_total.load(std::sync::atomic::Ordering::Relaxed),
            consent,
        )?;
        let toggles_panel = matches!(command, GoalSlashCommand::Status);
        let mut lines = present_goal_status(&tracker, toggles_panel, effect.lines, effect.status, renderer, handle);
        if effect.mutated
            && let Some(emitter) = &goal.emitter
            && let Err(error) = emitter.emit(tracker.to_goal_updated_event())
        {
            lines.push((MessageStyle::Error, format!("Could not emit goal event: {error:#}")));
        }
        drop(tracker);
        for (style, line) in lines {
            renderer.line(style, &line)?;
        }
        if let Some(prompt) = effect.submit {
            self.steer_prompt(prompt, handle);
        }
        Ok(())
    }

    /// Returns whether this selection belonged to the goal replacement modal.
    pub(super) async fn handle_selection(
        &mut self,
        selection: InlineListSelection,
        renderer: &mut AnsiRenderer,
        handle: &InlineHandle,
    ) -> Result<bool> {
        let Some(pending) = self.pending.take() else {
            return Ok(false);
        };
        handle.close_modal();
        handle.force_redraw();
        let InlineListSelection::ConfigAction(action) = selection else {
            renderer.line(MessageStyle::Info, "Goal unchanged.")?;
            return Ok(true);
        };
        if action == GOAL_CANCEL_REPLACE_ACTION {
            renderer.line(MessageStyle::Info, "Goal unchanged.")?;
            return Ok(true);
        }
        if action != GOAL_CONFIRM_REPLACE_ACTION {
            renderer.line(MessageStyle::Error, "Goal unchanged: unrecognized replacement selection.")?;
            return Ok(true);
        }
        let goal = self
            .goal_handles
            .as_ref()
            .and_then(host_goal_handles)
            .ok_or_else(|| anyhow::anyhow!("goal state is no longer available"))?;
        self.apply_goal(
            goal,
            pending.command,
            GoalOverrideConsent::Confirmed,
            Some(&pending.goal_id),
            renderer,
            handle,
        )
        .await?;
        Ok(true)
    }

    fn steer_prompt(&self, prompt: String, handle: &InlineHandle) {
        let Some(sender) = &self.steering_sender else {
            defer_prompt(prompt, handle);
            return;
        };
        let (steer, receipt) = FollowUpSteer::channel(prompt.clone());
        let sent = self
            .ctrl_c_state
            .hand_off_steer(|| sender.send(SteeringMessage::FollowUpInput(steer)).is_ok());
        if sent != Some(true) {
            defer_prompt(prompt, handle);
            return;
        }
        let handle = handle.clone();
        tokio::spawn(async move {
            if !matches!(receipt.await, Ok(SteerOutcome::Accepted { .. })) {
                defer_prompt(prompt, &handle);
            }
        });
    }
}

fn defer_prompt(prompt: String, handle: &InlineHandle) {
    if let Err(error) = handle.defer_event(InlineEvent::QueueSubmit(prompt.into())) {
        tracing::warn!(%error, "could not queue rejected busy goal prompt");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicI64;
    use vtcode_core::core::agent::steering::SteerRejection;
    use vtcode_memory::GoalTracker;
    use vtcode_ui::tui::app::{InlineCommand, InlineSession};

    use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
    use crate::agent::runloop::unified::stop_requests::{new_stop_handle_slot, publish_goal_handles};
    use crate::agent::runloop::unified::turn::session::slash_commands::SharedGoalTracker;

    struct Fixture {
        _dir: tempfile::TempDir,
        goal: HostGoalHandles,
        slot: StopHandleSlot,
        handle: InlineHandle,
        renderer: AnsiRenderer,
        session: InlineSession,
        commands: mpsc::UnboundedReceiver<InlineCommand>,
        _event_sender: mpsc::UnboundedSender<InlineEvent>,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let tracker: SharedGoalTracker =
            Arc::new(tokio::sync::Mutex::new(GoalTracker::new(dir.path().join("session-1"))));
        let events_path = dir.path().join("events.jsonl");
        let goal = HostGoalHandles {
            tracker,
            token_total: Arc::new(AtomicI64::new(0)),
            emitter: Some(HarnessEventEmitter::new(events_path).unwrap()),
        };
        let slot = new_stop_handle_slot();
        publish_goal_handles(&slot, goal.clone());
        let (command_sender, commands) = mpsc::unbounded_channel();
        let handle = InlineHandle::new_for_tests(command_sender);
        let renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
        let (event_sender, events) = mpsc::unbounded_channel();
        let session = InlineSession { handle: handle.clone(), events, worker: None };
        Fixture {
            _dir: dir,
            goal,
            slot,
            handle,
            renderer,
            session,
            commands,
            _event_sender: event_sender,
        }
    }

    fn confirm() -> InlineListSelection {
        InlineListSelection::ConfigAction(GOAL_CONFIRM_REPLACE_ACTION.to_string())
    }

    fn cancel() -> InlineListSelection {
        InlineListSelection::ConfigAction(GOAL_CANCEL_REPLACE_ACTION.to_string())
    }

    fn steerable_turn() -> Arc<CtrlCState> {
        let state = CtrlCState::new();
        state.open_steering_window();
        Arc::new(state)
    }

    #[tokio::test]
    async fn busy_goal_controls_mutate_persist_and_emit_immediately() {
        let mut fixture = fixture();
        let (steering_tx, mut steering_rx) = mpsc::unbounded_channel();
        let mut goal = BusyGoal::new(Some(fixture.slot.clone()), Some(steering_tx), steerable_turn());

        goal.handle_command("/goal".into(), &mut fixture.renderer, &fixture.handle)
            .await
            .unwrap();
        assert!(!fixture.goal.tracker.lock().await.has_goal());

        goal.handle_command("/goal ship the release".into(), &mut fixture.renderer, &fixture.handle)
            .await
            .unwrap();
        assert_eq!(fixture.goal.tracker.lock().await.objective(), Some("ship the release"));
        assert!(fixture._dir.path().join("session-1/goal/goal.json").exists());
        let SteeringMessage::FollowUpInput(steer) = steering_rx.try_recv().unwrap() else {
            panic!("setting a goal must steer its activation prompt");
        };
        assert!(steer.text.starts_with("ship the release"));
        assert!(steer.text.contains("GOAL ACHIEVED:"));
        assert!(steering_rx.try_recv().is_err());

        goal.handle_command("/goal pause".into(), &mut fixture.renderer, &fixture.handle)
            .await
            .unwrap();
        assert_eq!(fixture.goal.tracker.lock().await.status(), Some(vtcode_memory::GoalStatus::UserPaused));
        goal.handle_command("/goal budget 25".into(), &mut fixture.renderer, &fixture.handle)
            .await
            .unwrap();
        assert_eq!(fixture.goal.tracker.lock().await.token_budget(), Some(25));
        goal.handle_command("/goal clear".into(), &mut fixture.renderer, &fixture.handle)
            .await
            .unwrap();
        assert!(!fixture.goal.tracker.lock().await.has_goal());
        assert!(steering_rx.try_recv().is_err(), "control commands must not start another turn");

        let events = std::fs::read_to_string(fixture._dir.path().join("events.jsonl")).unwrap();
        assert!(events.contains("\"goal.updated\""), "busy mutations must emit goal updates");
    }

    #[tokio::test]
    async fn goal_status_opens_the_panel_instead_of_filling_the_transcript() {
        let mut fixture = fixture();
        let mut goal = BusyGoal::new(Some(fixture.slot.clone()), None, steerable_turn());
        fixture.goal.tracker.lock().await.create_goal(
            "goal-1".into(),
            "Ship it".into(),
            None,
            0,
            "2026-01-01T00:00:00Z".into(),
        );
        let mut run = async |command: &str| {
            goal.handle_command(command.into(), &mut fixture.renderer, &fixture.handle)
                .await
                .unwrap();
            let (mut toggles, mut printed) = (0, Vec::new());
            while let Ok(command) = fixture.commands.try_recv() {
                match command {
                    InlineCommand::ShowTransient { .. } => toggles += 1,
                    InlineCommand::AppendLine { segments, .. } => {
                        printed.push(segments.iter().map(|segment| segment.text.as_str()).collect::<String>());
                    }
                    _ => {}
                }
            }
            (toggles, printed.join("|"))
        };

        assert_eq!(run("/goal").await, (1, String::new()));
        assert_eq!(run("/goal status").await, (1, String::new()));
        let (toggles, printed) = run("/goal pause").await;
        assert_eq!((toggles, printed.trim()), (0, "Goal paused."), "the row shows the rest");
    }

    #[tokio::test]
    async fn attached_goal_input_is_restored_without_mutating_the_goal() {
        let mut fixture = fixture();
        let mut goal = BusyGoal::new(Some(fixture.slot.clone()), None, steerable_turn());
        let attachment = vtcode_commons::ui_protocol::ContentPart::image("aGVsbG8=", "image/png");
        let input = SubmittedInput::new("/goal ship it", vec![attachment.clone()]);

        goal.handle_command(input, &mut fixture.renderer, &fixture.handle)
            .await
            .unwrap();

        assert!(!fixture.goal.tracker.lock().await.has_goal());
        let restored = std::iter::from_fn(|| fixture.commands.try_recv().ok())
            .find_map(|command| match command {
                InlineCommand::RestoreInputDraft(input) => Some(input),
                _ => None,
            })
            .expect("attachment input must be restored to the composer");
        assert_eq!(restored.text, "/goal ship it");
        assert_eq!(restored.attachments, vec![attachment]);
    }

    #[tokio::test]
    async fn rejected_goal_prompt_is_deferred_exactly_once() {
        let mut fixture = fixture();
        let (steering_tx, mut steering_rx) = mpsc::unbounded_channel();
        let mut goal = BusyGoal::new(Some(fixture.slot.clone()), Some(steering_tx), steerable_turn());

        goal.handle_command("/goal ship it".into(), &mut fixture.renderer, &fixture.handle)
            .await
            .unwrap();
        let SteeringMessage::FollowUpInput(steer) = steering_rx.try_recv().unwrap() else {
            panic!("expected activation steer");
        };
        let expected_prompt = steer.text.clone();
        steer.reject(SteerRejection::TurnClosing);

        let event = fixture.session.next_event().await;
        assert!(
            matches!(event, Some(InlineEvent::QueueSubmit(input)) if input.text == expected_prompt),
            "a rejected steer must retain its prompt in the normal queue"
        );
        assert!(!fixture.handle.has_deferred_event(), "the fallback must not enqueue duplicates");
    }

    #[tokio::test]
    async fn replacement_requires_confirmation_and_rejects_stale_consent() {
        let mut fixture = fixture();
        let mut goal = BusyGoal::new(Some(fixture.slot.clone()), None, steerable_turn());
        {
            let mut tracker = fixture.goal.tracker.lock().await;
            tracker.create_goal("goal-1".into(), "original".into(), None, 0, "2026-01-01T00:00:00Z".into());
        }

        goal.handle_command("/goal replacement".into(), &mut fixture.renderer, &fixture.handle)
            .await
            .unwrap();
        assert!(goal.has_pending());
        assert_eq!(fixture.goal.tracker.lock().await.objective(), Some("original"));
        assert!(
            goal.handle_selection(cancel(), &mut fixture.renderer, &fixture.handle)
                .await
                .unwrap()
        );
        assert!(!goal.has_pending());
        assert_eq!(fixture.goal.tracker.lock().await.objective(), Some("original"));

        goal.handle_command("/goal replacement".into(), &mut fixture.renderer, &fixture.handle)
            .await
            .unwrap();
        fixture.goal.tracker.lock().await.create_goal(
            "goal-2".into(),
            "newer goal".into(),
            None,
            0,
            "2026-01-01T00:00:00Z".into(),
        );
        assert!(
            goal.handle_selection(confirm(), &mut fixture.renderer, &fixture.handle)
                .await
                .unwrap()
        );
        assert_eq!(
            fixture.goal.tracker.lock().await.objective(),
            Some("newer goal"),
            "stale confirmation must not replace a different goal"
        );
    }

    #[tokio::test]
    async fn confirmed_replacement_steers_the_new_objective() {
        let mut fixture = fixture();
        let (steering_tx, mut steering_rx) = mpsc::unbounded_channel();
        let mut goal = BusyGoal::new(Some(fixture.slot.clone()), Some(steering_tx), steerable_turn());
        {
            let mut tracker = fixture.goal.tracker.lock().await;
            tracker.create_goal("goal-1".into(), "original".into(), None, 0, "2026-01-01T00:00:00Z".into());
        }
        goal.handle_command("/goal replacement".into(), &mut fixture.renderer, &fixture.handle)
            .await
            .unwrap();
        assert!(
            goal.handle_selection(confirm(), &mut fixture.renderer, &fixture.handle)
                .await
                .unwrap()
        );
        assert_eq!(fixture.goal.tracker.lock().await.objective(), Some("replacement"));
        let SteeringMessage::FollowUpInput(steer) = steering_rx.try_recv().unwrap() else {
            panic!("confirmed replacement must steer the new goal");
        };
        assert!(steer.text.starts_with("replacement"));
        assert!(!fixture.handle.has_deferred_event());
    }
}
