//! Polls of the idle loop: what runs next, what waits, and whom a stop belongs to.
//! The order in the event channel decides whether an interrupt belongs to a
//! submitted turn or is settled while idle.

use std::sync::Arc;

use semver::Version;
use tokio::sync::Notify;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::subagents::{SubagentController, SubagentControllerConfig};

use super::*;
use crate::agent::runloop::model_picker::open_picker_for_test;
use crate::agent::runloop::unified::overlay_prompt::{OverlayWaitOutcome, wait_for_overlay_submission};
use crate::agent::runloop::unified::turn::session::interaction_loop::InteractionOutcome;

const LONG: Duration = Duration::from_secs(60);

fn queue_submit(text: &str) -> InlineEvent {
    InlineEvent::QueueSubmit(text.into())
}

#[tokio::test]
async fn an_idle_poll_ends_after_its_wait() {
    let mut idle = Idle::new().await;
    assert!(matches!(idle.poll().await, InlineLoopAction::Continue));
}

#[tokio::test]
async fn a_closed_event_stream_exits_instead_of_spinning() {
    let mut idle = Idle::new().await;
    idle.ui = None;
    let action = idle.poll_for(LONG).await;
    assert!(matches!(action, InlineLoopAction::Outcome(InteractionOutcome::Exit { .. })), "{action:?}");
}

/// The permit is published before the wait starts, so it must be retained.
#[tokio::test]
async fn a_finished_background_command_wakes_the_idle_loop() {
    let mut idle = Idle::new().await;
    let done = Arc::new(Notify::new());
    done.notify_one();
    idle.exec_completion_notify = Some(done);
    assert!(matches!(idle.poll_for(LONG).await, InlineLoopAction::Continue));
}

#[tokio::test]
async fn a_finished_background_agent_wakes_the_idle_loop_when_commands_can_too() {
    let mut idle = Idle::new().await;
    let pty_manager = idle.tool_registry.pty_manager().clone();
    let controller = SubagentController::new(SubagentControllerConfig {
        workspace_root: idle.config.workspace.clone(),
        parent_session_id: "parent".to_string(),
        parent_model: "test-model".to_string(),
        parent_provider: "openai".to_string(),
        parent_reasoning_effort: Default::default(),
        api_key: String::new(),
        vt_cfg: VTCodeConfig::default(),
        depth: 0,
        workspace_gated: false,
        exec_sessions: idle.tool_registry.exec_session_manager(),
        pty_manager,
        managed_background_runtime: false,
    })
    .await
    .expect("controller");
    controller.background_completion_notify().notify_one();
    idle.tool_registry.set_subagent_controller(Arc::new(controller));
    idle.exec_completion_notify = Some(Arc::new(Notify::new()));
    assert!(matches!(idle.poll_for(LONG).await, InlineLoopAction::Continue));
}

#[tokio::test]
async fn an_update_notice_reaches_the_header_and_a_closed_channel_does_not_end_the_wait() {
    let mut idle = Idle::new().await;
    let (updates, receiver) = tokio::sync::mpsc::unbounded_channel();
    idle.startup_update_notice_rx = Some(receiver);
    let updater = crate::updater::Updater::new("0.111.0").expect("updater");
    updates
        .send(updater.notice_for_version(Version::new(0, 113, 0)))
        .expect("send notice");
    drop(updates);

    idle.poll_for(LONG).await;
    assert!(!idle.header_context.highlights.is_empty());

    let wait = Duration::from_millis(50);
    let start = std::time::Instant::now();
    idle.poll_for(wait).await;
    assert!(start.elapsed() >= wait, "a closed channel must not make the loop spin");
}

/// The picker takes the next submission, possibly as an API key. Prompts that
/// wait elsewhere must not reach it, and must survive until it closes.
#[tokio::test]
async fn waiting_prompts_are_held_while_the_model_picker_is_open() {
    let mut idle = Idle::new().await;
    idle.handle
        .defer_event(InlineEvent::WebmcpSubmit("deferred prompt".into()))
        .expect("defer prompt");
    idle.webmcp_prompt_sender
        .try_send("bridge prompt".to_string())
        .expect("bridge prompt");
    idle.queue_all(&["queued prompt"]);
    idle.model_picker_state = Some(open_picker_for_test());

    assert!(matches!(idle.poll().await, InlineLoopAction::Continue), "the picker must not receive a prompt");

    idle.model_picker_state = None;
    assert_eq!(submitted(idle.poll().await), "queued prompt");
    for expected in ["deferred prompt", "bridge prompt"] {
        assert_eq!(submitted_prompt(idle.poll().await), expected);
    }
}

/// A queue preserved across an interrupt must neither absorb the picker's answer
/// nor be released by it.
#[tokio::test]
async fn a_picker_answer_bypasses_a_paused_queue() {
    let mut idle = Idle::new().await;
    idle.queue_all(&["queued prompt"]);
    idle.queue.pause();
    idle.model_picker_state = Some(open_picker_for_test());
    idle.send([InlineEvent::Submit("typed-value".into())]);

    assert_eq!(submitted(idle.poll().await), "typed-value");
    assert_eq!(idle.queued(), ["queued prompt"]);
    assert!(idle.queue.is_paused());
}

/// With the UI gone nothing can answer the picker, so it must not strand deferred
/// input or keep the loop polling a closed channel.
#[tokio::test]
async fn a_closed_event_stream_abandons_the_model_picker() {
    let mut idle = Idle::new().await;
    idle.handle
        .defer_event(InlineEvent::WebmcpSubmit("deferred prompt".into()))
        .expect("defer prompt");
    idle.ui = None;
    idle.model_picker_state = Some(open_picker_for_test());

    assert_eq!(submitted_prompt(idle.poll().await), "deferred prompt");
    assert!(idle.model_picker_state.is_none());
}

#[tokio::test]
async fn an_interrupt_before_a_submission_does_not_cancel_it() {
    let mut idle = Idle::new().await;
    idle.ctrl_c_notice_displayed = true;
    idle.send([InlineEvent::Interrupt, InlineEvent::Submit("next".into())]);
    assert_eq!(submitted(idle.poll().await), "next");
    assert!(idle.admits_turn().await, "a stop pressed before Enter must not cancel the new turn");
}

#[tokio::test]
async fn an_interrupt_after_a_submission_cancels_that_turn() {
    let mut idle = Idle::new().await;
    idle.ctrl_c_notice_displayed = true;
    idle.send([InlineEvent::Submit("next".into()), InlineEvent::Interrupt]);
    assert_eq!(submitted(idle.poll().await), "next");
    assert!(idle.ctrl_c_state.is_cancel_requested(), "a stop pressed after Enter belongs to that turn");
    assert!(!idle.admits_turn().await);
}

/// Ctrl+C inside an idle slash-command picker (e.g. `/rewind`) latches the stop
/// inside the overlay wait; the idle command boundary must settle it.
#[tokio::test]
async fn an_overlay_interrupt_is_settled_at_the_command_boundary() {
    let mut idle = Idle::new().await;
    idle.handle.show_list_modal("Rewind".into(), Vec::new(), Vec::new(), None, None);
    let ui = idle.ui.as_ref().expect("UI");
    ui.send(InlineEvent::Interrupt).expect("send interrupt");
    let s = &mut *idle.backing.session;
    let outcome =
        wait_for_overlay_submission(&s.handle, &mut s.session, &s.ctrl_c_state, &s.ctrl_c_notify, |_| None::<()>)
            .await
            .expect("overlay result");
    assert!(matches!(outcome, OverlayWaitOutcome::Interrupted));
    assert!(!idle.admits_turn().await, "the overlay leaves the stop latched");

    // What the loop does when a command ends without a turn.
    idle.ctrl_c_state.mark_cancel_handled();
    assert!(idle.admits_turn().await);
    assert!(!idle.ctrl_c_state.is_exit_requested());
}

/// The turn consumes the stop before the idle loop polls. The queue that waited
/// for it must pause in sight of the user: it used to run on its own, or to
/// vanish from the screen. A prompt queued during the turn is still in the
/// event channel at that point.
#[tokio::test]
async fn a_stopped_turn_pauses_the_queue_and_keeps_it_on_screen() {
    for (waiting, events) in [
        (&["queued prompt"][..], vec![]),
        (&[], vec![queue_submit("queued prompt")]),
    ] {
        let mut idle = Idle::after_stopped_turn(waiting).await;
        idle.send(events);
        assert!(matches!(idle.poll().await, InlineLoopAction::Continue));
        assert_eq!(idle.queued(), ["queued prompt"]);
        assert!(idle.queue.is_paused());
        let on_screen = std::iter::from_fn(|| idle.backing.command_receiver.try_recv().ok())
            .filter_map(|command| match command {
                InlineCommand::SetQueuedInputs { entries } => Some(entries),
                _ => None,
            })
            .last()
            .expect("the queue is published");
        assert_eq!(on_screen.len(), 1);
        assert_eq!(on_screen[0].label, "queued prompt");

        // The next poll leaves it alone as well.
        assert!(matches!(idle.poll().await, InlineLoopAction::Continue));
        assert_eq!(idle.queued(), ["queued prompt"]);
    }
}

#[tokio::test]
async fn running_the_latest_prompt_resumes_a_paused_queue() {
    let mut idle = Idle::paused(&["first", "second"]).await;
    idle.send([InlineEvent::ProcessLatestQueued]);
    assert_eq!(submitted(idle.poll().await), "second");
    assert_eq!(idle.queued(), ["first"]);
    assert!(!idle.queue.is_paused());
}

#[tokio::test]
async fn a_submission_resumes_a_paused_queue_and_joins_its_back() {
    let mut idle = Idle::paused(&["earlier"]).await;
    idle.send([InlineEvent::Submit("later".into())]);
    assert_eq!(submitted(idle.poll().await), "earlier");
    assert_eq!(idle.queued(), ["later"]);
    assert!(!idle.queue.is_paused());
}

#[tokio::test]
async fn a_slash_command_leaves_a_paused_queue_paused() {
    let mut idle = Idle::paused(&["earlier"]).await;
    idle.send([InlineEvent::Submit("/clear".into())]);
    assert_eq!(submitted(idle.poll().await), "/clear");
    assert_eq!(idle.queued(), ["earlier"]);
    assert!(idle.queue.is_paused());
}

#[tokio::test]
async fn a_queued_prompt_leaves_a_paused_queue_paused() {
    let mut idle = Idle::paused(&["earlier"]).await;
    idle.send([queue_submit("another")]);
    assert!(matches!(idle.poll().await, InlineLoopAction::Continue));
    assert_eq!(idle.queued(), ["earlier", "another"]);
    assert!(idle.queue.is_paused());
}

#[tokio::test]
async fn clearing_the_queue_drops_what_came_before_it_and_keeps_the_rest() {
    let mut idle = Idle::new().await;
    idle.queue_all(&["seeded"]);
    idle.send([
        queue_submit("before"),
        InlineEvent::ClearQueue,
        queue_submit("after"),
        queue_submit("last"),
    ]);
    assert_eq!(submitted(idle.poll().await), "after");
    assert_eq!(idle.queued(), ["last"]);
}

/// An approval dialog reads the event channel during a turn, so it can defer the
/// user's queue changes. They are older than what the channel holds afterwards.
#[tokio::test]
async fn queue_changes_that_a_dialog_deferred_apply_before_newer_ones() {
    let take_back = InlineEvent::EditQueue {
        entry_id: Some("local-1".into()),
        text: "gone".into(),
        target_is_steer: false,
    };
    let cases = [
        ("clear after the dialog", vec![queue_submit("gone")], InlineEvent::ClearQueue, None),
        ("delete after the dialog", vec![queue_submit("gone")], take_back, None),
        (
            "prompt after the clear",
            vec![queue_submit("gone"), InlineEvent::ClearQueue],
            queue_submit("new"),
            Some("new"),
        ),
        ("order of the prompts", vec![queue_submit("first")], queue_submit("second"), Some("first")),
    ];
    for (case, deferred, event, runs) in cases {
        let mut idle = Idle::new().await;
        for event in deferred {
            idle.handle.defer_event(event).expect("defer event");
        }
        idle.send([event]);
        let ran = match idle.poll().await {
            InlineLoopAction::Submit(input) => Some(input.text),
            _ => None,
        };
        assert_eq!(ran.as_deref(), runs, "{case}");
        assert!(!idle.queued().contains(&"gone"), "{case}: {:?}", idle.queued());
    }
}
