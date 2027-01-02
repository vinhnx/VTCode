use super::super::shortcuts::{CommandId, action, bindings};
use super::*;
use std::collections::BTreeMap;

#[gpui_kit::test]
fn shortcut_search_filters_rows_and_reports_empty_results(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
        select_settings_category(window, SettingsTab::Shortcuts, cx);
        window.render_frame(cx);
        assert!(window.try_find("shortcut-row-model").is_some());
        assert!(window.try_find("shortcut-empty").is_none());
        view.update(cx, |view, cx| {
            view.shortcut_editor
                .shortcut_search_input
                .update(cx, |input, cx| input.set_value("zen", window, cx));
        });
        window.render_frame(cx);
        assert!(window.try_find("shortcut-row-zen_mode").is_some());
        assert!(window.try_find("shortcut-row-model").is_none());
        assert!(window.try_find("shortcut-empty").is_none());
        view.update(cx, |view, cx| {
            view.shortcut_editor
                .shortcut_search_input
                .update(cx, |input, cx| input.set_value("toggle palette", window, cx));
        });
        window.render_frame(cx);
        assert!(window.try_find("shortcut-row-zen_mode").is_none());
        assert_eq!(window.find("shortcut-empty").role(), Some(gpui_kit::Role::Status));
        assert_eq!(window.find("shortcut-empty").label(), Some("No shortcuts match \"toggle palette\"."));
        view.update(cx, |view, cx| {
            view.shortcut_editor
                .shortcut_search_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        });
        window.render_frame(cx);
        assert!(window.try_find("shortcut-row-model").is_some());
        assert!(window.try_find("shortcut-empty").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn shortcut_usage_hint_is_a_footer_outside_the_group_surface(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
        select_settings_category(window, SettingsTab::Shortcuts, cx);
        window.render_frame(cx);
        let group = window.find("keyboard-shortcuts-group").bounds();
        let hint = window.find("shortcut-footer-hint").bounds();
        let search = window.find("shortcut-search").bounds();
        // The hint trails the table inside the same accessible group, on the
        // title's leading edge and flush with the group's bottom edge (a Kit
        // footer sits outside the padded surface). If it were still a body
        // child it would be inset by the card's p_6 and sit above its bottom.
        assert!(
            hint.origin.y > search.origin.y + search.size.height,
            "usage hint trails the shortcut table: hint={hint:?} search={search:?}"
        );
        assert!(
            (hint.origin.x - group.origin.x).abs() <= px(1.),
            "hint shares the title spine, not the body inset: hint={hint:?} group={group:?}"
        );
        assert!(
            (group.origin.y + group.size.height - (hint.origin.y + hint.size.height)).abs() <= px(1.),
            "hint is the trailing footer of the group: hint={hint:?} group={group:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn shortcut_capture_suppresses_bound_chords_and_rejects_reserved(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
        select_settings_category(window, SettingsTab::Shortcuts, cx);
        let sidebar_open = view.read(cx).pane_layout.sidebar_open;
        window.click("shortcut-edit-commands", cx);
        window.render_frame(cx);
        assert!(view.read(cx).shortcut_editor.shortcut_capture.is_some(), "pencil click arms capture");
        assert!(
            view.read(cx)
                .shortcut_editor
                .shortcut_capture_focus
                .contains_focused(window, cx),
            "pill holds focus while capturing"
        );
        window.press("tab", cx);
        window.render_frame(cx);
        window.render_frame(cx);
        assert!(
            !view
                .read(cx)
                .shortcut_editor
                .shortcut_capture_focus
                .contains_focused(window, cx),
            "tab moves focus on"
        );
        assert!(view.read(cx).shortcut_editor.shortcut_message.is_none(), "tab never commits nor errors");
        assert!(window.try_find("shortcut-capture-commands").is_none(), "tabbing away hides the pill");
        assert!(window.try_find("shortcut-badge-commands").is_some());
        assert!(window.try_find("shortcut-search").is_some());
        window.click("shortcut-edit-commands", cx);
        window.render_frame(cx);
        window.press("cmd-b", cx);
        window.render_frame(cx);
        assert!(
            view.read(cx)
                .shortcut_editor
                .shortcut_message
                .as_ref()
                .unwrap()
                .contains("already assigned")
        );
        assert!(view.read(cx).shortcut_editor.shortcut_capture.is_some(), "rejections keep capturing");
        assert_eq!(view.read(cx).pane_layout.sidebar_open, sidebar_open, "captured chords stay inert inside settings");
        window.press("left", cx);
        window.render_frame(cx);
        assert!(window.try_find("shortcut-search").is_some(), "arrows never navigate away mid-capture");
        assert!(view.read(cx).shortcut_editor.shortcut_capture.is_some());
        window.press("cmd-f", cx);
        window.render_frame(cx);
        assert!(view.read(cx).palette_panel.palette.is_none(), "settings search never opens mid-capture");
        assert!(view.read(cx).shortcut_editor.shortcut_capture.is_some());
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(
            view.read(cx)
                .shortcut_editor
                .shortcut_message
                .as_ref()
                .unwrap()
                .contains("include cmd")
        );
        assert!(view.read(cx).shortcut_editor.shortcut_capture.is_some(), "typing-only keys keep capturing");
        window.press("cmd-z", cx);
        window.render_frame(cx);
        assert!(
            view.read(cx)
                .shortcut_editor
                .shortcut_message
                .as_ref()
                .unwrap()
                .contains("reserved")
        );
        assert!(view.read(cx).shortcut_editor.shortcut_capture.is_some());
        assert!(window.try_find("shortcut-search").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn direct_action_dispatch_bypasses_key_context_suppression(cx: &mut TestAppContext) {
    // GPUI builds the dispatch path from focus and a key_context only selects a
    // *binding*; a typed Action dispatched directly ignores contexts entirely.
    // The capture pill removes the DESKTOP/SETTINGS contexts, so cmd-b is inert
    // as a keystroke, yet native menus and command deeplinks dispatch the very
    // same ToggleSidebar Action directly and must still reach the root handler.
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        select_settings_category(window, SettingsTab::Shortcuts, cx);
        window.click("shortcut-edit-commands", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| assert!(view.read(cx).shortcut_editor.shortcut_capture.is_some(), "pencil click arms capture"));
    let sidebar_open = cx.update(|cx| view.read(cx).pane_layout.sidebar_open);

    cx.update_window(window, |_, window, cx| window.press("cmd-b", cx)).unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    cx.update(|cx| {
        assert!(
            view.read(cx)
                .shortcut_editor
                .shortcut_message
                .as_ref()
                .is_some_and(|message| message.contains("already assigned")),
            "cmd-b reaches the capture validator and is rejected as a duplicate"
        );
        assert_eq!(
            view.read(cx).pane_layout.sidebar_open,
            sidebar_open,
            "suppressed chord stays inert while capturing"
        );
    });

    cx.update_window(window, |_, window, cx| window.dispatch_action(Box::new(super::super::ToggleSidebar), cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    cx.update(|cx| {
        assert_ne!(
            view.read(cx).pane_layout.sidebar_open,
            sidebar_open,
            "direct dispatch reaches the root handler with DESKTOP/SETTINGS contexts removed"
        );
    });
}

#[gpui_kit::test]
fn shortcut_reset_from_defaults_reports_noop(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.apply_theme(crate::desktop::themes::ThemeId::ciapre::BLUE.into(), window, cx);
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
        select_settings_category(window, SettingsTab::Shortcuts, cx);
        window.click("reset-shortcuts", cx);
        window.render_frame(cx);
        assert!(
            view.read(cx)
                .shortcut_editor
                .shortcut_message
                .as_ref()
                .unwrap()
                .contains("already match")
        );
        assert!(window.try_find("save-shortcuts").is_none(), "noop reset stages nothing");
    })
    .unwrap();
}

#[gpui_kit::test]
fn shortcut_invalid_staged_value_marks_badge_and_blocks_save(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
        select_settings_category(window, SettingsTab::Shortcuts, cx);
        view.update(cx, |view, _| {
            let _previous = view.preferences.shortcuts.insert("model".into(), "a-b".into());
            view.shortcut_editor.shortcut_draft = super::super::shortcuts::draft_from(&view.preferences.shortcuts);
            view.shortcut_editor.shortcuts_editing = true;
        });
        window.render_frame(cx);
        assert_eq!(window.find("shortcut-badge-model").label(), Some("Shortcut for Choose model: invalid shortcut"));
        window.click("save-shortcuts", cx);
        window.render_frame(cx);
        assert!(
            view.read(cx)
                .shortcut_editor
                .shortcut_message
                .as_ref()
                .unwrap()
                .contains("invalid")
        );
        assert!(crate::desktop::preferences::Preferences::load().shortcuts.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn shortcut_unbind_marks_unassigned_and_persists(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
        select_settings_category(window, SettingsTab::Shortcuts, cx);
        view.update(cx, |view, cx| {
            view.shortcut_editor
                .shortcut_search_input
                .update(cx, |input, cx| input.set_value("model picker", window, cx));
        });
        window.render_frame(cx);
        assert!(window.try_find("shortcut-row-model").is_some());
        assert!(window.try_find("shortcut-row-commands").is_none());
        window.click("shortcut-remove-model", cx);
        window.render_frame(cx);
        assert_eq!(window.find("shortcut-badge-model").label(), Some("Shortcut for Choose model: not set"));
        window.click("save-shortcuts", cx);
        window.render_frame(cx);
        assert_eq!(
            crate::desktop::preferences::Preferences::load()
                .shortcuts
                .get("model")
                .map(String::as_str),
            Some("")
        );
        assert!(window.try_find("save-shortcuts").is_none(), "save hides once the draft is clean");
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_palette_badges_shortcuts_and_deeplinks_to_shortcut_settings(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_command_palette(window, cx));
        window.render_frame(cx);
        // Badge viewer: exact-command rows carry their saved chord in a
        // trailing Kbd with its own accessible label (the row label itself
        // is unchanged). Zen mode is always available, so its row renders
        // in the fresh baseline (unavailable rows are filtered before
        // render and never appear).
        let zen_mode = super::super::PaletteAction::ToggleZenMode;
        let badge = format!("{}-shortcut", palette_action_id(&zen_mode));
        assert!(window.try_find(badge.clone()).is_some(), "zen mode shows its chord badge");
        let formatted =
            gpui_kit::component::kbd::Kbd::format(&gpui_kit::Keystroke::parse("ctrl-cmd-z").expect("default parses"));
        assert!(
            window.find(badge).label().is_some_and(|label| label.contains(&formatted)),
            "badge announces the chord"
        );
        // Near-miss neighbor stays badge-free.
        let theme_badge = format!("{}-shortcut", palette_action_id(&super::super::PaletteAction::ToggleTheme));
        assert!(window.try_find(theme_badge).is_none(), "theme toggle has no exact command");
        // Real search path: typing "keyboard" surfaces the deeplink row and
        // filters out unrelated rows.
        view.update(cx, |view, cx| view.focus_palette_state(window, cx));
        window.render_frame(cx);
        window.within("command-palette").input("keyboard", cx);
        window.render_frame(cx);
        let deeplink_row = palette_action_id(&super::super::PaletteAction::SelectSettingsTab(SettingsTab::Shortcuts));
        assert!(window.try_find(deeplink_row).is_some(), "keyboard query surfaces the shortcuts deeplink");
        assert!(
            window
                .try_find(palette_action_id(&super::super::PaletteAction::ToggleTheme))
                .is_none(),
            "keyboard query filters out unrelated rows"
        );
        // Deeplink entry resolves with keyboard-searchable keywords.
        let deeplink = {
            let state = view.read(cx);
            let entry = state
                .palette_panel
                .palette_groups
                .iter()
                .flat_map(|(_, entries)| entries)
                .find(|entry| {
                    matches!(
                        &entry.action,
                        super::super::PaletteAction::SelectSettingsTab(tab)
                            if *tab == SettingsTab::Shortcuts
                    )
                })
                .expect("command palette deeplinks to shortcut settings");
            assert!(entry.keywords.iter().any(|keyword| keyword == "keyboard"));
            assert!(entry.keywords.iter().any(|keyword| keyword == "keybinding"));
            entry.action.clone()
        };
        // Confirming the deeplink lands on the Shortcuts settings tab.
        view.update(cx, |view, cx| {
            view.run_palette_action(deeplink, window, cx);
        });
        window.render_frame(cx);
        assert!(view.read(cx).current_route() == Route::Settings);
        assert_eq!(view.read(cx).settings_page.settings_tab, SettingsTab::Shortcuts);
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_palette_badges_follow_saved_overrides_and_hide_unbound(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let _previous = view.preferences.shortcuts.insert("zen_mode".into(), "ctrl-alt-z".into());
        });
        view.update(cx, |view, cx| view.open_command_palette(window, cx));
        window.render_frame(cx);
        let zen_mode = super::super::PaletteAction::ToggleZenMode;
        let badge = format!("{}-shortcut", palette_action_id(&zen_mode));
        let overridden =
            gpui_kit::component::kbd::Kbd::format(&gpui_kit::Keystroke::parse("ctrl-alt-z").expect("override parses"));
        let default =
            gpui_kit::component::kbd::Kbd::format(&gpui_kit::Keystroke::parse("ctrl-cmd-z").expect("default parses"));
        assert!(
            window
                .find(badge)
                .label()
                .is_some_and(|label| label.contains(&overridden) && !label.contains(&default)),
            "badge shows the saved override, not the default"
        );
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let _previous = view.preferences.shortcuts.insert("zen_mode".into(), String::new());
            view.close_palette(window, cx);
            view.open_command_palette(window, cx);
        });
        window.render_frame(cx);
        let zen_mode = super::super::PaletteAction::ToggleZenMode;
        let badge = format!("{}-shortcut", palette_action_id(&zen_mode));
        assert!(window.try_find(badge).is_none(), "unbound commands hide their badge");
        assert!(window.try_find(palette_action_id(&zen_mode)).is_some(), "unbinding hides the badge, not the row");
    })
    .unwrap();
}

#[gpui_kit::test]
fn shortcut_save_applies_rebind_live_and_retires_old_chord(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
        select_settings_category(window, SettingsTab::Shortcuts, cx);
        view.update(cx, |view, _| {
            let _previous = view
                .shortcut_editor
                .shortcut_draft
                .insert("model".into(), "ctrl-shift-m".into());
            view.shortcut_editor.shortcuts_editing = true;
        });
        window.render_frame(cx);
        window.click("save-shortcuts", cx);
        window.render_frame(cx);
        assert_eq!(
            crate::desktop::preferences::Preferences::load()
                .shortcuts
                .get("model")
                .map(String::as_str),
            Some("ctrl-shift-m")
        );
    })
    .unwrap();
    let desktop = crate::desktop::strings::key_context::DESKTOP;
    let model = action(CommandId::Model);
    let commands = action(CommandId::Commands);
    cx.update(|cx| {
        assert_chord_dead(cx, "cmd-shift-m", desktop);
        assert_chord_resolves_once_to(cx, "ctrl-shift-m", desktop, model.as_ref());
        assert_chord_resolves_to(cx, "cmd-k", desktop, commands.as_ref());
    });
}

#[gpui_kit::test]
fn fixed_preview_save_chord_rejects_configurable_overrides(cx: &mut TestAppContext) {
    cx.update(|cx| {
        // Cmd+S is fixed to the preview save: a user rebind would be
        // shadowed by the deeper fixed binding, so validation refuses it
        // with the reserved-shortcut error instead of failing silently.
        // No other default owns cmd-s, so any rejection here is the
        // reserved-shortcut path; the message itself is locale-dependent
        // (other tests switch languages mid-run), so pin only the Err.
        assert!(bindings(&BTreeMap::from([("model".into(), "cmd-s".into())]), cx).is_err());
    });
}
