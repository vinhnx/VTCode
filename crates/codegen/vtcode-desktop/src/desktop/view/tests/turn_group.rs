use super::*;

#[gpui_kit::test]
fn restored_file_summary_requires_unique_canonical_final_and_turn(cx: &mut TestAppContext) {
    use vtcode_exec_events::{
        AgentMessageItem, FileChangeItem, FileUpdateChange, ItemCompletedEvent, ItemContext, PatchApplyStatus,
        PatchChangeKind, ThreadEvent, ThreadItem, ThreadItemDetails, TurnCompletedEvent, Usage, VersionedThreadEvent,
    };
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        let context = ItemContext {
            task_id: "task".into(),
            turn_id: "canonical-turn".into(),
            actor_id: "actor".into(),
            parent_actor_id: None,
            timestamp: "2026-11-05T00:00:00Z".into(),
            activity: None,
        };
        let mut final_row = TranscriptItem::new("archive".into(), "assistant".into(), "Agent".into(), "done".into());
        final_row.archived_phase = Some("final_answer".into());
        final_row.canonical_item_id = Some("canonical-final".into());
        view.load_history(vec![final_row]);
        let change = ThreadItem {
            id: "change".into(),
            context: Some(Box::new(context.clone())),
            details: ThreadItemDetails::FileChange(Box::new(FileChangeItem {
                changes: vec![FileUpdateChange {
                    path: "src/a.rs".into(),
                    kind: PatchChangeKind::Update,
                    terminators_normalized: None,
                }],
                status: PatchApplyStatus::Completed,
                unified_diff: None,
                additions: None,
                deletions: None,
                diff_incomplete: Some(true),
            })),
        };
        view.project_restored_review(&[change]);
        let final_event = VersionedThreadEvent::new(ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem {
                id: "canonical-final".into(),
                context: Some(Box::new(context)),
                details: ThreadItemDetails::AgentMessage(AgentMessageItem { text: "done".into() }),
            },
        }));
        let completed = VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
            final_response_item_id: Some(Box::new("canonical-final".into())),
            completed_at: None,
            usage: Usage::default(),
            in_progress_exec_sessions: Vec::new(),
        }));
        view.restore_review_summaries(&[final_event.clone(), completed.clone(), completed.clone()]);
        assert!(view.transcript.get(0).unwrap().turn_files.is_empty());
        view.restore_review_summaries(&[final_event, completed]);
        let row = view.transcript.get(0).unwrap();
        assert_eq!(row.turn_files.len(), 1);
        assert_eq!(row.turn_files[0].file.path, "src/a.rs");
        assert!(row.turn_files_incomplete);
        assert!(row.turn_file_totals.is_none());
    });
}

#[gpui_kit::test]
fn earlier_page_completion_uses_only_current_sessions_timeline(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use vtcode_exec_events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.restored_history.restored_timeline = Arc::new(vec![VersionedThreadEvent::new(
            ThreadEvent::TurnCompleted(TurnCompletedEvent {
                final_response_item_id: Some(Box::new("final-id".into())),
                completed_at: Some(Box::new("2026-11-05T08:30:00Z".into())),
                usage: Usage::default(),
                in_progress_exec_sessions: Vec::new(),
            }),
        )]);
        let mut row = TranscriptItem::new("archive-row".into(), "assistant".into(), "Agent".into(), "done".into());
        row.archived_phase = Some("final_answer".into());
        row.canonical_item_id = Some("final-id".into());
        assert_eq!(view.transcript.prepend_prepared(vec![row]), 1);
        let timeline = Arc::clone(&view.restored_history.restored_timeline);
        view.restore_completion_times(&timeline);
        assert!(view.transcript.get(0).unwrap().completed_at.is_some());
        view.reset_session_state();
        assert!(view.restored_history.restored_timeline.is_empty());
    });
}

#[gpui_kit::test]
fn restored_completion_time_requires_unique_canonical_identity(cx: &mut TestAppContext) {
    use vtcode_exec_events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        let mut final_item =
            TranscriptItem::new("archive-row".into(), "assistant".into(), "Agent".into(), "done".into());
        final_item.archived_phase = Some("final_answer".into());
        final_item.canonical_item_id = Some("final-item".into());
        view.load_history(vec![final_item]);
        let event = VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
            final_response_item_id: Some(Box::new("final-item".into())),
            completed_at: Some(Box::new("2026-11-05T08:30:00Z".into())),
            usage: Usage::default(),
            in_progress_exec_sessions: Vec::new(),
        }));
        view.restore_completion_times(&[event.clone(), event.clone()]);
        assert!(view.transcript.get(0).unwrap().completed_at.is_none());
        view.restore_completion_times(&[event]);
        let expected = chrono::DateTime::parse_from_rfc3339("2026-11-05T08:30:00Z")
            .unwrap()
            .with_timezone(&chrono::Local)
            .format("%H:%M")
            .to_string();
        assert_eq!(view.transcript.get(0).unwrap().completed_at.as_deref(), Some(expected.as_str()));
    });
}

#[gpui_kit::test]
fn reset_session_state_clears_the_turn_elapsed_bracket(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.turn_lifecycle.active_turn_id = Some("turn".into());
        view.turn_lifecycle.active_turn_started_at = Some(std::time::Instant::now());
        view.reset_session_state();
        assert!(view.turn_lifecycle.active_turn_id.is_none(), "turn identity must clear on session switch");
        assert!(view.turn_lifecycle.active_turn_started_at.is_none(), "elapsed bracket must clear on session switch");
    });
}

#[gpui_kit::test]
fn restored_completion_derives_elapsed_from_the_turn_start_stamp(cx: &mut TestAppContext) {
    use vtcode_exec_events::{
        ExecutionContext, InputOrigin, ThreadEvent, TurnCompletedEvent, TurnStartedEvent, Usage, VersionedThreadEvent,
    };
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        let mut final_item =
            TranscriptItem::new("archive-row".into(), "assistant".into(), "Agent".into(), "done".into());
        final_item.archived_phase = Some("final_answer".into());
        final_item.canonical_item_id = Some("final-item".into());
        view.load_history(vec![final_item]);
        let mut started_event = TurnStartedEvent::default();
        started_event.context = Some(Box::new(ExecutionContext {
            task_id: "task".into(),
            turn_id: "turn".into(),
            actor_id: "actor".into(),
            parent_actor_id: None,
            origin: InputOrigin::User,
            timestamp: "2026-11-05T08:30:00Z".into(),
            goal: None,
        }));
        let started = VersionedThreadEvent::new(ThreadEvent::TurnStarted(started_event));
        let completed = VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
            final_response_item_id: Some(Box::new("final-item".into())),
            completed_at: Some(Box::new("2026-11-05T08:31:24Z".into())),
            usage: Usage::default(),
            in_progress_exec_sessions: Vec::new(),
        }));
        view.restore_completion_times(&[started, completed]);
        assert_eq!(view.transcript.get(0).unwrap().completed_elapsed.as_deref(), Some("1m 24s"));
    });
}

#[test]
fn restored_final_keeps_archive_row_id_and_canonical_item_id() {
    let rows = super::super::sessions::prepare_session_history(
        "session",
        vec![vtcode_desktop_protocol::SessionHistoryMessage {
            hidden: false,
            archive_index: Some(7),
            role: "assistant".into(),
            text: "done".into(),
            phase: Some("final_answer".into()),
            event_item_id: Some("canonical-final".into()),
        }],
    );
    assert_ne!(rows[0].id, "canonical-final");
    assert_eq!(rows[0].canonical_item_id.as_deref(), Some("canonical-final"));
}

#[test]
fn restored_final_post_closes_its_turn_despite_blank_tool_call_rows() {
    let message = |index, role: &str, text: &str, phase: Option<&str>| vtcode_desktop_protocol::SessionHistoryMessage {
        hidden: false,
        archive_index: Some(index),
        role: role.into(),
        text: text.into(),
        phase: phase.map(str::to_owned),
        event_item_id: None,
    };
    // Shape produced by the server for `message_user` posts: a phase-less,
    // blank assistant tool-call row followed by the post in place of its
    // tool result.
    let rows = super::super::sessions::prepare_session_history(
        "session",
        vec![
            message(0, "user", "fix the test", None),
            message(1, "assistant", "", None),
            message(2, "assistant", "Looking.", Some("commentary")),
            message(3, "assistant", "", None),
            message(4, "assistant", "Fixed.", Some("final_answer")),
            message(5, "user", "thanks", None),
        ],
    );
    let turn = rows[4].turn_id.clone().expect("final post closes the turn");
    assert!(rows[1..=4].iter().all(|row| row.turn_id.as_ref() == Some(&turn)));
    assert!(rows[4].archived_final, "final post survives the collapsed work log");
    assert!(!rows[2].archived_final, "progress post folds into the work log");
    assert!(rows[5].turn_id.is_none(), "the next turn stays open");

    // A non-blank phase-less row is still ambiguous and blocks grouping.
    let ambiguous = super::super::sessions::prepare_session_history(
        "session",
        vec![
            message(0, "user", "fix the test", None),
            message(1, "assistant", "maybe final", None),
            message(2, "assistant", "Fixed.", Some("final_answer")),
        ],
    );
    assert!(ambiguous[2].turn_id.is_none());
}

#[gpui_kit::test]
fn canonical_and_transport_turn_ids_are_kept_separate(cx: &mut TestAppContext) {
    use vtcode_exec_events::{AgentMessageItem, ItemContext, ThreadItem, ThreadItemDetails};
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        let item = ThreadItem {
            id: "item".into(),
            context: Some(Box::new(ItemContext {
                task_id: "task".into(),
                turn_id: "turn-a".into(),
                actor_id: "actor".into(),
                parent_actor_id: None,
                timestamp: "2026-11-05T00:00:00Z".into(),
                activity: None,
            })),
            details: ThreadItemDetails::AgentMessage(AgentMessageItem { text: "original".into() }),
        };
        view.update_runtime_item_for_turn(&item, None);
        assert_eq!(view.transcript.get(0).unwrap().canonical_turn_id.as_deref(), Some("turn-a"));
        assert!(view.transcript.get(0).unwrap().turn_id.is_none());
        let mut conflict = item;
        conflict.details = ThreadItemDetails::AgentMessage(AgentMessageItem { text: "wrong".into() });
        view.update_runtime_item_for_turn(&conflict, Some("turn-b"));
        assert_eq!(view.transcript.get(0).unwrap().turn_id.as_deref(), Some("turn-b"));
        assert_eq!(view.transcript.get(0).unwrap().canonical_turn_id.as_deref(), Some("turn-a"));
        conflict.id = "new-item".into();
        view.update_runtime_item_for_turn(&conflict, Some("transport-turn"));
        assert_eq!(view.transcript.get(1).unwrap().turn_id.as_deref(), Some("transport-turn"));
    });
}

#[gpui_kit::test]
fn archived_turn_split_across_pages_groups_only_after_user_page_arrives(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::SessionHistoryMessage;
    let message = |index, role: &str, phase: Option<&str>| SessionHistoryMessage {
        event_item_id: None,
        hidden: false,
        archive_index: Some(index),
        role: role.into(),
        text: format!("row {index}"),
        phase: phase.map(str::to_owned),
    };
    let tail = super::super::sessions::prepare_session_history(
        "session",
        vec![
            message(2, "assistant", Some("commentary")),
            message(3, "assistant", Some("final_answer")),
        ],
    );
    let prefix = super::super::sessions::prepare_session_history(
        "session",
        vec![message(0, "user", None), message(1, "assistant", Some("commentary"))],
    );
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.load_history(tail);
        assert!(!view.transcript.get(0).unwrap().turn_grouped);
        let inserted = view.transcript.prepend_prepared(prefix);
        view.transcript.group_archived_prefix(inserted);
        view.transcript.group_archived_boundary(inserted);
        assert!(view.transcript.get(1).unwrap().turn_group_head);
        assert!(view.transcript.get(2).unwrap().turn_grouped);
        assert!(!view.transcript.get(3).unwrap().turn_grouped);
    });
}

#[gpui_kit::test]
fn prepended_archived_turn_groups_without_collapsing_existing_work(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::SessionHistoryMessage;
    let page = |offset, label: &str| {
        let message = |index, role: &str, phase: Option<&str>| SessionHistoryMessage {
            event_item_id: None,
            hidden: false,
            archive_index: Some(index),
            role: role.into(),
            text: label.into(),
            phase: phase.map(str::to_owned),
        };
        super::super::sessions::prepare_session_history(
            "session",
            vec![
                message(offset, "user", None),
                message(offset + 1, "assistant", Some("commentary")),
                message(offset + 2, "assistant", Some("final_answer")),
            ],
        )
    };
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.load_history(page(3, "later"));
        let later_turn = view.transcript.get(1).unwrap().turn_id.clone().unwrap();
        view.transcript.set_turn_group_expanded(&later_turn, true);
        let inserted = view.transcript.prepend_prepared(page(0, "earlier"));
        view.transcript.group_archived_prefix(inserted);
        assert!(view.transcript.get(1).unwrap().turn_group_head);
        assert!(!view.transcript.get(1).unwrap().turn_group_expanded);
        assert!(view.transcript.get(4).unwrap().turn_group_expanded);
    });
}

#[gpui_kit::test]
fn restored_explicit_commentary_groups_only_with_recorded_final(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::SessionHistoryMessage;
    let message = |index, role: &str, text: &str, phase: Option<&str>| SessionHistoryMessage {
        event_item_id: None,
        hidden: false,
        archive_index: Some(index),
        role: role.into(),
        text: text.into(),
        phase: phase.map(str::to_owned),
    };
    let history = super::super::sessions::prepare_session_history(
        "session",
        vec![
            message(0, "user", "first", None),
            message(1, "assistant", "progress", Some("commentary")),
            message(2, "assistant", "answer", Some("final_answer")),
            message(3, "user", "second", None),
            message(4, "assistant", "unknown", None),
            message(5, "assistant", "answer", Some("final_answer")),
        ],
    );
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.load_history(history);
        assert!(view.transcript.get(1).unwrap().turn_group_head);
        assert!(!view.transcript.get(1).unwrap().turn_group_expanded);
        assert!(!view.transcript.get(2).unwrap().turn_grouped);
        assert!(!view.transcript.get(4).unwrap().turn_grouped);
        assert!(!view.transcript.get(5).unwrap().turn_grouped);
    });
}

#[gpui_kit::test]
fn archived_turn_without_final_answer_groups_around_newest_assistant(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::SessionHistoryMessage;
    let message = |index, role: &str, text: &str, phase: Option<&str>| SessionHistoryMessage {
        event_item_id: None,
        hidden: false,
        archive_index: Some(index),
        role: role.into(),
        text: text.into(),
        phase: phase.map(str::to_owned),
    };
    // Turn 1 ends via a plan-approval exit: no `final_answer` row. Turn 2
    // starts with a new user row, which proves turn 1 ended and should give it
    // a work-log group whose newest assistant row stays visible.
    let history = super::super::sessions::prepare_session_history(
        "session",
        vec![
            message(0, "user", "first", None),
            message(1, "assistant", "plan", Some("commentary")),
            message(2, "tool", "tool result", None),
            message(3, "assistant", "exit summary", None),
            message(4, "user", "second", None),
            message(5, "assistant", "working", Some("commentary")),
            message(6, "tool", "tool result", None),
            message(7, "assistant", "answer", Some("final_answer")),
        ],
    );
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.load_history(history);
        assert!(view.transcript.get(1).unwrap().turn_group_head);
        assert!(view.transcript.get(2).unwrap().turn_grouped);
        // Newest assistant row of the open-ended turn survives the collapse.
        assert!(!view.transcript.get(3).unwrap().turn_grouped);
        assert!(view.transcript.get(3).unwrap().archived_final);
        // The explicit-final turn keeps its own group and visible answer.
        assert!(view.transcript.get(5).unwrap().turn_group_head);
        assert!(view.transcript.get(6).unwrap().turn_grouped);
        assert!(!view.transcript.get(7).unwrap().turn_grouped);
    });
}

#[gpui_kit::test]
fn conflicting_turn_cannot_overwrite_existing_transcript_item(cx: &mut TestAppContext) {
    use vtcode_exec_events::{AgentMessageItem, ThreadItem, ThreadItemDetails};
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        let item = |text: &str| ThreadItem {
            id: "shared".into(),
            context: None,
            details: ThreadItemDetails::AgentMessage(AgentMessageItem { text: text.into() }),
        };
        view.update_runtime_item_for_turn(&item("first"), Some("turn-a"));
        view.update_runtime_item_for_turn(&item("foreign"), Some("turn-b"));
        let row = view.transcript.get(0).unwrap();
        assert_eq!(row.text.as_str(), "first");
        assert_eq!(row.turn_id.as_deref(), Some("turn-a"));
        view.update_runtime_item_for_turn(&item("updated"), Some("turn-a"));
        assert_eq!(view.transcript.get(0).unwrap().text.as_str(), "updated");
    });
}

#[gpui_kit::test]
fn context_notice_is_assigned_to_its_turn(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::ThreadEventNotification;
    use vtcode_exec_events::{ContextResetEvent, ContextResetTrigger, ThreadEvent, VersionedThreadEvent};
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.handle_thread_event(ThreadEventNotification {
            session_id: "session".into(),
            turn_id: Some("turn-a".into()),
            event: VersionedThreadEvent::new(ThreadEvent::ContextReset(ContextResetEvent {
                thread_id: "session".into(),
                turn_id: "turn-a".into(),
                trigger: ContextResetTrigger::PlanApproval,
                plan_preserved: true,
                previous_context_usage_percent: 80,
                tool_budget_reset: true,
            })),
        });
        assert_eq!(view.transcript.get(0).unwrap().turn_id.as_deref(), Some("turn-a"));
    });
}

#[gpui_kit::test]
fn restored_change_keeps_canonical_turn_identity(cx: &mut TestAppContext) {
    use vtcode_exec_events::{
        FileChangeItem, FileUpdateChange, ItemContext, PatchApplyStatus, PatchChangeKind, ThreadItem, ThreadItemDetails,
    };
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        let item = ThreadItem {
            id: "restored-change".into(),
            context: Some(Box::new(ItemContext {
                task_id: "task".into(),
                turn_id: "turn-a".into(),
                actor_id: "actor".into(),
                parent_actor_id: None,
                timestamp: "2026-11-05T00:00:00Z".into(),
                activity: None,
            })),
            details: ThreadItemDetails::FileChange(Box::new(FileChangeItem {
                changes: vec![FileUpdateChange {
                    path: "file.rs".into(),
                    kind: PatchChangeKind::Update,
                    terminators_normalized: None,
                }],
                status: PatchApplyStatus::Completed,
                unified_diff: None,
                additions: None,
                deletions: None,
                diff_incomplete: None,
            })),
        };
        let activity = ThreadItem {
            id: "restored-activity".into(),
            context: item.context.clone(),
            details: ThreadItemDetails::Error(vtcode_exec_events::ErrorItem { message: "failed".into() }),
        };
        view.project_restored_review(&[item]);
        view.project_runtime_item(&activity, true);
        assert_eq!(view.transcript.get(0).unwrap().turn_id.as_deref(), Some("turn-a"));
        assert_eq!(view.restored_history.restored_activity[0].turn_id.as_deref(), Some("turn-a"));
    });
}

#[gpui_kit::test]
fn completed_turn_with_prose_stays_expanded_and_toggles_without_hiding_final(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::ThreadEventNotification;
    use vtcode_exec_events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            for (id, role, title, text) in [
                ("progress", "assistant", "Agent", "Working"),
                ("read", "tool", "Read Cargo.toml", "completed"),
                ("run", "tool", "Run tests", "completed"),
                ("final", "assistant", "Agent", "Done"),
            ] {
                view.transcript
                    .push(TranscriptItem::new(id.into(), role.into(), title.into(), text.into()));
                view.transcript.set_item_turn(id, "turn");
            }
        });
        window.render_frame(cx);
        assert!(window.try_find("message-body-progress").is_some());
        view.update(cx, |view, _| {
            view.handle_thread_event(ThreadEventNotification {
                session_id: "session".into(),
                turn_id: Some("turn".into()),
                event: VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
                    final_response_item_id: Some(Box::new("final".into())),
                    completed_at: None,
                    usage: Usage::default(),
                    in_progress_exec_sessions: Vec::new(),
                })),
            });
        });
        window.render_frame(cx);
        // Interleaved prose keeps the completed turn expanded; clicking the
        // disclosure collapses the work log without hiding the final.
        assert!(window.try_find("message-body-progress").is_some());
        assert!(window.try_find("message-body-final").is_some());
        assert_eq!(window.find("turn-work-turn").label(), Some("Collapse Completed 2 steps"));
        assert_eq!(
            window.find("turn-work-label-turn").bounds().origin.x,
            window.find("activity-group-label-read").bounds().origin.x,
            "turn and tool activity disclosures share a label spine"
        );
        window.click("turn-work-turn", cx);
        window.render_frame(cx);
        assert!(window.try_find("message-body-progress").is_none());
        assert!(window.try_find("message-body-final").is_some());
        assert_eq!(window.find("turn-work-turn").label(), Some("Expand Completed 2 steps"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn opened_running_command_remains_visible_after_turn_completion(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::ThreadEventNotification;
    use vtcode_exec_events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut command_row =
                TranscriptItem::new("command".into(), "tool".into(), "Ran cargo check".into(), "in progress".into());
            command_row.command = Some("cargo check".into());
            view.transcript.push(command_row);
            view.transcript.set_item_turn("command", "turn");
            view.transcript.set_output("command", Some("building".into()));
            view.transcript.push(TranscriptItem::new(
                "final".into(),
                "assistant".into(),
                "Agent".into(),
                "Done".into(),
            ));
            view.transcript.set_item_turn("final", "turn");
        });
        window.render_frame(cx);
        window.click("activity-group-command", cx);
        window.render_frame(cx);
        window.click("tool-command", cx);
        window.render_frame(cx);
        assert_eq!(window.find("tool-output-command").label(), Some("building"));
        view.update(cx, |view, _| {
            view.handle_thread_event(ThreadEventNotification {
                session_id: "session".into(),
                turn_id: Some("turn".into()),
                event: VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
                    final_response_item_id: Some(Box::new("final".into())),
                    completed_at: None,
                    usage: Usage::default(),
                    in_progress_exec_sessions: Vec::new(),
                })),
            });
        });
        window.render_frame(cx);
        assert_eq!(window.find("turn-work-turn").label(), Some("Collapse Completed 1 step"));
        assert_eq!(window.find("tool-output-command").label(), Some("building"));
        assert!(window.try_find("message-body-final").is_some());
        window.click("turn-work-turn", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-output-command").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn later_turn_activity_is_not_hidden_by_earlier_turn(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            for (id, role, turn) in [
                ("final-a", "assistant", "a"),
                ("a-1", "tool", "a"),
                ("a-2", "tool", "a"),
                ("b-1", "tool", "b"),
                ("b-2", "tool", "b"),
            ] {
                let mut row = TranscriptItem::new(id.into(), role.into(), id.into(), "completed".into());
                row.turn_id = Some(turn.into());
                view.transcript.push(row);
            }
            view.transcript.complete_turn_group("a", "final-a");
        });
        window.render_frame(cx);
        assert_eq!(window.find("turn-work-a").label(), Some("Expand Completed 2 steps"));
        assert_eq!(window.find("activity-group-b-1").checked(), Some(false));
        view.read_with(cx, |view, _| {
            assert!(!DesktopView::transcript_row_visible(view.transcript.get(2).unwrap()));
            assert!(DesktopView::transcript_row_visible(view.transcript.get(3).unwrap()));
            assert!(!DesktopView::transcript_row_visible(view.transcript.get(4).unwrap()));
        });
        view.update(cx, |view, cx| {
            view.transcript_view.keyboard_focused_message = Some("a-1".into());
            view.move_transcript_focus(true, cx);
            assert_eq!(view.transcript_view.keyboard_focused_message.as_deref(), Some("b-1"));
        });
        window.click("activity-group-b-1", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-b-2").is_some());
        assert!(window.try_find("tool-a-2").is_none());
        view.update(cx, |view, cx| {
            assert!(DesktopView::transcript_row_visible(view.transcript.get(4).unwrap()));
            view.move_transcript_focus(true, cx);
            assert_eq!(view.transcript_view.keyboard_focused_message.as_deref(), Some("b-2"));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn completed_turn_without_final_groups_around_newest_message(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::ThreadEventNotification;
    use vtcode_exec_events::{PlanDeltaEvent, ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        for (id, role, turn) in [
            ("work", "tool", "plan-turn"),
            ("canonical-plan", "assistant", "plan-turn"),
            ("other-work", "tool", "other"),
            ("other-plan", "assistant", "other"),
            ("later-commentary", "assistant", "other"),
        ] {
            view.transcript
                .push(TranscriptItem::new(id.into(), role.into(), "Title".into(), "content".into()));
            view.transcript.set_item_turn(id, turn);
        }
        for (turn, canonical) in [("plan-turn", "canonical"), ("other", "other")] {
            view.handle_thread_event(ThreadEventNotification {
                session_id: "session".into(),
                turn_id: Some(turn.into()),
                event: VersionedThreadEvent::new(ThreadEvent::PlanDelta(Box::new(PlanDeltaEvent {
                    thread_id: "session".into(),
                    turn_id: canonical.into(),
                    item_id: format!("{canonical}-plan"),
                    delta: " plan".into(),
                    recovery: None,
                }))),
            });
        }
        for turn in ["plan-turn", "other"] {
            view.handle_thread_event(ThreadEventNotification {
                session_id: "session".into(),
                turn_id: Some(turn.into()),
                event: VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
                    final_response_item_id: None,
                    completed_at: None,
                    usage: Usage::default(),
                    in_progress_exec_sessions: Vec::new(),
                })),
            });
        }
        assert!(view.transcript.get(0).unwrap().turn_grouped);
        assert!(!view.transcript.get(1).unwrap().turn_grouped);
        // The unidentified turn collapses around its newest message: earlier
        // work groups, the later commentary stays visible.
        assert!(view.transcript.get(2).unwrap().turn_grouped);
        assert!(view.transcript.get(3).unwrap().turn_grouped);
        assert!(!view.transcript.get(4).unwrap().turn_grouped);
    });
}

#[gpui_kit::test]
fn completed_turn_shows_time_only_on_identified_message(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::ThreadEventNotification;
    use vtcode_exec_events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};

    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.transcript.push(TranscriptItem::new(
                "progress".into(),
                "assistant".into(),
                "Agent".into(),
                "Working".into(),
            ));
            view.transcript.push(TranscriptItem::new(
                "final".into(),
                "assistant".into(),
                "Agent".into(),
                "Done".into(),
            ));
            view.transcript.set_item_turn("final", "turn");
            view.handle_thread_event(ThreadEventNotification {
                session_id: "session".into(),
                turn_id: Some("turn".into()),
                event: VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
                    final_response_item_id: Some(Box::new("final".into())),
                    completed_at: Some(Box::new("2026-11-05T08:30:00Z".into())),
                    usage: Usage::default(),
                    in_progress_exec_sessions: Vec::new(),
                })),
            });
            assert!(view.transcript.get(0).unwrap().completed_at.is_none());
            let expected = chrono::DateTime::parse_from_rfc3339("2026-11-05T08:30:00Z")
                .unwrap()
                .with_timezone(&chrono::Local)
                .format("%H:%M")
                .to_string();
            assert_eq!(view.transcript.get(1).unwrap().completed_at.as_deref(), Some(expected.as_str()));
        });
        window.render_frame(cx);
        assert!(window.try_find("message-actions-final").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn only_final_turn_response_offers_message_copy(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::ThreadEventNotification;
    use vtcode_exec_events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};

    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            // Asymmetric turn: intermediate commentary outside the turn id,
            // final answer inside it. Copy must follow the final only.
            view.transcript.push(TranscriptItem::new(
                "progress".into(),
                "assistant".into(),
                "Agent".into(),
                "Working".into(),
            ));
            view.transcript.push(TranscriptItem::new(
                "final".into(),
                "assistant".into(),
                "Agent".into(),
                "Done".into(),
            ));
            view.transcript.set_item_turn("final", "turn");
            view.handle_thread_event(ThreadEventNotification {
                session_id: "session".into(),
                turn_id: Some("turn".into()),
                event: VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
                    final_response_item_id: Some(Box::new("final".into())),
                    completed_at: Some(Box::new("2026-11-05T08:30:00Z".into())),
                    usage: Usage::default(),
                    in_progress_exec_sessions: Vec::new(),
                })),
            });
        });
        window.render_frame(cx);
        window.hover("transcript-row-progress", cx);
        window.render_frame(cx);
        assert!(window.try_find("message-actions-progress").is_some(), "footer slot stays for layout");
        assert!(
            window.try_find("copy-message-progress").is_none(),
            "intermediate commentary must not offer message copy"
        );
        // Leave to a neutral element before the next hover: back-to-back
        // row hovers lose the second enter in headless tests.
        window.hover("transcript-scroll", cx);
        window.render_frame(cx);
        window.hover("transcript-row-final", cx);
        window.render_frame(cx);
        assert!(window.try_find("copy-message-final").is_some(), "final turn response keeps message copy");
    })
    .unwrap();
}

#[gpui_kit::test]
fn assistant_bodies_share_the_header_title_spine(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            for (id, role, title, text) in [
                ("intro", "assistant", "VT Code", "I will inspect the build."),
                ("read", "tool", "Read Cargo.toml", "completed\nmanifest"),
                ("build", "tool", "cargo check", "failed (exit 1)\nstructured details"),
                ("comment", "assistant", "VT Code", "The build needs a fix."),
                ("retry", "tool", "cargo check", "in progress\nretrying"),
            ] {
                view.transcript
                    .push(TranscriptItem::new(id.into(), role.into(), title.into(), text.into()));
            }
        });
        window.render_frame(cx);
        // Assistant prose starts on the same left spine as group and tool
        // titles; the message insets to meet the header chrome.
        let first_body_x = window.find("message-body-intro").bounds().origin.x;
        let second_body_x = window.find("message-body-comment").bounds().origin.x;
        let header_x = window.find("activity-group-label-read").bounds().origin.x;
        let single_x = window.find("tool-title-retry").bounds().origin.x;
        assert_eq!(first_body_x, header_x, "first assistant body shares the header spine");
        assert_eq!(second_body_x, header_x, "second assistant body shares the header spine");
        assert_eq!(single_x, header_x, "single tool titles share the header spine");
    })
    .unwrap();
}

#[gpui_kit::test]
fn completed_turns_with_prose_stay_expanded_with_or_without_identified_final(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::ThreadEventNotification;
    use vtcode_exec_events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};
    let completed = |turn: &str, final_id: Option<&str>| ThreadEventNotification {
        session_id: "session".into(),
        turn_id: Some(turn.into()),
        event: VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
            final_response_item_id: final_id.map(|id| Box::new(id.to_owned())),
            completed_at: None,
            usage: Usage::default(),
            in_progress_exec_sessions: Vec::new(),
        })),
    };
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            // Asymmetric turns: the earlier turn exits without an identified
            // final response (plan-approval gate, exit path) while the later
            // turn reports one. Both turns narrate between tool groups, so
            // both stay expanded regardless of final identification.
            for (id, role, text, turn) in [
                ("ask-a", "user", "first", "turn-a"),
                ("progress-a", "assistant", "Working", "turn-a"),
                ("work-a", "tool", "Read Cargo.toml", "turn-a"),
                ("final-a", "assistant", "Done first", "turn-a"),
                ("ask-b", "user", "second", "turn-b"),
                ("progress-b", "assistant", "Working", "turn-b"),
                ("work-b", "tool", "Run tests", "turn-b"),
                ("final-b", "assistant", "Done second", "turn-b"),
            ] {
                view.transcript
                    .push(TranscriptItem::new(id.into(), role.into(), "Title".into(), text.into()));
                view.transcript.set_item_turn(id, turn);
            }
            view.handle_thread_event(completed("turn-a", None));
            view.handle_thread_event(completed("turn-b", Some("final-b")));
        });
        window.render_frame(cx);
        for turn in ["turn-a", "turn-b"] {
            assert_eq!(
                window.find(format!("turn-work-{turn}")).label(),
                Some("Collapse Completed 1 step"),
                "{turn} stays expanded: prose-bearing turns keep their work visible",
            );
        }
        for id in ["progress-a", "progress-b"] {
            assert!(
                window.try_find(format!("message-body-{id}")).is_some(),
                "{id} stays visible as interleaved prose",
            );
        }
        for id in ["work-a", "work-b"] {
            assert!(
                window.try_find(format!("tool-title-{id}")).is_some(),
                "{id} stays visible inside the expanded turn",
            );
        }
        for id in ["final-a", "final-b"] {
            assert!(
                window.try_find(format!("message-body-{id}")).is_some(),
                "{id} stays visible as its turn survivor",
            );
        }
    })
    .unwrap();
}

#[test]
fn hidden_history_marker_does_not_suppress_user_messages() {
    let messages = vec![
        vtcode_desktop_protocol::SessionHistoryMessage {
            event_item_id: None,
            phase: None,
            hidden: true,
            archive_index: Some(0),
            role: "system".into(),
            text: "model context".into(),
        },
        vtcode_desktop_protocol::SessionHistoryMessage {
            event_item_id: None,
            phase: None,
            hidden: true,
            archive_index: Some(1),
            role: "user".into(),
            text: "keep my message".into(),
        },
    ];
    let rows = super::super::prepare_session_history("session", messages);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].text.as_str(), "keep my message");
}

/// A restored tool-call message has no text. It must not leave a blank row
/// between two steps, and the answer needs more room than the steps do.
#[gpui_kit::test]
fn an_opened_work_log_has_even_steps_and_sets_the_answer_apart(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            for (id, role, text) in [
                ("ask", "user", "Check it"),
                ("step-1", "tool", "one"),
                ("blank", "assistant", ""),
                ("step-2", "tool", "two"),
                ("answer", "assistant", "Done"),
            ] {
                let mut row = TranscriptItem::new(id.into(), role.into(), id.into(), text.into());
                row.turn_id = Some("turn".into());
                view.transcript.push(row);
            }
            view.transcript.complete_turn_group("turn", "answer");
            view.transcript.set_turn_group_expanded("turn", true);
        });
        window.render_frame(cx);
        assert!(window.try_find("transcript-row-blank").is_none(), "a blank message takes no row");
        let content = |id: &str| window.find(format!("transcript-content-{id}")).bounds();
        let between_steps = content("step-2").top() - content("step-1").bottom();
        let before_answer = content("answer").top() - content("step-2").bottom();
        assert!(before_answer > between_steps, "{before_answer:?} vs {between_steps:?}");
    })
    .unwrap();
}

/// Two adjacent steps fold into one group. The answer keeps its distance from
/// that group whether it is folded or open.
#[gpui_kit::test]
fn a_folded_step_group_keeps_its_distance_from_the_answer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            for (id, role) in [
                ("ask", "user"),
                ("note", "assistant"),
                ("step-1", "tool"),
                ("step-2", "tool"),
                ("answer", "assistant"),
            ] {
                let mut row = TranscriptItem::new(id.into(), role.into(), id.into(), id.into());
                row.turn_id = Some("turn".into());
                view.transcript.push(row);
            }
            view.transcript.complete_turn_group("turn", "answer");
            view.transcript.set_turn_group_expanded("turn", true);
        });
        window.render_frame(cx);
        assert!(window.try_find("tool-step-2").is_none(), "the group starts folded");
        let gap_below = |window: &gpui_kit::Window, id: &str| {
            window.find("transcript-content-answer").bounds().top()
                - window.find(format!("transcript-content-{id}")).bounds().bottom()
        };
        let folded = gap_below(window, "step-1");
        window.click("activity-group-step-1", cx);
        window.render_frame(cx);
        assert_eq!(gap_below(window, "step-2"), folded);
        assert!(folded >= px(24.), "{folded:?}");
    })
    .unwrap();
}
