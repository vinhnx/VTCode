use super::*;

fn labels(entries: &[vtcode_ui::tui::queue::QueueEntrySnapshot]) -> Vec<&str> {
    entries.iter().map(|entry| entry.label.as_str()).collect()
}

#[test]
fn pushes_drain_in_fifo_order() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    queue.push("first".into(), Some("duck".to_string()));
    queue.push("second".into(), Some("build".to_string()));
    queue.push("third".into(), Some("review".to_string()));

    // The queue is strict FIFO: first queued runs first.
    assert_eq!(queue.take_batched_submission().map(|queued| queued.input.text).as_deref(), Some("first"));
    assert_eq!(queue.take_batched_submission().map(|queued| queued.input.text).as_deref(), Some("second"));
    assert_eq!(queue.take_batched_submission().map(|queued| queued.input.text).as_deref(), Some("third"));
}

#[test]
fn prefer_latest_next_promotes_existing_queue_without_reordering_it() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::from([
        QueuedInput::new("first".into(), Some("duck".to_string())),
        QueuedInput::new("second".into(), Some("build".to_string())),
        QueuedInput::new("third".into(), Some("review".to_string())),
    ]);
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    queue.prefer_latest_next();

    assert_eq!(queue.take_batched_submission().map(|queued| queued.input.text).as_deref(), Some("third"));
    assert_eq!(queue.take_batched_submission().map(|queued| queued.input.text).as_deref(), Some("first"));
    assert_eq!(queue.take_batched_submission().map(|queued| queued.input.text).as_deref(), Some("second"));
}

#[test]
fn take_batched_submission_joins_consecutive_batchable_items() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    for text in ["first", "second", "third"] {
        queue.push(SubmittedInput::new(text, Vec::new()).batchable(), None);
    }

    // The queue is strict FIFO: queued order is preserved inside the batch.
    let batched = queue.take_batched_submission().expect("batched submission");
    assert_eq!(batched.input.text, "first\n\nsecond\n\nthird");
    assert!(queue.take_batched_submission().is_none());
}

#[test]
fn take_batched_submission_stops_at_plain_enter_attachments_or_agent_change() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    queue.push("text one".into(), Some("planner".to_string()));
    queue.push(
        SubmittedInput::new("with image", vec![vtcode_ui::tui::app::ContentPart::image("img", "image/png")]),
        None,
    );
    queue.push(SubmittedInput::new("text two", Vec::new()).batchable(), None);

    // Strict FIFO: the planner-tagged plain-Enter item runs first alone,
    // then the attachment item alone (it stops batching), then the
    // batchable item alone because the queue behind it is already empty.
    let planner_item = queue.take_batched_submission().expect("planner submission");
    assert_eq!(planner_item.input.text, "text one");

    let with_image = queue.take_batched_submission().expect("attachment submission");
    assert_eq!(with_image.input.text, "with image");

    let batched = queue.take_batched_submission().expect("last submission");
    assert_eq!(batched.input.text, "text two");

    assert!(queue.take_batched_submission().is_none());
}

#[test]
fn take_batched_submission_runs_plain_enter_items_as_their_own_turns() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    queue.push(SubmittedInput::new("batch me", Vec::new()).batchable(), None);
    queue.push("plain enter one".into(), None);
    queue.push("plain enter two".into(), None);

    // Strict FIFO: the batchable item runs alone because the plain-Enter
    // item behind it stops the batch, then each plain-Enter item runs as
    // its own turn.
    let first = queue.take_batched_submission().expect("first submission");
    assert_eq!(first.input.text, "batch me");

    let second = queue.take_batched_submission().expect("second submission");
    assert_eq!(second.input.text, "plain enter one");

    let third = queue.take_batched_submission().expect("third submission");
    assert_eq!(third.input.text, "plain enter two");

    assert!(queue.take_batched_submission().is_none());
}

#[test]
fn take_batched_submission_keeps_attachment_head_single() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    queue.push(
        SubmittedInput::new("see image", vec![vtcode_ui::tui::app::ContentPart::image("img", "image/png")]),
        None,
    );
    queue.push(SubmittedInput::new("follow-up", Vec::new()).batchable(), None);

    // The attachment-carrying head must dispatch alone so the image stays
    // associated with its message; the following batchable item may then
    // run alone (nothing else behind it).
    let first = queue.take_batched_submission().expect("attachment head");
    assert_eq!(first.input.text, "see image");
    assert!(first.input.has_attachments());

    let second = queue.take_batched_submission().expect("follow-up");
    assert_eq!(second.input.text, "follow-up");
    assert!(queue.take_batched_submission().is_none());
}

#[test]
fn take_batched_submission_does_not_merge_after_prefer_latest_promotion() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    queue.push(SubmittedInput::new("first", Vec::new()).batchable(), None);
    queue.push(SubmittedInput::new("second", Vec::new()).batchable(), None);
    queue.push(SubmittedInput::new("third", Vec::new()).batchable(), None);

    // Ctrl+Enter with empty input while idle promotes the newest item to
    // run alone NOW; it must not absorb the older items into one batch.
    queue.prefer_latest_next();
    let promoted = queue.take_batched_submission().expect("promoted submission");
    assert_eq!(promoted.input.text, "third");

    // Remaining queue drains in strict FIFO inside one batch.
    let batch = queue.take_batched_submission().expect("remaining batch");
    assert_eq!(batch.input.text, "first\n\nsecond");
    assert!(queue.take_batched_submission().is_none());
}

#[test]
fn take_batched_submission_skips_separator_for_whitespace_items() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    queue.push(SubmittedInput::new("first", Vec::new()).batchable(), None);
    queue.push(SubmittedInput::new("   ", Vec::new()).batchable(), None);
    queue.push(SubmittedInput::new("third", Vec::new()).batchable(), None);

    let batch = queue.take_batched_submission().expect("batch");
    // The whitespace-only item is still its own message: no separator is
    // injected for it, but it must remain distinct from "third".
    assert_eq!(batch.input.text, "first   \n\nthird");
}

#[test]
fn take_batched_submission_caps_batch_size() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    // 100 batchable items must not become one unbounded prompt.
    for i in 0..100 {
        queue.push(SubmittedInput::new(format!("msg {i}"), Vec::new()).batchable(), None);
    }

    let batch = queue.take_batched_submission().expect("batch");
    let item_count = batch.input.text.split("\n\n").count();
    assert!(item_count <= 32, "batch must be capped, got {item_count} items");
    assert!(queue.take_batched_submission().is_some(), "leftover items must still drain");
}

#[test]
fn queued_input_keeps_primary_agent_captured_at_queue_time() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    queue.push("first".into(), Some("planner".to_string()));
    queue.push("second".into(), Some("builder".to_string()));

    let first = queue.take_batched_submission().expect("first queued input");
    assert_eq!(first.input.text, "first");
    assert_eq!(first.primary_agent.as_deref(), Some("planner"));

    let latest = queue.take_batched_submission().expect("second queued input");
    assert_eq!(latest.input.text, "second");
    assert_eq!(latest.primary_agent.as_deref(), Some("builder"));
}

#[test]
fn retag_pending_primary_agent_moves_only_previous_agent_tags() {
    let mut queued_inputs = VecDeque::from([
        QueuedInput::new(SubmittedInput::new("first", Vec::new()).batchable(), Some("Plan".to_string())),
        QueuedInput::new(SubmittedInput::new("second", Vec::new()).batchable(), Some("plan".to_string())),
        QueuedInput::new("duck".into(), Some("Duck".to_string())),
        QueuedInput::new("untagged".into(), None),
    ]);

    assert!(retag_pending_primary_agent(&mut queued_inputs, "Plan", " Build "));
    let tags: Vec<_> = queued_inputs.iter().map(|entry| entry.primary_agent.as_deref()).collect();
    assert_eq!(tags, vec![Some("Build"), Some("Build"), Some("Duck"), None]);
    // Nothing is left under the previous agent, so a repeat is a no-op.
    assert!(!retag_pending_primary_agent(&mut queued_inputs, "Plan", "Build"));

    // Uniform tags let the formerly split entries batch as one turn.
    let mut prefer_latest_once = false;
    let batch = pop_batched_submission(&mut queued_inputs, &mut prefer_latest_once).expect("batch");
    assert_eq!(batch.input.text, "first\n\nsecond");
    assert_eq!(batch.primary_agent.as_deref(), Some("Build"));
}

#[test]
fn retag_pending_primary_agent_ignores_blank_or_unchanged_agents() {
    let mut queued_inputs = VecDeque::from([QueuedInput::new("first".into(), Some("Plan".to_string()))]);

    assert!(!retag_pending_primary_agent(&mut queued_inputs, "Plan", "  "));
    assert!(!retag_pending_primary_agent(&mut queued_inputs, "  ", "Build"));
    assert!(!retag_pending_primary_agent(&mut queued_inputs, "Plan", "Plan"));
    assert_eq!(queued_inputs[0].primary_agent.as_deref(), Some("Plan"));
}

#[test]
fn queued_input_preserves_attachments_in_order() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    let first = vtcode_ui::tui::app::ContentPart::image("first", "image/png");
    let second = vtcode_ui::tui::app::ContentPart::image("second", "image/jpeg");
    queue.push(SubmittedInput::new("see images", vec![first.clone(), second.clone()]), None);

    let queued = queue.take_batched_submission().expect("queued input");
    assert_eq!(queued.input.text, "see images");
    assert_eq!(queued.input.attachments, vec![first, second]);
}

#[test]
fn preserve_on_interrupt_keeps_fifo_and_resets_promotion() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    queue.push("first".into(), None);
    queue.push("second".into(), None);
    queue.prefer_latest_next();

    let preserved = queue.preserve_on_interrupt();
    assert_eq!(preserved, 2);
    assert!(queue.is_paused(), "interrupt preservation pauses auto-dispatch");

    // Promotion reset: oldest dispatches first, not the newest.
    // FIFO order intact after interrupt preservation.
    assert_eq!(queue.take_batched_submission().map(|q| q.input.text).as_deref(), Some("first"));
    assert_eq!(queue.take_batched_submission().map(|q| q.input.text).as_deref(), Some("second"));
    assert!(queue.take_batched_submission().is_none());

    queue.resume();
    assert!(!queue.is_paused());
}

#[test]
fn edit_queued_text_clears_pause_when_preserved_queue_empties() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    queue.push("only".into(), None);
    assert_eq!(queue.preserve_on_interrupt(), 1);
    assert!(queue.is_paused());

    assert!(queue.edit_queued_text("only"));
    assert!(!queue.edit_queued_text("missing"), "an unmatched edit must leave the queue untouched");
    assert!(!queue.is_paused(), "editing out the last preserved entry ends the pause");
}

#[test]
fn edit_entry_id_removes_exactly_the_addressed_row() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    // Duplicate texts: only identity can tell the rows apart.
    queued_inputs.push_back(QueuedInput::new("same".into(), None));
    queued_inputs.push_back(QueuedInput::new("same".into(), None));
    let second_id = queued_inputs.back().expect("two queued rows").entry_id();
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    assert!(queue.edit_entry_id(&second_id));
    assert!(!queue.edit_entry_id(&second_id), "a consumed id must not match the surviving duplicate");
    assert!(!queue.edit_entry_id("local-qe-unknown"), "optimistic local ids never match");
    drop(queue);
    assert_eq!(queued_inputs.len(), 1);
}

#[test]
fn flush_sync_publishes_one_snapshot_after_drain() {
    use vtcode_ui::tui::app::InlineCommand;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    let mut queue =
        InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);

    // Rapid influx: three pushes, no intermediate overlay publishes.
    queue.push("first".into(), None);
    queue.push("second".into(), None);
    queue.push("third".into(), None);
    assert!(rx.try_recv().is_err(), "push must not publish partial overlay snapshots");

    queue.flush_sync();
    match rx.try_recv() {
        Ok(InlineCommand::SetQueuedInputs { entries }) => {
            assert_eq!(labels(&entries), vec!["first", "second", "third"]);
        }
        Ok(_) => panic!("expected SetQueuedInputs snapshot"),
        Err(err) => panic!("expected one SetQueuedInputs snapshot, got {err:?}"),
    }
    assert!(rx.try_recv().is_err(), "flush must publish exactly one snapshot");
}

#[test]
fn flush_sync_merges_pending_steer_rows_with_queue_rows() {
    use std::sync::Arc;

    use vtcode_ui::tui::app::InlineCommand;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let steer_state = Arc::new(CtrlCState::new());
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;

    // A steer submitted before a queued message keeps its earlier
    // position in the merged visible list; neither publisher may
    // clobber the other's rows.
    let (_steer, receipt) = vtcode_core::core::agent::steering::FollowUpSteer::channel("steered first".into());
    let seq = steer_state.register_pending_steer(receipt, "steered first".into());
    {
        let mut queue = InlineQueueState::new(
            &handle,
            &mut queued_inputs,
            &mut prefer_latest_once,
            &mut queue_paused,
            Some(steer_state.clone()),
        );
        queue.push("queued second".into(), None);
        queue.flush_sync();
    }
    match rx.try_recv() {
        Ok(InlineCommand::SetQueuedInputs { entries }) => {
            assert_eq!(labels(&entries), vec!["steered first", "queued second"]);
            assert_eq!(entries[0].kind, vtcode_ui::tui::queue::QueueEntryKind::Steer);
        }
        Ok(_) => panic!("expected SetQueuedInputs snapshot"),
        Err(err) => panic!("expected merged snapshot, got {err:?}"),
    }

    // Retiring the steer and republishing must drop only its row.
    assert!(steer_state.remove_pending_steer(seq));
    steer_state.publish_merged_queued_inputs(&handle);
    match rx.try_recv() {
        Ok(InlineCommand::SetQueuedInputs { entries }) => {
            assert_eq!(labels(&entries), vec!["queued second"]);
        }
        Ok(_) => panic!("expected SetQueuedInputs snapshot"),
        Err(err) => panic!("expected merged snapshot after retirement, got {err:?}"),
    }
}

#[test]
fn push_caps_fifo_and_keeps_newest() {
    use vtcode_ui::tui::app::InlineCommand;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;

    {
        let mut queue =
            InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);
        for index in 0..(MAX_QUEUED_INPUTS + 10) {
            queue.push(format!("msg {index}").into(), None);
        }
        queue.flush_sync();
    }
    assert_eq!(queued_inputs.len(), MAX_QUEUED_INPUTS);
    assert_eq!(queued_inputs.front().map(|q| q.input.text.as_str()), Some("msg 10"));
    assert_eq!(
        queued_inputs.back().map(|q| q.input.text.as_str()),
        Some(format!("msg {}", MAX_QUEUED_INPUTS + 9).as_str())
    );

    // Drops must be visible: one coalesced warning plus one overlay snapshot.
    let mut warnings = Vec::new();
    let mut snapshots = 0usize;
    while let Ok(command) = rx.try_recv() {
        match command {
            InlineCommand::Diagnostic(diagnostic)
                if diagnostic.severity == vtcode_commons::diagnostics::DiagnosticSeverity::Warning =>
            {
                warnings.push(diagnostic.summary);
            }
            InlineCommand::SetQueuedInputs { .. } => snapshots += 1,
            _ => {}
        }
    }
    assert_eq!(snapshots, 1, "flush must publish one overlay snapshot");
    assert_eq!(warnings.len(), 1, "dropped inputs must emit exactly one coalesced warning");
    assert!(
        warnings[0].contains("dropped 10 older queued input(s)"),
        "warning must name the drop count: {}",
        warnings[0]
    );
    assert!(
        warnings[0].contains(&format!("cap {MAX_QUEUED_INPUTS}")),
        "warning must name the cap: {}",
        warnings[0]
    );
}

#[test]
fn flush_without_drops_emits_no_warning() {
    use vtcode_ui::tui::app::InlineCommand;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(tx);
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_once = false;
    let mut queue_paused = false;
    {
        let mut queue =
            InlineQueueState::new(&handle, &mut queued_inputs, &mut prefer_latest_once, &mut queue_paused, None);
        queue.push("only".into(), None);
        queue.flush_sync();
    }

    while let Ok(command) = rx.try_recv() {
        match command {
            InlineCommand::AppendLine { kind, .. } => {
                panic!("no warning expected without drops, got {kind:?}");
            }
            InlineCommand::SetQueuedInputs { entries } => {
                assert_eq!(labels(&entries), vec!["only"]);
            }
            _ => {}
        }
    }
}
