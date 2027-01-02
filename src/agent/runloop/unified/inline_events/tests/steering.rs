//! Steers that reach the idle loop: delivered ones stay out of the queue, the
//! others join it exactly once, and an edited row never runs.

use vtcode_core::core::agent::steering::{FollowUpSteer, SteerOutcome, SteerRejection};
use vtcode_ui::tui::app::{ContentPart, SubmittedInput};

use super::*;
use crate::agent::runloop::unified::state::{CtrlCState, steer_entry_id};

/// Register a live steer as the UI callback does.
fn register(state: &CtrlCState, text: &str) -> (u64, FollowUpSteer) {
    let (steer, receipt) = FollowUpSteer::channel(text.to_string());
    (state.register_pending_steer(receipt, text.into()), steer)
}

fn accept(steer: FollowUpSteer) {
    steer.resolve(SteerOutcome::Accepted { intent_id: "intent".to_string() });
}

fn steer(text: &str) -> InlineEvent {
    InlineEvent::Steer(text.into())
}

fn edit(entry_id: Option<&str>, text: &str, target_is_steer: bool) -> InlineEvent {
    InlineEvent::EditQueue {
        entry_id: entry_id.map(str::to_owned),
        text: text.into(),
        target_is_steer,
    }
}

fn rows(state: &CtrlCState) -> Vec<String> {
    state
        .pending_steer_snapshots()
        .into_iter()
        .map(|(_, entry)| entry.label)
        .collect()
}

/// Give the task that waits for the receipt time to run.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(20)).await;
}

#[tokio::test]
async fn a_steer_without_a_turn_is_queued() {
    let mut idle = Idle::new().await;
    for event in [
        InlineEvent::Pause,
        InlineEvent::Resume,
        steer("keep going"),
        InlineEvent::GoalCommand("/goal status".into()),
    ] {
        idle.absorb(event).await;
    }
    assert_eq!(idle.queued(), ["keep going"]);
}

/// A burst is delivered before the run loop drains the first event.
#[tokio::test]
async fn delivered_steers_are_not_queued_again() {
    let mut idle = Idle::new().await;
    let delivered = ["steer one", "steer two"];
    for text in delivered {
        accept(register(&idle.ctrl_c_state, text).1);
    }
    for text in delivered {
        idle.absorb(steer(text)).await;
    }
    assert!(idle.queued().is_empty());

    idle.absorb(steer("needs queue")).await;
    assert_eq!(idle.queued(), ["needs queue"]);
}

#[tokio::test]
async fn a_rejected_steer_falls_back_to_the_queue_once() {
    let mut idle = Idle::new().await;
    let (_, live) = register(&idle.ctrl_c_state, "needs fallback");
    live.reject(SteerRejection::QueueFull);
    idle.absorb(steer("needs fallback")).await;
    assert!(idle.queued().is_empty(), "the receipt decides, not the event");

    settle().await;
    assert!(rows(&idle.ctrl_c_state).is_empty(), "the pending row goes before the queue row comes");
    assert!(matches!(idle.poll().await, InlineLoopAction::Continue));
    assert_eq!(idle.queued(), ["needs fallback"]);
    assert_eq!(submitted(idle.poll().await), "needs fallback");
    assert!(idle.queued().is_empty() && !idle.handle.has_deferred_event());
}

#[tokio::test]
async fn a_steer_with_attachments_returns_to_the_composer() {
    let mut idle = Idle::new().await;
    let images = ["first-image", "second-image"].map(|data| ContentPart::image(data, "image/png"));
    let input = SubmittedInput::new("keep going", images.to_vec());
    idle.absorb(InlineEvent::Steer(input.clone())).await;

    let commands: Vec<_> = std::iter::from_fn(|| idle.backing.command_receiver.try_recv().ok()).collect();
    let warning = "Live steering supports text only. Remove image attachments before steering.";
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, InlineCommand::Diagnostic(shown) if shown.summary.contains(warning)))
    );
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, InlineCommand::RestoreInputDraft(draft) if *draft == input))
    );
    assert!(idle.queued().is_empty());
}

/// Acceptance does not retire the row: it stays visible while the steer waits to
/// apply after the current tool call.
#[tokio::test]
async fn an_accepted_steer_stays_visible_until_it_applies() {
    let mut idle = Idle::new().await;
    let (seq, live) = register(&idle.ctrl_c_state, "keep going");
    accept(live);
    idle.absorb(steer("keep going")).await;
    settle().await;
    assert!(idle.queued().is_empty());
    assert_eq!(rows(&idle.ctrl_c_state), ["keep going"]);

    // The event was handled, so that retirement leaves no record to pair.
    assert!(idle.ctrl_c_state.retire_pending_steer_row(seq));
    assert!(rows(&idle.ctrl_c_state).is_empty());
    assert!(idle.ctrl_c_state.take_pending_steer(&"keep going".into()).is_none());
}

/// Events do not drain during a turn, so a steer can apply before its event.
#[tokio::test]
async fn the_event_of_an_applied_steer_ends_silently() {
    let mut idle = Idle::new().await;
    let (seq, live) = register(&idle.ctrl_c_state, "already applied");
    accept(live);
    assert!(idle.ctrl_c_state.retire_pending_steer_row(seq));

    idle.absorb(steer("already applied")).await;
    settle().await;
    assert!(idle.queued().is_empty());
    assert!(!idle.handle.has_deferred_event());
    assert!(idle.ctrl_c_state.take_pending_steer(&"already applied".into()).is_none());
}

#[tokio::test]
async fn a_steer_taken_back_before_its_rejection_does_not_run() {
    let mut idle = Idle::new().await;
    let (seq, live) = register(&idle.ctrl_c_state, "changed mind");
    idle.absorb(steer("changed mind")).await;
    assert!(idle.ctrl_c_state.cancel_pending_steer(seq, "changed mind"));
    assert!(rows(&idle.ctrl_c_state).is_empty());

    live.reject(SteerRejection::TurnClosing);
    settle().await;
    assert!(idle.queued().is_empty());
    assert!(!idle.handle.has_deferred_event());
}

/// The watcher may have deferred the fallback before the edit that takes the
/// message back.
#[tokio::test]
async fn a_deferred_fallback_runs_unless_the_steer_was_taken_back() {
    let mut idle = Idle::new().await;
    let (dropped, _dropped) = register(&idle.ctrl_c_state, "dropped");
    idle.ctrl_c_state.cancel_pending_steer(dropped, "dropped");
    idle.absorb(InlineEvent::RejectedSteerFallback { seq: dropped, input: "dropped".into() })
        .await;
    assert!(idle.queued().is_empty());

    let (kept, _kept) = register(&idle.ctrl_c_state, "kept");
    idle.absorb(InlineEvent::RejectedSteerFallback { seq: kept, input: "kept".into() })
        .await;
    assert_eq!(idle.queued(), ["kept"]);
}

#[tokio::test]
async fn an_edit_takes_back_exactly_its_row() {
    let mut idle = Idle::new().await;
    idle.queue_all(&["queued older"]);
    let (seq, _live) = register(&idle.ctrl_c_state, "steered newer");

    idle.absorb(edit(Some(&steer_entry_id(seq)), "steered newer", true)).await;
    assert!(idle.ctrl_c_state.is_steer_cancelled(seq));
    assert!(rows(&idle.ctrl_c_state).is_empty());
    assert_eq!(idle.queued(), ["queued older"]);

    idle.absorb(edit(None, "queued older", false)).await;
    assert!(idle.queued().is_empty());
}

/// The row with this id ran before the edit arrived. A search by text would take
/// back another message.
#[tokio::test]
async fn an_edit_of_a_row_that_already_ran_changes_nothing() {
    let mut idle = Idle::new().await;
    idle.queue_all(&["same text"]);
    let (seq, _live) = register(&idle.ctrl_c_state, "same text");

    idle.absorb(edit(Some("qe-already-dispatched"), "same text", false)).await;
    assert!(!idle.ctrl_c_state.is_steer_cancelled(seq));
    assert_eq!(rows(&idle.ctrl_c_state).len(), 1);
    assert_eq!(idle.queued(), ["same text"]);
}

/// The steer row is the last one on screen, and only the time at which its event
/// was handled puts it after the queued row with the same text.
#[tokio::test]
async fn an_edit_by_text_takes_the_newest_row() {
    let mut idle = Idle::new().await;
    let (seq, _live) = register(&idle.ctrl_c_state, "same text");
    idle.queue_all(&["same text"]);
    assert!(idle.ctrl_c_state.take_pending_steer(&"same text".into()).is_some());

    idle.absorb(edit(Some("local-qe-optimistic"), "same text", true)).await;
    assert!(idle.ctrl_c_state.is_steer_cancelled(seq));
    assert_eq!(idle.queued(), ["same text"]);
}

#[test]
fn duplicate_text_pending_steers_retire_by_identity_not_text() {
    let state = CtrlCState::new();
    let (_first, first_receipt) = FollowUpSteer::channel("same".into());
    let (_second, second_receipt) = FollowUpSteer::channel("same".into());
    let seq_first = state.register_pending_steer(first_receipt, "same".into());
    let seq_second = state.register_pending_steer(second_receipt, "same".into());
    assert_ne!(seq_first, seq_second);

    // Each Steer event takes the oldest untaken match: two identical
    // submissions pair with the two receipts in order, and a third take
    // finds nothing left to hand out.
    assert_eq!(state.take_pending_steer(&"same".into()).map(|taken| taken.seq), Some(seq_first));
    assert_eq!(state.take_pending_steer(&"same".into()).map(|taken| taken.seq), Some(seq_second));
    assert!(
        state.take_pending_steer(&"same".into()).is_none(),
        "a taken receipt must never be handed to a second watcher"
    );

    assert!(state.remove_pending_steer(seq_first));
    assert_eq!(state.pending_steer_snapshots().len(), 1, "retiring one duplicate must keep the other row");

    // An unrelated Steer event must never steal another row's receipt.
    let (_third, third_receipt) = FollowUpSteer::channel("other".into());
    state.register_pending_steer(third_receipt, "other".into());
    assert!(state.take_pending_steer(&"unrelated".into()).is_none());
}

#[test]
fn same_text_pending_steers_pair_by_full_input_not_text() {
    let state = CtrlCState::new();
    let (_plain, plain_receipt) = FollowUpSteer::channel("same".into());
    let (_batchable, batchable_receipt) = FollowUpSteer::channel("same".into());
    let plain_input: SubmittedInput = "same".into();
    let batchable_input = plain_input.clone().batchable();
    let seq_plain = state.register_pending_steer(plain_receipt, plain_input);
    let seq_batchable = state.register_pending_steer(batchable_receipt, batchable_input.clone());

    // The batchable event must pair with its own receipt even though the
    // plain registration is older and carries the same text.
    assert_eq!(state.take_pending_steer(&batchable_input).map(|taken| taken.seq), Some(seq_batchable));
    assert_eq!(state.take_pending_steer(&"same".into()).map(|taken| taken.seq), Some(seq_plain));
}

#[test]
fn retired_row_keeps_pairing_record_for_its_buffered_event() {
    let state = CtrlCState::new();
    let (steer, receipt) = FollowUpSteer::channel("slow drain".into());
    let seq = state.register_pending_steer(receipt, "slow drain".into());
    steer.resolve(SteerOutcome::Accepted { intent_id: "intent-slow".to_string() });

    // The intent entered history while its Steer event was still buffered:
    // the row leaves the visible list but the entry stays for pairing.
    assert!(state.retire_pending_steer_row(seq));
    assert!(state.pending_steer_snapshots().is_empty());
    assert!(state.newest_pending_steer("slow drain").is_none());

    // The stale event still pairs (instead of falling through to the queue
    // and delivering twice) and completes the record silently.
    let taken = state.take_pending_steer(&"slow drain".into()).expect("stale event must pair");
    assert_eq!(taken.seq, seq);
    assert!(taken.row_retired);
    assert!(state.remove_pending_steer(seq));
    assert!(state.take_pending_steer(&"slow drain".into()).is_none());
}

#[test]
fn turn_prep_abandon_keeps_admitted_taken_and_retired_rows() {
    let state = CtrlCState::new();
    let (_a, receipt_a) = FollowUpSteer::channel("admitted".into());
    let seq_a = state.register_pending_steer(receipt_a, "admitted".into());
    state.mark_pending_steer_accepted(seq_a, "intent-a");
    let (_b, receipt_b) = FollowUpSteer::channel("never admitted".into());
    state.register_pending_steer(receipt_b, "never admitted".into());
    let (_c, receipt_c) = FollowUpSteer::channel("watcher owned".into());
    let _seq_c = state.register_pending_steer(receipt_c, "watcher owned".into());
    assert!(state.take_pending_steer(&"watcher owned".into()).is_some());
    let (_d, receipt_d) = FollowUpSteer::channel("delivered".into());
    let seq_d = state.register_pending_steer(receipt_d, "delivered".into());
    state.retire_pending_steer_row(seq_d);
    // Admitted by the runtime but not yet marked: its Steer event has not
    // drained, so no watcher has recorded an intent id. Turn prep learns
    // about it only from the runtime pending snapshot seqs.
    let (_e, receipt_e) = FollowUpSteer::channel("admitted unmarked".into());
    let seq_e = state.register_pending_steer(receipt_e, "admitted unmarked".into());

    state.abandon_unadmitted_pending_steers(&[seq_e], seq_d);

    // Only the unprocessed, never-admitted row is retired as a pairing
    // record: its event still pairs on drain (row_retired) so the
    // rejection watcher routes it to the queue exactly once.
    let abandoned = state
        .take_pending_steer(&"never admitted".into())
        .expect("abandoned row must remain pair-able for its buffered event");
    assert!(abandoned.row_retired);
    let texts: Vec<String> = state
        .pending_steer_snapshots()
        .into_iter()
        .map(|(_, entry)| entry.label)
        .collect();
    assert_eq!(
        texts,
        vec![
            "admitted".to_string(),
            "watcher owned".to_string(),
            "admitted unmarked".to_string()
        ]
    );
    // The admitted row keeps its receipt for its buffered event, and the
    // retired pairing record is untouched.
    assert_eq!(state.take_pending_steer(&"admitted".into()).map(|taken| taken.seq), Some(seq_a));
    assert_eq!(
        state.take_pending_steer(&"admitted unmarked".into()).map(|taken| taken.seq),
        Some(seq_e),
        "an admitted-but-unmarked row must survive abandonment so its stale event pairs instead of re-queueing"
    );
    assert_eq!(state.take_pending_steer(&"delivered".into()).map(|taken| taken.seq), Some(seq_d));
    // The watcher-owned entry survived (visible in the snapshot above);
    // its receipt stays taken.
    assert!(state.take_pending_steer(&"watcher owned".into()).is_none());
}

#[test]
fn pending_steer_registry_rejects_registration_past_its_bound() {
    let state = CtrlCState::new();
    for _ in 0..vtcode_ui::tui::queue::MAX_QUEUED_INPUTS {
        let (_steer, receipt) = FollowUpSteer::channel("burst".into());
        assert_ne!(state.register_pending_steer(receipt, "burst".into()), 0);
    }
    let (_steer, receipt) = FollowUpSteer::channel("burst".into());
    assert_eq!(
        state.register_pending_steer(receipt, "burst".into()),
        0,
        "seq 0 must signal the caller to skip the live handoff past the bound"
    );
}

#[test]
fn drop_cancelled_pending_intents_removes_tombstoned_steer_before_boundary_pop() {
    let state = CtrlCState::new();
    let mut steering = vtcode_core::core::agent::runtime::RuntimeSteering::default();
    let mut cancelled_steer = FollowUpSteer::new("edited back".to_string());
    cancelled_steer.client_id = Some(41);
    steering
        .admit_follow_up_steer(cancelled_steer)
        .expect("steer should be admitted");
    let mut live_steer = FollowUpSteer::new("still live".to_string());
    live_steer.client_id = Some(42);
    steering.admit_follow_up_steer(live_steer).expect("steer should be admitted");

    state.cancel_pending_steer(41, "edited back");
    state.drop_cancelled_pending_intents(&mut steering);

    let pending = steering.pending_follow_up_intents_snapshot();
    assert_eq!(pending.len(), 1, "only the tombstoned intent is dropped");
    assert_eq!(pending[0].client_id(), Some(42));
}
