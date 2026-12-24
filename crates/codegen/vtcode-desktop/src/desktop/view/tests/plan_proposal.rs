use super::super::PaneTarget;
use super::*;
use vtcode_desktop_protocol::{InteractionChoice, InteractionKind, InteractionRequest};

/// Production-faithful plan approval: `PlanApproval` kind with the service's
/// bounded summary lines plus the full normalized markdown the expander shows.
fn plan_approval_interaction(id: &str, plan_markdown: Option<&str>) -> InteractionRequest {
    InteractionRequest {
        session_id: "session".into(),
        turn_id: vtcode_desktop_protocol::SESSION_START_TURN_ID.into(),
        interaction_id: id.into(),
        kind: InteractionKind::PlanApproval,
        wizard: false,
        title: "Ready to code?".into(),
        details: vec![
            "A plan is ready to execute. Would you like to proceed?".into(),
            "Summary: Refine the plan viewer for clarity.".into(),
        ],
        choices: vec![
            InteractionChoice {
                id: "execute".into(),
                label: "Yes, implement this plan".into(),
                description: Some("Continue with the current context and confirmation policy.".into()),
                recommended: true,
            },
            InteractionChoice {
                id: "stay".into(),
                label: "No, stay in Plan mode".into(),
                description: Some("Return to planning and revise the plan.".into()),
                recommended: false,
            },
        ],
        steps: Vec::new(),
        selected_choice_id: Some("execute".into()),
        selected_choice_ids: vec!["execute".into()],
        plan_markdown: plan_markdown.map(str::to_string),
    }
}

#[gpui_kit::test]
fn the_plan_link_hides_without_viewable_markdown(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    // None, empty, and blank all hide: only real content earns the link.
    for (id, markdown) in [
        ("plan-none", None),
        ("plan-empty", Some("")),
        ("plan-blank", Some("  \n ")),
    ] {
        deliver(&view, plan_approval_interaction(id, markdown), cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("interaction-plan-open").is_none(), "{id}: no link without viewable markdown");
            assert_eq!(view.read(cx).shown_plan(), None, "{id}: nothing to show in the tab");
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn the_full_proposal_opens_beside_the_request(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    deliver(&view, plan_approval_interaction("plan-1", Some("# Retry plan\n\nWrap generate in retry.")), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("interaction-plan-open").label(), Some("Show full plan"));
        assert_eq!(window.find("interaction-plan-open").checked(), Some(false));
        window.click("interaction-plan-open", cx);
        window.render_frame(cx);
        let spoken = window.find("plan-text").label().unwrap_or_default().to_owned();
        assert!(spoken.contains("Wrap generate in retry."), "plan body is exposed: {spoken}");
        assert_eq!(window.find("interaction-plan-open").checked(), Some(true));
        assert!(window.find("choice-execute").visible(), "the decision stays in reach");
        window.click("plan-copy", cx);
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("# Retry plan\n\nWrap generate in retry."));
    })
    .unwrap();
    deliver(&view, plan_approval_interaction("plan-2", Some("# Second plan\n\nSecond body.")), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let spoken = window.find("plan-text").label().unwrap_or_default().to_owned();
        assert!(spoken.contains("Second body."), "the open tab follows the new proposal: {spoken}");
    })
    .unwrap();
}

fn push_row(view: &mut DesktopView, id: &str, role: &str, text: &str) {
    view.transcript
        .push(TranscriptItem::new(id.into(), role.into(), "Plan".into(), text.into()));
}

#[gpui_kit::test]
fn each_plan_card_opens_its_own_plan(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            for (id, text) in [
                ("old", "# Old plan\n\nFirst idea."),
                ("new", "# New plan\n\nBetter idea."),
            ] {
                push_row(view, id, "assistant", text);
                view.note_plan_row(id);
            }
            cx.notify();
        });
        window.render_frame(cx);
        window.click("plan-open-old", cx);
        window.render_frame(cx);
        assert!(window.find("plan-text-old").label().unwrap().contains("First idea."));
        assert_eq!(window.find("plan-open-old").checked(), Some(true));
        assert_eq!(window.find("plan-open-new").checked(), Some(false));
        assert_eq!(window.find("plan-note").label(), Some("A newer plan is available"));

        window.click("plan-show-newest", cx);
        window.render_frame(cx);
        assert!(window.find("plan-text-new").visible());
        assert!(window.try_find("plan-note").is_none());
        assert_eq!(window.find("plan-open-new").checked(), Some(true));

        view.update(cx, |view, cx| {
            push_row(view, "question", "user", "Is this still right?");
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("plan-note").label(), Some("Not updated since your last message"));
    })
    .unwrap();
}

/// The approval brings its own copy of the plan, which can differ from the card
/// in details such as an added checklist.
#[gpui_kit::test]
fn the_card_of_the_plan_that_waits_for_approval_is_the_newest(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            push_row(view, "earlier", "assistant", "# Earlier plan");
            view.note_plan_row("earlier");
            push_row(view, "ask", "user", "Plan it again");
            view.set_loose_plan(Some("# Plan without a card"));
            assert_eq!(view.newest_plan().unwrap().row_id, None, "the user wrote since the last card");
            push_row(view, "current", "assistant", "# Plan");
            view.note_plan_row("current");
            view.set_loose_plan(Some("# Plan\n\n- [ ] Step"));
            cx.notify();
        });
        window.render_frame(cx);
        window.click("plan-open-current", cx);
        window.render_frame(cx);
        assert_eq!(window.find("plan-open-current").checked(), Some(true));
        assert!(window.try_find("plan-note").is_none(), "nothing is newer");
        assert!(window.try_find("plan-show-newest").is_none());
        view.update(cx, |view, cx| view.open_pane_target(PaneTarget::Plan { row_id: None }, window, cx));
        assert_eq!(view.read(cx).shown_plan().unwrap().text, "# Plan\n\n- [ ] Step", "what is approved is shown");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_restored_plan_is_the_newest_until_another_is_written(cx: &mut TestAppContext) {
    use vtcode_exec_events::{ItemCompletedEvent, PlanItem, ThreadEvent, ThreadItem, ThreadItemDetails};
    let saved = |text: &str| {
        vtcode_exec_events::VersionedThreadEvent::new(ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem {
                context: None,
                id: "plan".into(),
                details: ThreadItemDetails::Plan(PlanItem { text: text.into() }),
            },
        }))
    };
    let (_, view) = open_desktop(cx);
    cx.update_entity(&view, |view, _| {
        assert_eq!(view.shown_plan(), None);
        view.restore_plan(&[saved("First"), saved("Second"), saved(" ")]);
        assert_eq!(view.shown_plan().unwrap().text, "Second");
        push_row(view, "later", "assistant", "Third");
        view.note_plan_row("later");
        assert_eq!(view.shown_plan().unwrap().row_id.as_deref(), Some("later"));
    });
}

#[gpui_kit::test]
fn interaction_header_cards_actions_share_left_spine(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    deliver(&view, plan_approval_interaction("plan-spine", Some("# Plan\n\nBody.")), cx);
    focus_panel(&view, window, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let title = window.find("interaction-title-row").bounds();
        let card = window.find("choice-execute").bounds();
        let open = window.find("interaction-plan-open").bounds();
        let cancel = window.find("cancel-interaction").bounds();
        assert!(
            (title.origin.x - card.origin.x).abs() <= px(1.),
            "title and cards share one left spine: title={title:?} card={card:?}"
        );
        assert!(
            (title.origin.x - open.origin.x).abs() <= px(1.),
            "title and plan link share one left spine: title={title:?} open={open:?}"
        );
        assert!(
            (title.origin.x - cancel.origin.x).abs() <= px(1.),
            "title and decision row share one left spine: title={title:?} cancel={cancel:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn plan_edit_button_hides_without_viewable_markdown(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    for (id, markdown) in [
        ("plan-none", None),
        ("plan-empty", Some("")),
        ("plan-blank", Some("  \n ")),
    ] {
        deliver(&view, plan_approval_interaction(id, markdown), cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("interaction-plan-edit").is_none(),
                "{id}: no edit button without viewable markdown"
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn plan_edit_round_trip_locks_panel_until_reshow(cx: &mut TestAppContext) {
    use crate::desktop::transport::InteractionResponseIdentity;

    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _cx| {
        view.backend = Some(BackendHandle { commands });
    });
    deliver(&view, plan_approval_interaction("plan-1", Some("# First plan\n\nFirst body.")), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("interaction-plan-edit").label(), Some("Edit plan"));
        window.click("interaction-plan-edit", cx);
        window.render_frame(cx);
        assert!(view.read(cx).interaction_panel.interaction_edit_pending, "edit locks the panel");
        assert_eq!(view.read(cx).status, "Editing plan…");
        assert!(window.find("interaction-response-status").visible());
    })
    .unwrap();

    let BackendCommand::Request { method, params } = requests.try_recv().expect("edit sends a hotkey response") else {
        panic!("expected interaction response");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::INTERACTION_RESPOND);
    assert_eq!(params["interactionId"], json!("plan-1"));
    assert_eq!(params["hotkey"], json!("launch_editor"));
    assert_eq!(params["choiceIds"], json!([]));
    assert_eq!(params["cancelled"], json!(false));
    assert!(requests.try_recv().is_err(), "edit sends exactly one response");

    // A second edit while locked sends nothing.
    view.update(cx, |view, cx| view.submit_interaction_hotkey(cx));
    assert!(requests.try_recv().is_err(), "the edit lock suppresses repeat signals");

    // The service accepted the edit: the panel stays on the editing copy
    // instead of clearing while the external editor is open.
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::InteractionResponded {
                identity: InteractionResponseIdentity {
                    session_id: "session".into(),
                    turn_id: vtcode_desktop_protocol::SESSION_START_TURN_ID.into(),
                    interaction_id: "plan-1".into(),
                    cancelled: false,
                },
                error: None,
            },
            cx,
        );
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("interaction-plan-edit").is_some(), "the panel stays through the edit round-trip");
        assert_eq!(window.find("interaction-plan-edit").disabled(), Some(true), "controls stay locked");
        assert_eq!(view.read(cx).status, "Editing plan…");
        assert!(
            view.read(cx).interaction_panel.pending_interaction_response.is_some(),
            "the pending lock survives the ack"
        );
    })
    .unwrap();

    // The re-shown approval unlocks the panel with the edited proposal.
    deliver(&view, plan_approval_interaction("plan-2", Some("# Second plan\n\nSecond body.")), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!view.read(cx).interaction_panel.interaction_edit_pending, "re-show clears the edit lock");
        assert_ne!(window.find("interaction-plan-edit").disabled(), Some(true), "re-show unlocks the controls");
        assert!(window.try_find("interaction-response-status").is_none(), "re-show clears the editing copy");
        window.click("interaction-plan-open", cx);
        window.render_frame(cx);
        let viewer = window.find("plan-text");
        let spoken = viewer.label().unwrap_or_default();
        assert!(spoken.contains("Second body."), "re-show carries the edited proposal: {spoken}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn plan_edit_lock_releases_only_on_terminal_turn_end(cx: &mut TestAppContext) {
    use crate::desktop::transport::InteractionResponseIdentity;

    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _cx| {
        view.backend = Some(BackendHandle { commands });
    });
    let ack = || BackendEvent::InteractionResponded {
        identity: InteractionResponseIdentity {
            session_id: "session".into(),
            turn_id: vtcode_desktop_protocol::SESSION_START_TURN_ID.into(),
            interaction_id: "plan-1".into(),
            cancelled: false,
        },
        error: None,
    };
    let turn_status = |turn_id: &str, status: &str, restarted: bool| {
        BackendEvent::TurnStatus(json!({
            "sessionId": "session",
            "turnId": turn_id,
            "status": status,
            "restarted": restarted,
        }))
    };
    let start_turn = vtcode_desktop_protocol::SESSION_START_TURN_ID;

    // Lock the panel in the edit round-trip.
    deliver(&view, plan_approval_interaction("plan-1", Some("# First plan\n\nFirst body.")), cx);
    view.update(cx, |view, cx| view.submit_interaction_hotkey(cx));
    assert!(matches!(requests.try_recv(), Ok(BackendCommand::Request { .. })), "edit sends a hotkey response");
    view.update(cx, |view, cx| view.handle_backend_event(ack(), cx));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).interaction_panel.interaction_edit_pending, "ack locks the panel for the edit");
        // Blocked, recovered, running, and foreign-turn ends still hold (or
        // never held) this approval wait: the lock stays.
        for (turn_id, status, restarted) in [
            (start_turn, "blocked", false),
            (start_turn, "failed", true),
            (start_turn, "running", false),
            ("other-turn", "completed", false),
        ] {
            view.update(cx, |view, cx| view.handle_backend_event(turn_status(turn_id, status, restarted), cx));
            assert!(view.read(cx).interaction_panel.interaction_edit_pending, "{status} keeps the edit lock");
        }
        // A terminal end of this turn without a re-show (stop, error) releases
        // the stranded panel instead of locking it on "Editing plan…" forever.
        view.update(cx, |view, cx| view.handle_backend_event(turn_status(start_turn, "failed", false), cx));
        window.render_frame(cx);
        assert!(!view.read(cx).interaction_panel.interaction_edit_pending, "terminal failure releases the lock");
        assert!(view.read(cx).interaction_panel.interaction.is_none(), "the stranded panel clears");
        assert!(window.try_find("interaction-plan-edit").is_none());
    })
    .unwrap();

    // Same release for the completed label on a fresh lock.
    deliver(&view, plan_approval_interaction("plan-1", Some("# First plan\n\nFirst body.")), cx);
    view.update(cx, |view, cx| view.submit_interaction_hotkey(cx));
    assert!(matches!(requests.try_recv(), Ok(BackendCommand::Request { .. })), "re-edit sends again");
    view.update(cx, |view, cx| view.handle_backend_event(ack(), cx));
    view.update(cx, |view, cx| view.handle_backend_event(turn_status(start_turn, "completed", false), cx));
    cx.update_window(window, |_, _, cx| {
        assert!(!view.read(cx).interaction_panel.interaction_edit_pending, "terminal completion releases the lock");
        assert!(view.read(cx).interaction_panel.interaction.is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn plan_edit_rejection_unlocks_panel_for_retry(cx: &mut TestAppContext) {
    use crate::desktop::transport::InteractionResponseIdentity;

    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _cx| {
        view.backend = Some(BackendHandle { commands });
    });
    deliver(&view, plan_approval_interaction("plan-1", Some("# First plan\n\nFirst body.")), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("interaction-plan-edit", cx);
    })
    .unwrap();
    assert!(matches!(requests.try_recv(), Ok(BackendCommand::Request { .. })), "edit sends a hotkey response");

    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::InteractionResponded {
                identity: InteractionResponseIdentity {
                    session_id: "session".into(),
                    turn_id: vtcode_desktop_protocol::SESSION_START_TURN_ID.into(),
                    interaction_id: "plan-1".into(),
                    cancelled: false,
                },
                error: Some("interaction hotkey is invalid".into()),
            },
            cx,
        );
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!view.read(cx).interaction_panel.interaction_edit_pending, "rejection clears the edit lock");
        assert_eq!(view.read(cx).error.as_deref(), Some("interaction hotkey is invalid"));
        assert_ne!(window.find("interaction-plan-edit").disabled(), Some(true), "edit re-enables after the rejection");
        window.click("interaction-plan-edit", cx);
    })
    .unwrap();
    assert!(matches!(requests.try_recv(), Ok(BackendCommand::Request { .. })), "rejected edit retries");
}
