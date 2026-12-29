use super::*;

const ENTER: CtaCommand = CtaCommand::Key(KeyCode::Enter, KeyModifiers::NONE);
const ESC: CtaCommand = CtaCommand::Key(KeyCode::Esc, KeyModifiers::NONE);

fn registry() -> CtaRegistry {
    CtaRegistry { enabled: true, ..CtaRegistry::default() }
}

/// `(text under the region, code, modifiers)` for each hint in `text`.
fn keys(text: &str) -> Vec<(String, KeyCode, KeyModifiers)> {
    parse_key_hints(text)
        .into_iter()
        .map(|hint| {
            // The test strings are single-width, so columns are characters.
            let label = text.chars().skip(hint.start).take(hint.end - hint.start).collect();
            (label, hint.code, hint.modifiers)
        })
        .collect()
}

#[test]
fn hint_lines_yield_only_segments_that_name_one_key() {
    let none = KeyModifiers::NONE;
    let ctrl = KeyModifiers::CONTROL;
    type Hint<'a> = (&'a str, KeyCode, KeyModifiers);
    let cases: &[(&str, &[Hint<'_>])] = &[
        (
            "↑↓ Navigate · Enter run · Tab complete · Esc dismiss",
            &[
                ("Enter run", KeyCode::Enter, none),
                ("Tab complete", KeyCode::Tab, none),
                ("Esc dismiss", KeyCode::Esc, none),
            ],
        ),
        (
            "↑↓ Navigate · Alt+Enter folder · ← up · Type to filter",
            &[
                ("Alt+Enter folder", KeyCode::Enter, KeyModifiers::ALT),
                ("← up", KeyCode::Left, none),
            ],
        ),
        (
            "Ctrl+T open/close · R rich/raw · q/Esc close · / search · ↑/↓ scroll",
            &[
                ("Ctrl+T open/close", KeyCode::Char('t'), ctrl),
                ("R rich/raw", KeyCode::Char('r'), none),
                ("q/Esc close", KeyCode::Esc, none),
                ("/ search", KeyCode::Char('/'), none),
            ],
        ),
        (
            "space to toggle | enter to continue | type to add notes | esc to cancel",
            &[
                ("space to toggle", KeyCode::Char(' '), none),
                ("enter to continue", KeyCode::Enter, none),
                ("esc to cancel", KeyCode::Esc, none),
            ],
        ),
        (
            "ctrl + n next question | tab or esc to clear notes",
            &[
                ("ctrl + n next question", KeyCode::Char('n'), ctrl),
                ("tab or esc to clear notes", KeyCode::Tab, none),
            ],
        ),
        (
            "live preview in sidebar · ctrl-r reload · ctrl-k close agent",
            &[
                ("ctrl-r reload", KeyCode::Char('r'), ctrl),
                ("ctrl-k close agent", KeyCode::Char('k'), ctrl),
            ],
        ),
        (
            "Use ↑↓ or Tab to navigate • Enter to select • Esc to deny",
            &[
                ("Enter to select", KeyCode::Enter, none),
                ("Esc to deny", KeyCode::Esc, none),
            ],
        ),
        (
            "Enter to choose, Esc to reject",
            &[
                ("Enter to choose", KeyCode::Enter, none),
                ("Esc to reject", KeyCode::Esc, none),
            ],
        ),
        ("No matches • Press Esc to reset", &[("Press Esc to reset", KeyCode::Esc, none)]),
        ("⌥ + ↑ edit", &[("⌥ + ↑ edit", KeyCode::Up, KeyModifiers::ALT)]),
        ("⇧ + ← edit", &[("⇧ + ← edit", KeyCode::Left, KeyModifiers::SHIFT)]),
        // Prose, counts, and keys without a label.
        ("a plan is ready · 3 of 9 · Home/End · up next · end of file · Esc", &[]),
        // One segment, two commands: a click could run the wrong one.
        ("Enter approves and Esc rejects", &[]),
        ("", &[]),
    ];
    for (text, expected) in cases {
        let expected: Vec<_> = expected
            .iter()
            .map(|(label, code, modifiers)| ((*label).to_owned(), *code, *modifiers))
            .collect();
        assert_eq!(keys(text), expected, "{text}");
    }
}

#[test]
fn hints_that_the_row_cuts_off_stay_inert() {
    // `Enter run · Esc close` is 21 columns; `Esc close` starts at 12.
    let text = "Enter run · Esc close";
    let areas = |width| {
        let mut registry = registry();
        registry.register_key_hints(Rect::new(4, 7, width, 1), text);
        registry.areas(|_| true)
    };
    assert_eq!(areas(21), [Rect::new(4, 7, 9, 1), Rect::new(16, 7, 9, 1)]);
    assert_eq!(areas(20), [Rect::new(4, 7, 9, 1)], "the last hint is cut");
    assert_eq!(areas(10), [Rect::new(4, 7, 9, 1)], "the ellipsis starts after the first hint");
    assert!(areas(9).is_empty(), "the ellipsis covers the first hint");
}

#[test]
fn wide_characters_shift_hint_columns() {
    let mut registry = registry();
    registry.register_text(Rect::new(0, 0, 40, 1), "日本 Alt+S agents", "Alt+S agents", CtaCommand::ToggleLocalAgents);
    assert_eq!(registry.areas(|_| true), [Rect::new(5, 0, 12, 1)]);
}

#[test]
fn a_disabled_registry_registers_nothing() {
    let mut registry = CtaRegistry::default();
    registry.register(Rect::new(0, 0, 5, 1), ENTER);
    registry.register_key_hints(Rect::new(0, 0, 40, 1), "Esc close");
    assert!(registry.areas(|_| true).is_empty());
}

#[test]
fn the_topmost_region_wins_and_occlusion_drops_what_is_beneath() {
    let mut registry = registry();
    registry.register(Rect::new(0, 0, 10, 1), ENTER);
    registry.register(Rect::new(4, 0, 2, 1), ESC);
    assert_eq!(registry.command_at(3, 0), Some(ENTER));
    assert_eq!(registry.command_at(4, 0), Some(ESC));
    assert_eq!(registry.command_at(10, 0), None);
    assert_eq!(registry.command_at(3, 1), None);

    registry.occlude(Rect::new(5, 0, 1, 1));
    assert!(registry.areas(|_| true).is_empty());
}

#[test]
fn release_runs_only_the_command_that_was_pressed() {
    let mut registry = registry();
    registry.register(Rect::new(0, 0, 5, 1), ENTER);
    registry.register(Rect::new(6, 0, 5, 1), ESC);

    registry.press(ENTER, 0, 0);
    assert_eq!(registry.take_released(4, 0), Some(ENTER));
    assert_eq!(registry.take_released(4, 0), None, "one press runs once");

    registry.press(ENTER, 0, 0);
    assert_eq!(registry.take_released(6, 0), None, "released on another hint");

    registry.press(ENTER, 0, 0);
    registry.clear_regions();
    registry.register(Rect::new(0, 0, 5, 1), ESC);
    assert_eq!(registry.take_released(0, 0), None, "a new frame replaced the hint");
}

#[test]
fn pointer_moves_report_only_target_changes() {
    let mut registry = registry();
    registry.register(Rect::new(0, 0, 5, 1), ENTER);
    registry.register(Rect::new(8, 0, 5, 1), ENTER);
    registry.register(Rect::new(0, 2, 20, 1), CtaCommand::OpenReview(7));
    registry.register(Rect::new(0, 3, 20, 1), CtaCommand::OpenReview(7));

    assert!(!registry.set_pointer(Some((6, 0))), "nothing to nothing");
    assert!(registry.set_pointer(Some((0, 0))));
    assert!(!registry.set_pointer(Some((4, 0))), "same hint");
    assert!(registry.set_pointer(Some((8, 0))), "another hint for the same key");
    assert!(registry.set_pointer(Some((3, 2))));
    assert!(!registry.set_pointer(Some((9, 3))), "a wrapped row is one target");
    assert!(registry.set_pointer(None));
    assert!(!registry.is_hovering());
}
