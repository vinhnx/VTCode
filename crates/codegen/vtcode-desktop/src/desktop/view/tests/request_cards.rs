//! One changes card per request: turns the agent starts on its own add to the
//! card of the request they work on, and restored edits of an earlier request
//! never land below a later answer.

use super::*;
use crate::desktop::transcript::RecordedScope;
use vtcode_desktop_protocol::ThreadEventNotification;
use vtcode_exec_events::{
    AgentMessageItem, ExecutionContext, FileChangeItem, FileUpdateChange, InputOrigin, ItemCompletedEvent, ItemContext,
    PatchApplyStatus, PatchChangeKind, ThreadEvent, ThreadItem, ThreadItemDetails, TurnCompletedEvent,
    TurnStartedEvent, Usage, VersionedThreadEvent,
};

const FIRST: &str = "src/first.rs";
const SECOND: &str = "src/second.rs";
const THIRD: &str = "src/third.rs";

fn item(turn: &str, id: &str, details: ThreadItemDetails) -> ThreadItem {
    ThreadItem {
        id: id.into(),
        context: Some(Box::new(ItemContext {
            task_id: "task".into(),
            turn_id: turn.into(),
            actor_id: "main".into(),
            parent_actor_id: None,
            timestamp: "2026-11-05T08:00:00Z".into(),
            activity: None,
        })),
        details,
    }
}

fn edit(turn: &str, id: &str, path: &str) -> ThreadItem {
    item(
        turn,
        id,
        ThreadItemDetails::FileChange(Box::new(FileChangeItem {
            changes: vec![FileUpdateChange {
                path: path.to_owned(),
                kind: PatchChangeKind::Update,
                terminators_normalized: None,
            }],
            status: PatchApplyStatus::Completed,
            unified_diff: Some(format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1,2 @@\n-old\n+new\n+more\n")),
            additions: Some(2),
            deletions: Some(1),
            diff_incomplete: None,
        })),
    )
}

fn answer(turn: &str) -> ThreadItem {
    item(
        turn,
        &format!("answer-{turn}"),
        ThreadItemDetails::AgentMessage(AgentMessageItem { text: format!("Done with {turn}.") }),
    )
}

fn started(turn: &str, origin: InputOrigin) -> ThreadEvent {
    let mut event = TurnStartedEvent::default();
    event.context = Some(Box::new(ExecutionContext {
        task_id: "task".into(),
        turn_id: turn.into(),
        actor_id: "main".into(),
        parent_actor_id: None,
        origin,
        timestamp: "2026-11-05T08:00:00Z".into(),
        goal: None,
    }));
    ThreadEvent::TurnStarted(event)
}

fn completed(turn: &str) -> ThreadEvent {
    ThreadEvent::TurnCompleted(TurnCompletedEvent {
        final_response_item_id: Some(Box::new(format!("answer-{turn}"))),
        completed_at: None,
        usage: Usage::default(),
        in_progress_exec_sessions: Vec::new(),
    })
}

fn item_completed(item: ThreadItem) -> ThreadEvent {
    ThreadEvent::ItemCompleted(ItemCompletedEvent { item })
}

/// Run one live turn that makes `edits` as (id, path) and then answers.
fn run_turn(view: &mut DesktopView, turn: &str, origin: InputOrigin, edits: &[(&str, &str)]) {
    let events = std::iter::once(started(turn, origin))
        .chain(edits.iter().map(|(id, path)| item_completed(edit(turn, id, path))))
        .chain([item_completed(answer(turn)), completed(turn)]);
    for event in events {
        view.handle_thread_event(ThreadEventNotification {
            session_id: "session".into(),
            turn_id: Some(turn.into()),
            event: VersionedThreadEvent::new(event),
        });
    }
}

fn shown_cards(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App, ids: &[&str]) -> Vec<String> {
    window.render_frame(cx);
    ids.iter()
        .filter(|id| window.try_find(format!("turn-files-card-{id}")).is_some())
        .map(|id| (*id).to_owned())
        .collect()
}

#[gpui_kit::test]
fn automatic_turns_add_to_the_card_of_their_request(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1600.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.selected_session_id = Some("session".into());
            run_turn(view, "one", InputOrigin::User, &[("a:changes", FIRST)]);
            run_turn(view, "two", InputOrigin::Continuation, &[("b:changes", SECOND)]);
        });
        let answers = ["answer-one", "answer-two", "answer-three"];
        assert_eq!(shown_cards(window, cx, &answers), ["answer-two"]);
        assert_eq!(window.find("turn-files-title-answer-two").label(), Some("Changed 2 files"));
        // Undo reverts one turn, not the whole request.
        assert!(window.try_find("turn-undo-two").is_none());
        view.update(cx, |view, _| {
            let edits = view.transcript.recorded_edits(&RecordedScope::Request("answer-two".into()));
            let paths: Vec<_> = edits.files.iter().map(|file| file.path().to_string()).collect();
            assert_eq!(paths, [FIRST, SECOND]);
        });

        // A new prompt is a new request, with a card and an Undo of its own.
        view.update(cx, |view, _| run_turn(view, "three", InputOrigin::User, &[("c:changes", THIRD)]));
        assert_eq!(shown_cards(window, cx, &answers), ["answer-two", "answer-three"]);
        assert_eq!(window.find("turn-files-title-answer-three").label(), Some("Changed 1 file"));
        assert!(window.try_find("turn-undo-three").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_automatic_turn_without_edits_keeps_the_card_and_its_undo(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1600.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.selected_session_id = Some("session".into());
            run_turn(view, "one", InputOrigin::User, &[("a:changes", FIRST)]);
            run_turn(view, "two", InputOrigin::Continuation, &[]);
        });
        assert_eq!(shown_cards(window, cx, &["answer-one", "answer-two"]), ["answer-one"]);
        assert!(window.try_find("turn-undo-one").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn edits_of_a_turn_that_ended_without_an_answer_join_the_next_card(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1600.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.selected_session_id = Some("session".into());
            for event in [
                started("one", InputOrigin::User),
                item_completed(edit("one", "a:changes", FIRST)),
                completed("one"),
            ] {
                view.handle_thread_event(ThreadEventNotification {
                    session_id: "session".into(),
                    turn_id: Some("one".into()),
                    event: VersionedThreadEvent::new(event),
                });
            }
            run_turn(view, "two", InputOrigin::Continuation, &[("b:changes", SECOND)]);
        });
        assert_eq!(shown_cards(window, cx, &["a:changes", "answer-two"]), ["answer-two"]);
        assert_eq!(window.find("turn-files-title-answer-two").label(), Some("Changed 2 files"));
    })
    .unwrap();
}

/// Restore a session of which only the rows of `loaded` turns are on the page.
fn restore(view: &mut DesktopView, turns: &[(&str, InputOrigin, bool)], edits: &[ThreadItem], loaded: &[&str]) {
    let mut timeline = Vec::new();
    for (turn, origin, answered) in turns {
        timeline.push(started(turn, *origin));
        timeline.push(item_completed(answer(turn)));
        if *answered {
            timeline.push(completed(turn));
        }
    }
    let timeline: Vec<_> = timeline.into_iter().map(VersionedThreadEvent::new).collect();
    let rows = loaded
        .iter()
        .map(|turn| {
            let mut row =
                TranscriptItem::new(format!("row-{turn}"), "assistant".into(), "Agent".into(), "Done.".into());
            row.archived_phase = Some("final_answer".into());
            row.canonical_item_id = Some(format!("answer-{turn}").into());
            row
        })
        .collect();
    view.load_history(rows);
    view.project_restored_review(edits);
    view.restore_review_summaries(&timeline);
}

#[gpui_kit::test]
fn restored_edits_of_an_earlier_request_stay_off_the_newest_answer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1600.);
    let edits = [
        // Too old for the bounded timeline.
        edit("ancient", "z:changes", THIRD),
        edit("one", "a:changes", FIRST),
        edit("one", "b:changes", SECOND),
        edit("two", "c:changes", THIRD),
        // Stopped after the newest answer.
        edit("three", "d:changes", FIRST),
        edit("three", "e:changes", SECOND),
    ];
    let ids = [
        "z:changes",
        "a:changes",
        "b:changes",
        "c:changes",
        "d:changes",
        "e:changes",
        "row-two",
    ];
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let turns = [
                ("one", InputOrigin::User, true),
                ("two", InputOrigin::User, true),
                ("three", InputOrigin::User, false),
            ];
            restore(view, &turns, &edits, &["two"]);
        });
        assert_eq!(shown_cards(window, cx, &ids), ["e:changes", "row-two"]);
        assert_eq!(window.find("turn-files-title-row-two").label(), Some("Changed 1 file"));
        assert_eq!(window.find("turn-files-title-e:changes").label(), Some("Changed 2 files"));
        view.update(cx, |view, _| {
            let all = view.transcript.recorded_edits(&RecordedScope::Conversation);
            assert_eq!(all.files.len(), 6, "the Changes tab still lists every edit");
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_restored_request_shares_one_card_across_its_turns(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1600.);
    let edits = [edit("one", "a:changes", FIRST), edit("two", "b:changes", SECOND)];
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let turns = [
                ("one", InputOrigin::User, true),
                ("two", InputOrigin::Continuation, true),
            ];
            restore(view, &turns, &edits, &["two"]);
        });
        assert_eq!(shown_cards(window, cx, &["a:changes", "b:changes", "row-two"]), ["row-two"]);
        assert_eq!(window.find("turn-files-title-row-two").label(), Some("Changed 2 files"));

        // The next automatic turn after the restore still belongs to it.
        view.update(cx, |view, _| {
            view.selected_session_id = Some("session".into());
            run_turn(view, "three", InputOrigin::Continuation, &[("c:changes", THIRD)]);
        });
        assert_eq!(shown_cards(window, cx, &["row-two", "answer-three"]), ["answer-three"]);
        assert_eq!(window.find("turn-files-title-answer-three").label(), Some("Changed 3 files"));
    })
    .unwrap();
}
