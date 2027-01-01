//! Interaction overflow guards: shared-Escape cancellation and the capped,
//! scrollable interaction body for long choice lists. Also hosts the
//! choice-row render and free-form presentation arrival tests moved out of
//! `interaction_choices` to keep that file under the length gate.

use super::interaction_choices::{question_interaction, tool_loop_interaction};
use super::*;

/// `interaction` with 24 filler rows appended past the tool-loop choices.
/// The render path reads the first step's choices for non-wizard prompts, so
/// the rows go there — mirrored onto the top-level list like the service
/// sends them. Filler rows carry descriptions in one variant to make them
/// tall enough to overflow the cap.
fn long_interaction(descriptions: bool) -> vtcode_desktop_protocol::InteractionRequest {
    let mut interaction = tool_loop_interaction(Some("grant-40"));
    for index in 0..24 {
        let choice = vtcode_desktop_protocol::InteractionChoice {
            id: format!("bulk-{index}"),
            label: format!("Bulk choice {index}"),
            description: descriptions.then(|| "Filler row that only exists to push the list past the cap".to_string()),
            recommended: false,
        };
        interaction.choices.push(choice.clone());
        interaction.steps[0].choices.push(choice);
    }
    interaction
}

#[gpui_kit::test]
fn escape_cancels_the_interaction_without_panel_focus(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _cx| {
        view.backend = Some(BackendHandle { commands });
    });
    deliver(&view, tool_loop_interaction(Some("grant-40")), cx);
    // The shared escape chain owns dismissal wherever focus lives: with the
    // composer focused (not the panel), Escape still cancels the pending
    // approval instead of arming the draft clear.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.composer_panel.composer.update(cx, |state, cx| state.focus(window, cx));
        });
        window.press("escape", cx);
    })
    .unwrap();
    let BackendCommand::Request { method, params } = requests
        .try_recv()
        .expect("escape from the composer cancels the pending prompt")
    else {
        panic!("expected interaction response");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::INTERACTION_RESPOND);
    assert_eq!(params["cancelled"], json!(true));
    assert!(requests.try_recv().is_err(), "the shared escape sends exactly one response");
}

#[gpui_kit::test]
fn long_choice_lists_scroll_inside_a_capped_panel(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    // Far past the cap: the body must scroll instead of stretching the
    // composer into the transcript.
    deliver(&view, long_interaction(true), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let body = window.find("interaction-body").bounds();
        assert!(body.size.height <= px(361.), "the scroll body caps at the shared list height: body={body:?}");
        let panel = window.find("runtime-interaction").bounds();
        assert!(panel.size.height < px(560.), "header, capped body, and decision row stay compact: panel={panel:?}");
        // The decision row stays pinned below the scroll region: cancelling
        // and confirming never scroll out of reach.
        let cancel = window.find("cancel-interaction").bounds();
        let body_bottom = body.origin.y + body.size.height;
        assert!(cancel.origin.y >= body_bottom, "decision row sits below the scroll body");
        let hint = window.find("interaction-keyboard-hint").bounds();
        assert!(hint.origin.y >= body_bottom, "keyboard hint stays pinned below the scroll body");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_new_interaction_opens_the_scrolled_body_at_its_top(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    deliver(&view, long_interaction(false), cx);
    // Simulate the reader having scrolled the long list before responding.
    view.update(cx, |view, _| {
        view.interaction_panel.interaction_scroll.set_offset(point(px(0.), px(240.)));
        assert_eq!(view.interaction_panel.interaction_scroll.offset().y, px(240.));
    });
    // A follow-up prompt renders fresh content: the stale offset must not
    // carry into it. The follow-up needs its own interaction id — the
    // delivery handler dedupes repeats of the same prompt.
    let mut follow_up = long_interaction(false);
    follow_up.interaction_id = "tool-loop-follow-up".into();
    deliver(&view, follow_up, cx);
    view.update(cx, |view, _| {
        assert_eq!(
            view.interaction_panel.interaction_scroll.offset().y,
            px(0.),
            "a new interaction opens its body at the top"
        );
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("runtime-interaction").is_some());
    })
    .unwrap();
}

/// A crowded approval (the command-confirmation shape from the bug report:
/// environment row, `sh` command block, and two prose details, plus a long
/// choice list) must show every detail at full height. Before the fix the
/// detail wrappers used `overflow_hidden`, which made them collapse to the
/// font's em box (or zero under flex pressure) and clipped the text's
/// ascenders and wrapped lines. Overflow belongs to the scroll body.
#[gpui_kit::test]
fn crowded_interaction_never_clips_detail_text(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1600., 1000.);
    let mut interaction = tool_loop_interaction(Some("grant-40"));
    interaction.title = "Would you like to run the following command?".into();
    interaction.details = vec![
        "Environment: default policy".into(),
        "`$ bun x markdownlint-cli2 README.md`".into(),
        "No additional details were provided. Review the action above before allowing.".into(),
        "Choose how to handle this run:".into(),
    ];
    let long_desc = "Sync facts and mermaid sketch to checkout truth -> files: [ README.md ] -> verify: [ rg -n \"0-185-0\" README.md ]";
    for choice in interaction.choices.iter_mut().chain(interaction.steps[0].choices.iter_mut()) {
        choice.description = Some(long_desc.to_string());
    }
    for index in 0..8 {
        let choice = vtcode_desktop_protocol::InteractionChoice {
            id: format!("bulk-{index}"),
            label: format!("Bulk choice {index}"),
            description: Some(long_desc.to_string()),
            recommended: false,
        };
        interaction.choices.push(choice.clone());
        interaction.steps[0].choices.push(choice);
    }
    deliver(&view, interaction, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let body = window.find("interaction-body").bounds();
        assert!(body.size.height <= px(361.), "body stays capped: {body:?}");
        // Every detail keeps a full line box; the code block is taller still.
        for index in 0..4 {
            let detail = window.find(format!("interaction-detail-{index}")).bounds();
            assert!(detail.size.height >= px(20.), "detail {index} must keep its full line height, got {detail:?}");
        }
        let code = window.find("interaction-detail-1").bounds();
        assert!(code.size.height > px(40.), "the command block keeps its full height: {code:?}");
        // The panel scrolls instead of shaving text off the details.
        let max_offset = view.read(cx).interaction_panel.interaction_scroll.max_offset();
        assert!(max_offset.y > px(0.), "crowded content scrolls inside the capped body: {max_offset:?}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn arrow_navigation_keeps_the_highlighted_choice_in_view(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    // 27 rows (3 tool-loop + 24 bulk): bulk-9 sits at index 12.
    deliver(&view, long_interaction(true), cx);
    focus_panel(&view, window, cx);
    // Walking the highlight down past the capped body must reveal each
    // landing row: Confirm commits the highlight, so an off-screen highlight
    // would submit a choice the reader never saw.
    cx.update_window(window, |_, window, cx| {
        for _ in 0..12 {
            window.press("down", cx);
            window.render_frame(cx);
        }
        let body = window.find("interaction-body").bounds();
        let highlighted = window.find("choice-bulk-9").bounds();
        assert!(
            highlighted.top() >= body.top() - px(1.) && highlighted.bottom() <= body.bottom() + px(1.),
            "the highlighted row stays inside the capped body: row={highlighted:?} body={body:?}"
        );
    })
    .unwrap();
    view.update(cx, |view, _| {
        assert!(
            view.interaction_panel.interaction_scroll.offset().y < px(0.),
            "walking past the cap scrolls the body"
        );
    });
    // Walking back up reveals each landing row again (minimal scroll: the
    // body may rest a little below its top while the highlight stays visible).
    cx.update_window(window, |_, window, cx| {
        for _ in 0..12 {
            window.press("up", cx);
            window.render_frame(cx);
        }
        let body = window.find("interaction-body").bounds();
        let highlighted = window.find("choice-grant-40").bounds();
        assert!(
            highlighted.top() >= body.top() - px(1.) && highlighted.bottom() <= body.bottom() + px(1.),
            "walking back up keeps the first row visible: row={highlighted:?} body={body:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn choice_rows_show_inline_descriptions_with_service_default_preselected(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    deliver(&view, tool_loop_interaction(Some("grant-20")), cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let options = window.find("interaction-choice-options");
        assert_eq!(options.role(), Some(gpui_kit::Role::RadioGroup));
        assert_eq!(options.label(), Some("Tool Loop Limit Reached"));
        // The service-selected row — not the first row — carries the default.
        assert_eq!(window.find("choice-grant-40").selected(), Some(false));
        assert_eq!(window.find("choice-grant-20").selected(), Some(true));
        assert_eq!(window.find("choice-stop").selected(), Some(false));
        // Every description renders inline in the tree: no hover tooltip owns
        // decision-critical copy.
        for id in ["choice-desc-grant-40", "choice-desc-grant-20", "choice-desc-stop"] {
            assert!(window.find(id).visible(), "{id} description renders inline");
        }
        assert!(window.find("interaction-keyboard-hint").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn question_step_freeform_default_and_placeholder_reach_answer_field(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let mut interaction = question_interaction(true);
    interaction.steps[0].freeform_label = Some("Custom note".into());
    interaction.steps[0].freeform_placeholder = Some("Timeout ms".into());
    interaction.steps[0].freeform_default = Some("25600".into());
    // `mask_input` rides the wire for clients that can render it; the desktop
    // textarea cannot mask (gpui-base limitation pinned in submit.rs), so
    // this test pins only the presentation the desktop actually applies.
    interaction.steps[0].mask_input = true;
    // Drive the real drain path (arrival handling lives there, not in
    // `handle_backend_event`). A stale private draft from an earlier prompt
    // must never survive into the next interaction; the step's own service
    // default replaces it.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some(interaction.session_id.clone());
            view.question_answer
                .update(cx, |input, cx| input.set_value("stale private draft", window, cx));
            view.event_tx.send(BackendEvent::Interaction(interaction)).unwrap();
            let _batch_full = view.drain_events(window, cx);
        });
    })
    .unwrap();
    cx.update_window(window, |_, _, cx| {
        let answer = view.read(cx).question_answer.read(cx);
        assert_eq!(answer.value(), "25600", "the step default pre-fills the answer field");
        assert_eq!(answer.presentation().placeholder().as_str(), "Timeout ms");
        assert!(!answer.presentation().is_masked(), "desktop textarea cannot mask (gpui-base limitation)");
    })
    .unwrap();
}

/// Long command-confirmation details own no nested scroll: the capped
/// interaction body scrolls the whole command block at its natural height. A
/// transcript-style 24rem code-block cap (384px) is taller than the 360px body
/// cap, so the body mask sliced the command mid-line, hid its bottom border and
/// padding, and trapped wheel input in a scroll region offset from the body's.
#[gpui_kit::test]
fn long_command_detail_scrolls_with_the_interaction_body(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1600., 1000.);
    let mut interaction = tool_loop_interaction(Some("grant-20"));
    interaction.title = "Would you like to run the following command?".into();
    let command = (0..24)
        .map(|index| {
            format!("rg -n 'token-{index}' crates/codegen/vtcode-desktop/src/desktop/view/interaction_render.rs")
        })
        .collect::<Vec<_>>()
        .join(" && ");
    interaction.details = vec![
        "Environment: default policy".into(),
        format!("`$ {command}`"),
        "Choose how to handle this run:".into(),
    ];
    deliver(&view, interaction, cx);
    let (body_bottom, detail_bottom) = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let body = window.find("interaction-body").bounds();
            assert!(body.size.height <= px(361.), "body stays capped: {body:?}");
            let command_detail = window.find("interaction-detail-1").bounds();
            assert!(
                command_detail.size.height > px(400.),
                "the command block grows to its natural height instead of the transcript 24rem cap: {command_detail:?}"
            );
            let body_bottom = body.bottom();
            let hint = window.find("interaction-keyboard-hint").bounds();
            let cancel = window.find("cancel-interaction").bounds();
            let confirm = window.find("confirm-interaction").bounds();
            assert!(
                hint.top() >= body_bottom && cancel.top() >= body_bottom && confirm.top() >= body_bottom,
                "the pinned footer stays below the scroll body: body={body:?} hint={hint:?} cancel={cancel:?} confirm={confirm:?}"
            );
            let detail_bottom = command_detail.bottom();
            let gap = detail_bottom - body_bottom;
            assert!(gap > px(0.), "precondition: the long command extends past the body at rest");
            let max_offset = view.read(cx).interaction_panel.interaction_scroll.max_offset();
            assert!(
                max_offset.y >= gap,
                "the body scroller can reveal the command's bottom edge: max_offset={max_offset:?} gap={gap:?}"
            );
            (body_bottom, detail_bottom)
        })
        .unwrap();
    // Scroll the body just enough to bring the command's own bottom border and
    // padding inside the viewport; the detail must end within the body mask
    // instead of extending past it.
    view.update(cx, |view, _| {
        view.interaction_panel
            .interaction_scroll
            .set_offset(point(px(0.), -(detail_bottom - body_bottom)));
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let body = window.find("interaction-body").bounds();
        let detail = window.find("interaction-detail-1").bounds();
        assert!(
            detail.bottom() <= body.bottom() + px(1.),
            "scrolling the body reveals the command's bottom edge: detail={detail:?} body={body:?}"
        );
        assert!(
            detail.bottom() >= body.top(),
            "the command's bottom edge stays within the body viewport: detail={detail:?} body={body:?}"
        );
    })
    .unwrap();
}
