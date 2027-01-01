//! Prompt-history palette: `/history` and Ctrl+R recall.

use super::*;

#[gpui_kit::test]
fn slash_history_opens_recent_thread_prompts_without_submitting(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(2);
    let previous_prompt = "Review stale diffs\nUse the current branch.";
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("history-session".into());
            view.transcript.push(TranscriptItem::new(
                "history-user-1".into(),
                "user".into(),
                "You".into(),
                previous_prompt.into(),
            ));
            view.transcript.push(TranscriptItem::new(
                "history-assistant".into(),
                "assistant".into(),
                "VT Code".into(),
                "I reviewed the changes.".into(),
            ));
            view.transcript.push(TranscriptItem::new(
                "history-user-2".into(),
                "user".into(),
                "You".into(),
                previous_prompt.into(),
            ));
            view.transcript.push(TranscriptItem::new(
                "history-user-3".into(),
                "user".into(),
                "You".into(),
                "Implement current changes".into(),
            ));
            view.focus_composer(window, cx);
            view.composer_panel
                .composer
                .update(cx, |input, cx| input.set_value("/history", window, cx));
            view.submit_prompt(window, cx);
        });
        window.render_frame(cx);
        assert!(matches!(view.read(cx).palette_panel.palette_kind, super::super::PaletteKind::PromptHistory));
        assert_eq!(view.read(cx).palette_panel.palette_groups[0].1.len(), 2, "duplicate prompts are collapsed");
        assert!(
            window
                .try_find(palette_action_id(&super::super::PaletteAction::InsertHistoryPrompt(previous_prompt.into())))
                .is_some()
        );
        assert!(
            window
                .try_find(palette_action_id(&super::super::PaletteAction::InsertHistoryPrompt(
                    "I reviewed the changes.".into()
                )))
                .is_none(),
            "assistant replies are not shown as prompt history"
        );
        view.update(cx, |view, cx| view.focus_palette_state(window, cx));
        window.render_frame(cx);
        window.press("down", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();

    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        assert_eq!(view.read(cx).composer_panel.composer.read(cx).value(), previous_prompt);
        assert!(view.read(cx).palette_panel.palette.is_none());
        expect_recent_prompts_request(&mut requests, super::super::HistoryScope::Everywhere);
        assert!(requests.try_recv().is_err(), "choosing history only restores a draft");
    })
    .unwrap();
}

#[gpui_kit::test]
fn ctrl_r_opens_prefiltered_prompt_history_with_toggle_and_restore(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(2);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("history-session".into());
            for (id, text) in [
                ("history-user-1", "Review stale diffs"),
                ("history-user-2", "Implement current changes"),
            ] {
                view.transcript
                    .push(TranscriptItem::new(id.into(), "user".into(), "You".into(), text.into()));
            }
            view.composer_panel.composer.update(cx, |input, cx| {
                input.set_value("stale", window, cx);
                input.focus(window, cx);
            });
        });
        window.render_frame(cx);
        window.press("ctrl-r", cx);
        window.render_frame(cx);
        assert!(matches!(view.read(cx).palette_panel.palette_kind, super::super::PaletteKind::PromptHistory));
        assert!(view.read(cx).palette_panel.palette.is_some());
        // Second press keeps the palette open (CLI parity: Ctrl+R cycles); the
        // seed matches one row, so the highlight stays on it.
        window.press("ctrl-r", cx);
        window.render_frame(cx);
        assert!(view.read(cx).palette_panel.palette.is_some(), "ctrl-r must not dismiss the palette");
        assert_eq!(view.read(cx).composer_panel.composer.read(cx).value(), "stale", "draft stays untouched");
        view.update(cx, |view, cx| view.focus_palette_state(window, cx));
        window.render_frame(cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();

    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        assert_eq!(view.read(cx).composer_panel.composer.read(cx).value(), "Review stale diffs");
        assert!(view.read(cx).palette_panel.palette.is_none());
        expect_recent_prompts_request(&mut requests, super::super::HistoryScope::Everywhere);
        assert!(requests.try_recv().is_err(), "choosing history only restores a draft");
    })
    .unwrap();
}
