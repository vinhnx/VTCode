//! A pane that covers the conversation must not hide a request, swallow a way
//! back to the composer, or pass old facts off as current.

use super::super::side_pane_state::SidePanePlacement;
use super::super::{ResizeEdge, SidePaneTab};
use super::*;

/// The Overview tab, maximized and focused.
fn open_covered(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<DesktopView>) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("session".into());
            view.open_side_pane_tab(SidePaneTab::Overview, window, cx);
        });
        window.render_frame(cx);
        window.click("side-pane-maximize", cx);
        window.render_frame(cx);
        let view = view.read(cx);
        assert_eq!(view.side_pane_placement(window), SidePanePlacement::Full);
        assert!(view.side_pane_contains_focus(window, cx));
    })
    .unwrap();
    (window, view)
}

#[gpui_kit::test]
fn a_covered_request_is_announced_and_escape_shows_it_before_it_can_cancel(cx: &mut TestAppContext) {
    let (window, view) = open_covered(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.event_tx
                .send(BackendEvent::Interaction(interaction_choices::tool_loop_interaction(None)))
                .unwrap();
            let _ = view.drain_events(window, cx);
        });
        window.render_frame(cx);
        assert!(window.find("side-pane-request-waiting").visible());
        assert!(view.read(cx).side_pane_contains_focus(window, cx), "typing stays where it was");
        window.press("escape", cx);
        window.render_frame(cx);
        let state = view.read(cx);
        assert_ne!(state.side_pane_placement(window), SidePanePlacement::Full);
        assert!(state.interaction_panel.interaction.is_some());
        assert!(state.interaction_panel.interaction_focus.contains_focused(window, cx));
        assert!(window.try_find("side-pane-request-waiting").is_none());
    })
    .unwrap();
    while let Ok(BackendCommand::Request { params, .. }) = requests.try_recv() {
        assert!(params.get("cancelled").is_none(), "nothing may be cancelled unseen: {params}");
    }
}

#[gpui_kit::test]
fn returning_to_the_composer_uncovers_it(cx: &mut TestAppContext) {
    let (window, view) = open_covered(cx);
    cx.update_window(window, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
        let state = view.read(cx);
        assert!(matches!(state.side_pane_placement(window), SidePanePlacement::Beside(_)));
        assert!(state.composer_panel.composer.read(cx).focus_handle(cx).is_focused(window));
        // Covering the focused composer hands focus to the pane.
        window.click("side-pane-maximize", cx);
        window.render_frame(cx);
        assert!(view.read(cx).side_pane_contains_focus(window, cx));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_keyboard_step_starts_from_the_width_on_screen(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_side_pane_tab(SidePaneTab::Overview, window, cx);
            assert!(view.set_pane_size(ResizeEdge::SidePane, 10_000., false));
        });
        window.render_frame(cx);
        let shown = |view: &DesktopView, window: &gpui_kit::Window| match view.side_pane_placement(window) {
            SidePanePlacement::Beside(width) => width,
            _ => panic!("the pane must be docked"),
        };
        let before = shown(view.read(cx), window);
        assert!(before < view.read(cx).side_pane.width, "the window must be the limit here");
        view.update(cx, |view, _| assert!(view.step_pane_size(ResizeEdge::SidePane, -10., false)));
        window.render_frame(cx);
        assert_eq!(shown(view.read(cx), window), before - 10.);
    })
    .unwrap();
}

#[gpui_kit::test]
fn side_pane_shortcuts_wait_for_an_open_dialog(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.confirm_dialogs.skills_consent_focus.focus(window, cx));
        view.update(cx, |view, _| view.confirm_dialogs.skills_consent_open = true);
        window.render_frame(cx);
        for chord in ["cmd-j", "cmd-alt-b", "cmd-shift-g"] {
            window.press(chord, cx);
            window.render_frame(cx);
            assert!(!view.read(cx).side_pane.open, "{chord} opened the pane behind the dialog");
        }
        assert!(view.read(cx).confirm_dialogs.skills_consent_focus.contains_focused(window, cx));
        view.update(cx, |view, _| view.confirm_dialogs.skills_consent_open = false);
        window.press("cmd-alt-b", cx);
        assert!(view.read(cx).side_pane.open);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_notification_click_uncovers_what_it_announces(cx: &mut TestAppContext) {
    let (window, view) = open_covered(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let request = interaction_choices::tool_loop_interaction(None);
            let target = super::super::NotificationTarget::Interaction {
                session_id: "session".into(),
                interaction_id: request.interaction_id.clone(),
            };
            view.interaction_panel.interaction = Some(request);
            view.open_notification_target(target, window, cx);
        });
        window.render_frame(cx);
        let state = view.read(cx);
        assert_ne!(state.side_pane_placement(window), SidePanePlacement::Full);
        assert!(state.interaction_panel.interaction_focus.contains_focused(window, cx));
        // A finished turn points at the thread, which is just as covered.
        window.click("side-pane-maximize", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).side_pane_placement(window), SidePanePlacement::Full);
        view.update(cx, |view, cx| {
            let target = super::super::NotificationTarget::Thread { session_id: "session".into() };
            view.open_notification_target(target, window, cx);
        });
        window.render_frame(cx);
        assert_ne!(view.read(cx).side_pane_placement(window), SidePanePlacement::Full);
    })
    .unwrap();
}

/// Settings, the browser, and dialogs only cover the pane for a while. Leaving
/// one is not a request for the composer.
#[gpui_kit::test]
fn a_covering_pane_is_still_there_after_a_page_or_dialog_closes(cx: &mut TestAppContext) {
    let (window, view) = open_covered(cx);
    cx.update_window(window, |_, window, cx| {
        let check = |what: &str, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
            window.render_frame(cx);
            let state = view.read(cx);
            assert_eq!(state.side_pane_placement(window), SidePanePlacement::Full, "{what}");
            assert!(state.side_pane_contains_focus(window, cx), "{what}");
        };
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        view.update(cx, |view, cx| view.close_settings(window, cx));
        check("settings closed", window, cx);
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        window.press("escape", cx);
        check("escape from settings", window, cx);
        view.update(cx, |view, cx| view.open_thread_browser(window, cx));
        window.render_frame(cx);
        view.update(cx, |view, cx| view.close_browser(window, cx));
        check("browser closed", window, cx);
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        view.update(cx, |view, cx| view.open_side_pane_tab(SidePaneTab::Activity, window, cx));
        check("tab opened from settings", window, cx);
        view.update(cx, |view, _| view.confirm_dialogs.skills_consent_open = true);
        view.update(cx, |view, cx| view.dismiss_skills_consent(window, cx));
        check("dialog dismissed", window, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn composer_menus_and_search_jumps_uncover_what_they_show(cx: &mut TestAppContext) {
    let (window, view) = open_covered(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.transcript.push(TranscriptItem::new(
                "found".into(),
                "assistant".into(),
                "Agent".into(),
                "needle".into(),
            ));
            view.open_prompt_history(window, cx);
        });
        window.render_frame(cx);
        let state = view.read(cx);
        assert!(state.palette_panel.palette.is_some());
        assert_ne!(state.side_pane_placement(window), SidePanePlacement::Full);
        assert!(state.composer_panel.composer.read(cx).focus_handle(cx).is_focused(window));
        view.update(cx, |view, cx| view.close_palette(window, cx));

        view.update(cx, |view, _| view.side_pane.maximized = true);
        view.update(cx, |view, cx| {
            assert!(!view.jump_to_transcript_item("missing", window, cx));
            assert_eq!(view.side_pane_placement(window), SidePanePlacement::Full, "nothing to show");
            assert!(view.jump_to_transcript_item("found", window, cx));
            assert_ne!(view.side_pane_placement(window), SidePanePlacement::Full);
        });
    })
    .unwrap();
}

/// A page hides the pane only for now, so what it opens must not end up
/// behind the pane when the page closes.
#[gpui_kit::test]
fn a_thread_chosen_on_a_page_is_uncovered_when_the_page_closes(cx: &mut TestAppContext) {
    let (window, view) = open_covered(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_thread_browser(window, cx);
            view.uncover_conversation(window, cx);
            view.close_browser(window, cx);
            assert_ne!(view.side_pane_placement(window), SidePanePlacement::Full);
        });
    })
    .unwrap();
}
