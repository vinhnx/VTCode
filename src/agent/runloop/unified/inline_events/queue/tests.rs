use super::*;
use vtcode_ui::tui::app::{ContentPart, InlineCommand};
use vtcode_ui::tui::queue::{QueueEntryKind, QueueEntrySnapshot};

fn queue_of(prompts: &[&str]) -> InputQueue {
    let mut queue = InputQueue::default();
    for prompt in prompts {
        queue.push((*prompt).into(), None);
    }
    queue
}

fn drain(queue: &mut InputQueue) -> Vec<String> {
    std::iter::from_fn(|| queue.take_next())
        .map(|queued| queued.input.text)
        .collect()
}

/// Flush and return the published snapshots and the warnings.
fn flush(queue: &mut InputQueue, steers: &CtrlCState) -> (Vec<Vec<QueueEntrySnapshot>>, Vec<String>) {
    published(|handle| queue.flush(handle, steers))
}

fn published(publish: impl FnOnce(&InlineHandle)) -> (Vec<Vec<QueueEntrySnapshot>>, Vec<String>) {
    let (sender, mut commands) = tokio::sync::mpsc::unbounded_channel();
    publish(&InlineHandle::new_for_tests(sender));
    let (mut snapshots, mut warnings) = (Vec::new(), Vec::new());
    while let Ok(command) = commands.try_recv() {
        match command {
            InlineCommand::SetQueuedInputs { entries } => snapshots.push(entries),
            InlineCommand::Diagnostic(diagnostic) => warnings.push(diagnostic.summary),
            InlineCommand::AppendLine { segments, .. } => {
                warnings.push(segments.into_iter().map(|segment| segment.text).collect());
            }
            _ => {}
        }
    }
    (snapshots, warnings)
}

fn labels(entries: &[QueueEntrySnapshot]) -> Vec<&str> {
    entries.iter().map(|entry| entry.label.as_str()).collect()
}

/// Every prompt is a turn of its own, in order: batchable markers, blank prompts,
/// commands, attachments and agents do not merge or reorder anything.
#[test]
fn prompts_come_out_one_by_one_in_order() {
    let mut queue = InputQueue::default();
    let images = ["first", "second"].map(|data| ContentPart::image(data, "image/png")).to_vec();
    queue.push("plain".into(), Some("planner".to_string()));
    queue.push(SubmittedInput::new("with images", images.clone()), Some("builder".to_string()));
    for text in ["batchable", "   ", "/review check the diff", "last"] {
        queue.push(SubmittedInput::new(text, Vec::new()).batchable(), None);
    }

    let first = queue.take_next().expect("first prompt");
    assert_eq!((first.input.text.as_str(), first.primary_agent.as_deref()), ("plain", Some("planner")));
    let second = queue.take_next().expect("second prompt");
    assert_eq!((second.input.text.as_str(), second.primary_agent.as_deref()), ("with images", Some("builder")));
    assert_eq!(second.input.attachments, images);
    assert_eq!(drain(&mut queue), ["batchable", "   ", "/review check the diff", "last"]);
}

#[test]
fn the_newest_prompt_can_run_first_once() {
    let mut queue = queue_of(&["first", "second", "third"]);
    queue.prefer_latest_next();
    assert_eq!(drain(&mut queue), ["third", "first", "second"]);
}

#[test]
fn a_pause_keeps_the_order_and_forgets_the_promotion() {
    let mut queue = queue_of(&["first", "second"]);
    queue.prefer_latest_next();
    assert_eq!(queue.pause(), 2);
    assert!(queue.is_paused());
    assert_eq!(drain(&mut queue), ["first", "second"]);
    queue.resume();
    assert!(!queue.is_paused());

    assert_eq!(queue.pause(), 0);
    assert!(!queue.is_paused(), "there is nothing to hold");
}

#[test]
fn removing_the_last_paused_prompt_ends_the_pause() {
    let mut queue = queue_of(&["only"]);
    queue.pause();
    queue.remove_text("missing");
    assert!(queue.is_paused() && !queue.is_empty());
    queue.remove_text("only");
    assert!(!queue.is_paused() && queue.is_empty());
}

/// With duplicate texts only the id tells the rows apart.
#[test]
fn an_id_removes_exactly_its_row() {
    let mut queue = queue_of(&["same", "same"]);
    let [first, second] = [0, 1].map(|index| queue.entries[index].entry_id());
    assert!(queue.remove_id(&second));
    assert!(!queue.remove_id(&second));
    assert!(!queue.remove_id("local-qe-unknown"));
    assert_eq!(queue.entries.len(), 1);
    assert_eq!(queue.entries[0].entry_id(), first);
}

#[test]
fn retagging_moves_only_prompts_of_the_previous_agent() {
    let tags = |queue: &InputQueue| -> Vec<Option<String>> {
        queue.entries.iter().map(|entry| entry.primary_agent.clone()).collect()
    };
    let mut queue = InputQueue::default();
    for agent in [Some("Plan"), Some("plan"), Some("Duck"), None] {
        queue.push("prompt".into(), agent.map(str::to_string));
    }
    let before = tags(&queue);
    for (previous, agent) in [("Plan", "  "), ("  ", "Build"), ("Plan", "Plan")] {
        queue.retag(previous, agent);
        assert_eq!(tags(&queue), before, "{previous:?} to {agent:?}");
    }
    queue.retag("Plan", " Build ");
    let build = || Some("Build".to_string());
    assert_eq!(tags(&queue), [build(), build(), Some("Duck".to_string()), None]);
}

#[test]
fn a_flush_publishes_one_snapshot_and_only_after_a_change() {
    let steers = CtrlCState::new();
    let mut queue = queue_of(&["first", "second", "third"]);
    let (snapshots, warnings) = flush(&mut queue, &steers);
    assert_eq!(snapshots.len(), 1);
    assert_eq!(labels(&snapshots[0]), ["first", "second", "third"]);
    assert!(warnings.is_empty(), "{warnings:?}");

    assert!(flush(&mut queue, &steers).0.is_empty());
    queue.remove_text("missing");
    assert_eq!(flush(&mut queue, &steers).0.len(), 1, "a miss clears an orphaned row on screen");
}

/// Neither publisher may clobber the rows of the other.
#[test]
fn pending_steers_and_prompts_share_the_list_in_order() {
    let steers = CtrlCState::new();
    let (_steer, receipt) = vtcode_core::core::agent::steering::FollowUpSteer::channel("steered first".into());
    let seq = steers.register_pending_steer(receipt, "steered first".into());
    let (snapshots, _) = flush(&mut queue_of(&["queued second"]), &steers);
    assert_eq!(labels(&snapshots[0]), ["steered first", "queued second"]);
    assert_eq!(snapshots[0][0].kind, QueueEntryKind::Steer);

    assert!(steers.remove_pending_steer(seq));
    let (snapshots, _) = published(|handle| steers.publish_merged_queued_inputs(handle));
    assert_eq!(labels(&snapshots[0]), ["queued second"]);
}

#[test]
fn a_full_queue_keeps_the_newest_prompts_and_says_so_once() {
    let mut queue = InputQueue::default();
    for index in 0..MAX_QUEUED_INPUTS + 10 {
        queue.push(format!("msg {index}").into(), None);
    }
    let (snapshots, warnings) = flush(&mut queue, &CtrlCState::new());
    assert_eq!(snapshots.len(), 1);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("dropped 10 older queued input(s)"), "{}", warnings[0]);
    assert!(warnings[0].contains(&format!("cap {MAX_QUEUED_INPUTS}")), "{}", warnings[0]);

    let texts = drain(&mut queue);
    assert_eq!(texts.len(), MAX_QUEUED_INPUTS);
    assert_eq!(texts[0], "msg 10");
    assert_eq!(texts.last(), Some(&format!("msg {}", MAX_QUEUED_INPUTS + 9)));
}
