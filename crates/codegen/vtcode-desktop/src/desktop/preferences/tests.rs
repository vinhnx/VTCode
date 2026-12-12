use super::*;
use crate::desktop::themes::ThemeId;

#[test]
fn contrast_defaults_to_zero_and_clamps_saved_values() {
    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    assert_eq!(legacy.contrast(), 0);
    let high: Preferences = serde_json::from_str(r#"{"contrast":240,"theme":"ciapre"}"#).unwrap();
    assert_eq!(high.contrast(), 100);
    assert_eq!(high.theme.as_deref(), Some(ThemeId::ciapre::BASE));
}

#[test]
fn high_contrast_preserves_a_custom_contrast_when_switched_off() {
    let mut prefs = Preferences::default();
    assert!(!prefs.high_contrast);
    assert_eq!(prefs.contrast_before_high_contrast, None);

    prefs.contrast = 60;
    assert_eq!(prefs.set_high_contrast(true), Some(100));
    assert!(prefs.high_contrast);
    assert_eq!(prefs.contrast_before_high_contrast, Some(60));
    assert_eq!(prefs.contrast(), 100);

    assert_eq!(prefs.set_high_contrast(false), Some(60));
    assert!(!prefs.high_contrast);
    assert_eq!(prefs.contrast_before_high_contrast, None);

    // No-op toggles must not overwrite the stored value.
    assert_eq!(prefs.set_high_contrast(false), None);
    assert_eq!(prefs.contrast(), 60);
}

#[test]
fn high_contrast_off_without_a_saved_value_resets_to_theme_default() {
    let mut prefs: Preferences = serde_json::from_str(r#"{"highContrast":true}"#).unwrap();
    assert!(prefs.high_contrast);
    assert_eq!(prefs.set_high_contrast(false), Some(0));
    assert_eq!(prefs.contrast(), 0);
}

#[test]
fn test_preferences_paths_are_fresh_and_isolated_per_thread() {
    let first = install_test_preferences_path();
    let current = install_test_preferences_path();
    let other = std::thread::spawn(|| {
        let _path = install_test_preferences_path();
        TEST_PREFERENCES_PATH.with(|slot| slot.borrow().clone().expect("child path installed"))
    })
    .join()
    .expect("child thread returns its preference path");

    assert_ne!(first, current, "each test setup receives a fresh file");
    assert_ne!(current, other, "different test threads do not share preferences");
    assert_eq!(TEST_PREFERENCES_PATH.with(|slot| slot.borrow().clone()), Some(current));
}

#[test]
fn stale_test_preferences_file_is_removed_before_reuse() {
    let dir = tempfile::tempdir().expect("isolated stale-file probe");
    let path = dir.path().join("vtcode-desktop-test-prefs-stale.json");
    std::fs::write(&path, r#"{"uiFontSize":17,"codeFontSize":15,"followCliTheme":false}"#)
        .expect("seed stale preferences");
    remove_stale_test_file(&path);
    assert!(!path.exists(), "leftover file from a dead process must not survive");
    set_test_preferences_path(path);
    let loaded = Preferences::load();
    assert_eq!(loaded.ui_font_size, None);
    assert_eq!(loaded.code_font_size, None);
}

#[test]
fn ui_language_round_trips_and_invalid_saved_values_preserve_other_preferences() {
    let old: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    assert_eq!(old.ui_language(), UiLanguage::English);

    let mut preferences = old;
    preferences.set_ui_language(UiLanguage::Vietnamese);
    let serialized = serde_json::to_string(&preferences).unwrap();
    let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
    assert_eq!(loaded.ui_language(), UiLanguage::Vietnamese);
    assert_eq!(loaded.theme.as_deref(), Some(ThemeId::ciapre::BASE));

    for language in UiLanguage::ALL {
        preferences.set_ui_language(language);
        let serialized = serde_json::to_string(&preferences).unwrap();
        let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
        assert_eq!(loaded.ui_language(), language);
    }

    let invalid: Preferences = serde_json::from_str(r#"{"theme":"ciapre","uiLanguage":"unsupported"}"#).unwrap();
    assert_eq!(invalid.ui_language(), UiLanguage::English);
    assert_eq!(invalid.theme.as_deref(), Some(ThemeId::ciapre::BASE));
}

#[test]
fn app_icon_round_trips_and_invalid_values_fall_back_to_dynamic() {
    use vtcode_commons::ui_protocol::AppIconPreference;

    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    assert_eq!(legacy.app_icon(), AppIconPreference::Dynamic);

    for preference in AppIconPreference::ALL {
        let mut preferences = Preferences::default();
        preferences.set_app_icon(preference);
        let serialized = serde_json::to_string(&preferences).unwrap();
        assert!(
            serialized.contains(&format!("\"appIcon\":\"{}\"", preference.id())),
            "saved id is stable for {preference:?}: {serialized}"
        );
        let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
        assert_eq!(loaded.app_icon(), preference);
    }

    for raw in [r#"{"appIcon":""}"#, r#"{"appIcon":"twilight"}"#, r#"{"appIcon":null}"#] {
        let loaded: Preferences = serde_json::from_str(raw).unwrap();
        assert_eq!(loaded.app_icon(), AppIconPreference::Dynamic, "{raw}");
    }
}

#[test]
fn file_open_destination_round_trips_and_invalid_values_fall_back_to_system() {
    assert_eq!(FileOpenDestination::default(), FileOpenDestination::System);
    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    assert_eq!(legacy.file_open_destination(), FileOpenDestination::System);
    // The removed in-app viewer predates the text-preview removal: a saved
    // `viewer` id migrates to the default instead of breaking selection.
    let migrated: Preferences = serde_json::from_str(r#"{"fileOpenDestination":"viewer"}"#).unwrap();
    assert_eq!(migrated.file_open_destination(), FileOpenDestination::System);

    for destination in FileOpenDestination::ALL {
        let mut preferences = Preferences::default();
        preferences.set_file_open_destination(destination);
        let serialized = serde_json::to_string(&preferences).unwrap();
        assert!(
            serialized.contains(&format!("\"fileOpenDestination\":\"{}\"", destination.id())),
            "saved id is stable for {destination:?}: {serialized}"
        );
        let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
        assert_eq!(loaded.file_open_destination(), destination);
        assert_eq!(loaded.file_open_destination, Some(destination.id().to_owned()));
    }

    // Parsing is case-insensitive and trims whitespace, like UI language ids.
    let padded: Preferences = serde_json::from_str(r#"{"fileOpenDestination":"  VSCode "}"#).unwrap();
    assert_eq!(padded.file_open_destination(), FileOpenDestination::VsCode);
    for (saved, expected) in [
        ("VSCode", FileOpenDestination::VsCode),
        ("  system", FileOpenDestination::System),
        // The removed in-app viewer migrates to the default.
        ("viewer\t", FileOpenDestination::System),
    ] {
        assert_eq!(FileOpenDestination::from_saved(Some(saved)), expected, "parse {saved:?}");
    }

    // Unknown or empty ids keep every other preference intact.
    for saved in ["emacs", "", "   "] {
        let content = format!(r#"{{"theme":"ciapre","fileOpenDestination":{saved:?}}}"#);
        let loaded: Preferences = serde_json::from_str(&content).unwrap();
        assert_eq!(loaded.file_open_destination(), FileOpenDestination::System, "saved {saved:?}");
        assert_eq!(loaded.theme.as_deref(), Some(ThemeId::ciapre::BASE));
    }
}

#[test]
fn file_open_destination_maps_each_id_to_its_external_editor() {
    for (destination, expected) in [
        (FileOpenDestination::System, ExternalEditor::System),
        (FileOpenDestination::VsCode, ExternalEditor::VsCode),
        (FileOpenDestination::Sublime, ExternalEditor::Sublime),
        (FileOpenDestination::Xcode, ExternalEditor::Xcode),
        (FileOpenDestination::AndroidStudio, ExternalEditor::AndroidStudio),
        (FileOpenDestination::Finder, ExternalEditor::Finder),
        (FileOpenDestination::Terminal, ExternalEditor::Terminal),
        (FileOpenDestination::ITerm2, ExternalEditor::ITerm2),
        (FileOpenDestination::Ghostty, ExternalEditor::Ghostty),
    ] {
        assert_eq!(destination.external_editor(), expected, "map {destination:?}");
        assert!(FileOpenDestination::ALL.contains(&destination));
    }
    assert_eq!(FileOpenDestination::ALL.len(), 9, "extend this table when adding a destination");
}

#[test]
fn offered_destinations_combine_always_available_detected_and_saved() {
    use FileOpenDestination as Destination;

    let base = Destination::offered(Destination::System, &[]);
    assert_eq!(base, vec![Destination::System, Destination::Finder, Destination::Terminal]);

    // Detected editors join in canonical order, not detection order.
    let detected = Destination::offered(
        Destination::System,
        &[
            ExternalEditor::Ghostty,
            ExternalEditor::VsCode,
            ExternalEditor::AndroidStudio,
        ],
    );
    assert_eq!(
        detected,
        vec![
            Destination::System,
            Destination::VsCode,
            Destination::AndroidStudio,
            Destination::Finder,
            Destination::Terminal,
            Destination::Ghostty,
        ]
    );

    // The saved choice stays selectable even when its app is missing, so
    // the control never renders blank and reinstalls restore behavior.
    let missing = Destination::offered(Destination::Xcode, &[ExternalEditor::VsCode]);
    assert_eq!(
        missing,
        vec![
            Destination::System,
            Destination::VsCode,
            Destination::Xcode,
            Destination::Finder,
            Destination::Terminal,
        ]
    );

    // A saved choice that is also detected appears exactly once.
    let present = Destination::offered(Destination::Sublime, &[ExternalEditor::Sublime]);
    assert_eq!(present.iter().filter(|d| **d == Destination::Sublime).count(), 1);
    assert_eq!(Destination::offered(Destination::System, &ExternalEditor::DETECTABLE).len(), 9);
}

#[test]
fn cli_terminal_round_trips_and_invalid_values_fall_back_to_terminal() {
    assert_eq!(CliTerminal::default(), CliTerminal::Terminal);
    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    assert_eq!(legacy.cli_terminal(), CliTerminal::Terminal);

    for terminal in CliTerminal::ALL {
        let mut preferences = Preferences::default();
        preferences.set_cli_terminal(terminal);
        let serialized = serde_json::to_string(&preferences).unwrap();
        assert!(
            serialized.contains(&format!("\"cliTerminal\":\"{}\"", terminal.id())),
            "saved id is stable for {terminal:?}: {serialized}"
        );
        let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
        assert_eq!(loaded.cli_terminal(), terminal);
        assert_eq!(loaded.cli_terminal, Some(terminal.id().to_owned()));
    }
    assert_eq!(CliTerminal::ALL.len(), 4, "extend this table when adding a terminal");
    for (terminal, label, editor) in [
        (CliTerminal::Terminal, "Terminal", ExternalEditor::Terminal),
        (CliTerminal::ITerm2, "iTerm2", ExternalEditor::ITerm2),
        (CliTerminal::Ghostty, "Ghostty", ExternalEditor::Ghostty),
        (CliTerminal::Rex, "Rex", ExternalEditor::Rex),
    ] {
        assert_eq!(terminal.label(), label);
        assert_eq!(terminal.external_editor(), editor);
    }

    // Parsing is case-insensitive and trims whitespace, like destination ids.
    assert_eq!(CliTerminal::from_saved(Some("  ITERM2 ")), CliTerminal::ITerm2);
    assert_eq!(CliTerminal::from_saved(Some("Ghostty")), CliTerminal::Ghostty);
    assert_eq!(CliTerminal::from_saved(Some(" REX ")), CliTerminal::Rex);

    // Unknown or empty ids fall back without touching other preferences.
    for saved in ["konsole", "", "   "] {
        let content = format!(r#"{{"theme":"ciapre","cliTerminal":{saved:?}}}"#);
        let loaded: Preferences = serde_json::from_str(&content).unwrap();
        assert_eq!(loaded.cli_terminal(), CliTerminal::Terminal, "saved {saved:?}");
        assert_eq!(loaded.theme.as_deref(), Some(ThemeId::ciapre::BASE));
    }
}

#[test]
fn terminal_ansi_theme_round_trips_and_invalid_values_fall_back_to_ciapre() {
    assert_eq!(TerminalAnsiTheme::default(), TerminalAnsiTheme::Ciapre);
    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    assert_eq!(legacy.terminal_ansi_theme(), TerminalAnsiTheme::Ciapre);

    for theme in TerminalAnsiTheme::ALL {
        let mut preferences = Preferences::default();
        preferences.set_terminal_ansi_theme(theme);
        let serialized = serde_json::to_string(&preferences).unwrap();
        assert!(
            serialized.contains(&format!("\"terminalAnsiTheme\":\"{}\"", theme.id())),
            "saved id is stable for {theme:?}: {serialized}"
        );
        let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
        assert_eq!(loaded.terminal_ansi_theme(), theme);
    }

    assert_eq!(TerminalAnsiTheme::from_saved(Some("  LIGHT ")), TerminalAnsiTheme::Light);
    for saved in ["sepia", "", "   "] {
        let content = format!(r#"{{"theme":"ciapre","terminalAnsiTheme":{saved:?}}}"#);
        let loaded: Preferences = serde_json::from_str(&content).unwrap();
        assert_eq!(loaded.terminal_ansi_theme(), TerminalAnsiTheme::Ciapre, "saved {saved:?}");
        assert_eq!(loaded.theme.as_deref(), Some(ThemeId::ciapre::BASE));
    }
}

#[test]
fn terminal_position_round_trips_and_invalid_values_fall_back_to_bottom() {
    assert_eq!(TerminalPosition::default(), TerminalPosition::Bottom);
    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    assert_eq!(legacy.terminal_position(), TerminalPosition::Bottom);

    for position in TerminalPosition::ALL {
        let mut preferences = Preferences::default();
        preferences.set_terminal_position(position);
        let serialized = serde_json::to_string(&preferences).unwrap();
        assert!(
            serialized.contains(&format!("\"terminalPosition\":\"{}\"", position.id())),
            "saved id is stable for {position:?}: {serialized}"
        );
        let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
        assert_eq!(loaded.terminal_position(), position);
    }

    assert_eq!(TerminalPosition::from_saved(Some("  LEFT ")), TerminalPosition::Left);
    for saved in ["top", "", "   "] {
        let content = format!(r#"{{"theme":"ciapre","terminalPosition":{saved:?}}}"#);
        let loaded: Preferences = serde_json::from_str(&content).unwrap();
        assert_eq!(loaded.terminal_position(), TerminalPosition::Bottom, "saved {saved:?}");
        assert_eq!(loaded.theme.as_deref(), Some(ThemeId::ciapre::BASE));
    }

    let mut preferences = Preferences::default();
    assert_eq!(preferences.terminal_panel_width(), 360.0);
    preferences.set_terminal_panel_width(10_000.0);
    assert!((preferences.terminal_panel_width() - MAX_TERMINAL_PANEL_WIDTH).abs() < 0.001);
    preferences.set_terminal_panel_width(1.0);
    assert!((preferences.terminal_panel_width() - MIN_TERMINAL_PANEL_WIDTH).abs() < 0.001);
}

#[test]
fn chat_width_round_trips_and_invalid_values_fall_back_to_comfortable() {
    assert_eq!(ChatWidth::default(), ChatWidth::Comfortable);
    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    assert_eq!(legacy.chat_width(), ChatWidth::Comfortable);

    for width in ChatWidth::ALL {
        let mut preferences = Preferences::default();
        preferences.set_chat_width(width);
        let serialized = serde_json::to_string(&preferences).unwrap();
        assert!(
            serialized.contains(&format!("\"chatWidth\":\"{}\"", width.id())),
            "saved id is stable for {width:?}: {serialized}"
        );
        let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
        assert_eq!(loaded.chat_width(), width);
    }

    assert_eq!(ChatWidth::from_saved(Some("  WIDE ")), ChatWidth::Wide);
    for saved in ["huge", "", "   "] {
        let content = format!(r#"{{"theme":"ciapre","chatWidth":{saved:?}}}"#);
        let loaded: Preferences = serde_json::from_str(&content).unwrap();
        assert_eq!(loaded.chat_width(), ChatWidth::Comfortable, "saved {saved:?}");
        assert_eq!(loaded.theme.as_deref(), Some(ThemeId::ciapre::BASE));
    }
}

#[test]
fn offered_terminals_combine_always_available_detected_and_saved() {
    // Terminal alone when nothing is detected: it ships with macOS.
    assert_eq!(CliTerminal::offered(CliTerminal::Terminal, &[]), vec![CliTerminal::Terminal]);

    // Detected terminals join in canonical order, not detection order.
    assert_eq!(
        CliTerminal::offered(CliTerminal::Terminal, &[ExternalEditor::Ghostty, ExternalEditor::ITerm2]),
        vec![CliTerminal::Terminal, CliTerminal::ITerm2, CliTerminal::Ghostty]
    );

    assert_eq!(
        CliTerminal::offered(CliTerminal::Terminal, &[ExternalEditor::Rex]),
        vec![CliTerminal::Terminal, CliTerminal::Rex]
    );
    assert_eq!(CliTerminal::offered(CliTerminal::Rex, &[]), vec![CliTerminal::Terminal, CliTerminal::Rex]);

    // Non-terminal detections never leak into the terminal picker.
    assert_eq!(CliTerminal::offered(CliTerminal::Terminal, &[ExternalEditor::VsCode]), vec![CliTerminal::Terminal]);

    // The saved choice stays selectable even when its app is missing, so
    // the control never renders blank and reinstalls restore behavior.
    assert_eq!(CliTerminal::offered(CliTerminal::Ghostty, &[]), vec![CliTerminal::Terminal, CliTerminal::Ghostty]);

    // A saved choice that is also detected appears exactly once.
    let present = CliTerminal::offered(CliTerminal::ITerm2, &[ExternalEditor::ITerm2]);
    assert_eq!(present.iter().filter(|t| **t == CliTerminal::ITerm2).count(), 1);
}

#[test]
fn destination_availability_matches_editor_availability() {
    // Every always-available destination maps to an always-available
    // editor, and vice versa.
    for destination in FileOpenDestination::ALWAYS_AVAILABLE {
        let editor = destination.external_editor();
        assert!(
            ExternalEditor::ALWAYS_AVAILABLE.contains(&editor),
            "{destination:?} maps to detected-only {editor:?}"
        );
    }
    assert_eq!(
        FileOpenDestination::ALWAYS_AVAILABLE.len(),
        ExternalEditor::ALWAYS_AVAILABLE.len(),
        "every destination has an editor"
    );
}

#[gpui_kit::test]
fn system_motion_baseline_initializes_once_without_redundant_global_notifications(cx: &mut gpui_kit::TestAppContext) {
    let notifications = std::rc::Rc::new(std::cell::Cell::new(0));
    let notifications_for_observer = notifications.clone();
    let observer = cx.update(|cx| {
        cx.observe_global::<SystemMotionBaseline>(move |_| {
            notifications_for_observer.set(notifications_for_observer.get() + 1);
        })
    });

    cx.update(|cx| {
        cx.set_reduce_motion(true);
        assert!(system_motion_baseline(cx));
    });
    assert_eq!(notifications.get(), 1);

    cx.update(|cx| {
        cx.set_reduce_motion(false);
        assert!(system_motion_baseline(cx), "the original system setting remains authoritative");
    });
    assert_eq!(notifications.get(), 1, "reading the existing baseline does not notify observers");
    drop(observer);
}

#[gpui_kit::test]
fn caret_blink_follows_effective_reduced_motion(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::base::input::CursorBlink;
    use gpui_kit::component::theme::Theme;

    cx.update(|cx| {
        gpui_kit::init(cx);
        // Explicit choices win over a stale opposite baseline (asymmetric).
        apply_reduced_motion(ReducedMotionPreference::On, false, cx);
        assert!(cx.reduce_motion());
        assert_eq!(Theme::global(cx).cursor_blink, CursorBlink::steady());
        assert_eq!(
            gpui_kit::base::Theme::global(cx).cursor_blink,
            CursorBlink::steady(),
            "component update projects onto the base theme inputs read"
        );

        apply_reduced_motion(ReducedMotionPreference::Off, true, cx);
        assert!(!cx.reduce_motion());
        assert_eq!(
            Theme::global(cx).cursor_blink,
            CursorBlink::default(),
            "normal motion keeps the native OS caret blink"
        );

        // The System arm tracks the live OS value, whatever the baseline said.
        apply_reduced_motion(ReducedMotionPreference::System, true, cx);
        let expected = if cx.reduce_motion() {
            CursorBlink::steady()
        } else {
            CursorBlink::default()
        };
        assert_eq!(Theme::global(cx).cursor_blink, expected);
    });
}

#[test]
fn vim_navigation_defaults_off_and_round_trips() {
    let old: Preferences = serde_json::from_str("{}").unwrap();
    assert!(!old.vim_navigation);
    let enabled = Preferences { vim_navigation: true, ..old };
    let loaded: Preferences = serde_json::from_str(&serde_json::to_string(&enabled).unwrap()).unwrap();
    assert!(loaded.vim_navigation);
}

#[test]
fn font_families_round_trip_independently_and_legacy_defaults_remain_optional() {
    let old: Preferences = serde_json::from_str("{}").unwrap();
    assert!(old.ui_font_family.is_none() && old.code_font_family.is_none());
    let selected = Preferences {
        ui_font_family: Some("Helvetica Neue".into()),
        code_font_family: Some("Menlo".into()),
        ..old
    };
    let loaded: Preferences = serde_json::from_str(&serde_json::to_string(&selected).unwrap()).unwrap();
    assert_eq!(loaded.ui_font_family.as_deref(), Some("Helvetica Neue"));
    assert_eq!(loaded.code_font_family.as_deref(), Some("Menlo"));
}

#[test]
fn font_sizes_default_clamp_and_round_trip_independently() {
    let old: Preferences = serde_json::from_str("{\"theme\":\"ciapre\"}").unwrap();
    assert_eq!((old.typography_for(ThemeMode::Light).ui_font_size, old.code_font_size()), (16, 14));
    let settings = Preferences {
        ui_font_size: Some(0),
        code_font_size: Some(255),
        ..old
    };
    assert_eq!((settings.typography_for(ThemeMode::Light).ui_font_size, settings.code_font_size()), (14, 24));
    let parsed: Preferences = serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
    assert_eq!((parsed.typography_for(ThemeMode::Light).ui_font_size, parsed.code_font_size()), (14, 24));
}

#[test]
fn terminal_font_defaults_clamps_and_round_trips_independently_of_code_font() {
    // A legacy file with none of the new keys must still resolve every value.
    let old: Preferences = serde_json::from_str(r#"{"codeFontSize":12}"#).unwrap();
    assert_eq!(old.terminal_font_size(), DEFAULT_TERMINAL_FONT_SIZE);
    assert_eq!(old.terminal_font_family(), None);
    assert_eq!(old.font_smoothing(), None);

    let selected = Preferences {
        terminal_font_size: Some(255),
        terminal_font_family: Some("JetBrains Mono".into()),
        font_smoothing: Some(false),
        ..old
    };
    // Asymmetric bounds: 255 clamps high, then the setter clamps low.
    assert_eq!(selected.terminal_font_size(), MAX_TERMINAL_FONT_SIZE);
    let mut clamped = selected.clone();
    clamped.set_terminal_font_size(0);
    assert_eq!(clamped.terminal_font_size(), MIN_TERMINAL_FONT_SIZE);
    assert_eq!(clamped.code_font_size(), 12);

    let loaded: Preferences = serde_json::from_str(&serde_json::to_string(&clamped).unwrap()).unwrap();
    assert_eq!(loaded.terminal_font_size(), MIN_TERMINAL_FONT_SIZE);
    assert_eq!(loaded.terminal_font_family(), Some("JetBrains Mono"));
    assert_eq!(loaded.font_smoothing(), Some(false));
}

#[test]
fn font_smoothing_defaults_on_and_only_off_writes_zero() {
    let prefs: Preferences = serde_json::from_str("{}").unwrap();
    // An unset stored preference still renders smoothed, matching the switch.
    assert_eq!(prefs.font_smoothing(), None);
    assert_eq!(terminal::font_smoothing_level(&prefs), 2);
    let on = Preferences { font_smoothing: Some(true), ..prefs.clone() };
    assert_eq!(terminal::font_smoothing_level(&on), 2);
    let off = Preferences { font_smoothing: Some(false), ..prefs };
    assert_eq!(terminal::font_smoothing_level(&off), 0);
}

#[test]
fn reduced_motion_defaults_to_system_and_persists_explicit_choices() {
    let defaults: Preferences = serde_json::from_str("{}").unwrap();
    assert_eq!(defaults.reduced_motion, ReducedMotionPreference::System);

    let selected = Preferences {
        reduced_motion: ReducedMotionPreference::On,
        ..defaults
    };
    let loaded: Preferences = serde_json::from_str(&serde_json::to_string(&selected).unwrap()).unwrap();
    assert_eq!(loaded.reduced_motion, ReducedMotionPreference::On);
}

#[test]
fn separate_theme_profiles_default_off_and_round_trip_independently() {
    let defaults: Preferences = serde_json::from_str("{}").unwrap();
    assert!(!defaults.separate_theme_profiles);
    assert!(defaults.light_theme.is_none() && defaults.dark_theme.is_none());
    assert!(defaults.light_typography.is_none() && defaults.dark_typography.is_none());

    let selected = Preferences {
        separate_theme_profiles: true,
        light_theme: Some(ThemeId::solarized::LIGHT.into()),
        dark_theme: Some(ThemeId::ciapre::BASE.into()),
        light_typography: Some(TypographyProfile {
            ui_font_size: Some(19),
            ..TypographyProfile::default()
        }),
        dark_typography: Some(TypographyProfile {
            ui_font_size: Some(16),
            ..TypographyProfile::default()
        }),
        ..defaults
    };
    let loaded: Preferences = serde_json::from_str(&serde_json::to_string(&selected).unwrap()).unwrap();
    assert!(loaded.separate_theme_profiles);
    assert_eq!(loaded.light_theme.as_deref(), Some(ThemeId::solarized::LIGHT));
    assert_eq!(loaded.dark_theme.as_deref(), Some(ThemeId::ciapre::BASE));
    assert_eq!(loaded.typography_for(ThemeMode::Light).ui_font_size, 19);
    assert_eq!(loaded.typography_for(ThemeMode::Dark).ui_font_size, 16);
}

#[test]
fn theme_profiles_keep_typography_independent_and_merge_active_profile_on_disable() {
    let mut preferences = Preferences {
        ui_font_family: Some("Helvetica Neue".into()),
        code_font_family: Some("Monaco".into()),
        ui_font_size: Some(16),
        code_font_size: Some(14),
        ..Preferences::default()
    };
    preferences.set_separate_theme_profiles(true, ThemeMode::Dark);
    preferences.set_ui_font_size(ThemeMode::Light, 19);
    preferences.set_code_font_family(ThemeMode::Dark, Some("Menlo".into()));
    preferences.set_ui_font_family(ThemeMode::Light, None);

    let light = preferences.typography_for(ThemeMode::Light);
    let dark = preferences.typography_for(ThemeMode::Dark);
    assert_eq!(light.ui_font_size, 19);
    assert_eq!(dark.ui_font_size, 16);
    assert_eq!(light.ui_font_family, None);
    assert_eq!(dark.ui_font_family, Some("Helvetica Neue"));
    assert_eq!(light.code_font_family, Some("Monaco"));
    assert_eq!(dark.code_font_family, Some("Menlo"));

    preferences.set_separate_theme_profiles(false, ThemeMode::Light);
    assert!(!preferences.separate_theme_profiles);
    assert_eq!(preferences.typography_for(ThemeMode::Light).ui_font_size, 19);
    assert_eq!(preferences.ui_font_family, None);
    assert_eq!(preferences.code_font_family.as_deref(), Some("Monaco"));
    assert!(preferences.light_typography.is_none() && preferences.dark_typography.is_none());
}

#[test]
fn profile_sizes_are_clamped_and_legacy_shared_typography_is_inherited() {
    let mut preferences: Preferences =
        serde_json::from_str(r#"{"separateThemeProfiles":true,"uiFontSize":18,"codeFontSize":13}"#).unwrap();
    assert_eq!(preferences.typography_for(ThemeMode::Light).ui_font_size, 18);
    assert_eq!(preferences.typography_for(ThemeMode::Dark).code_font_size, 13);
    preferences.set_ui_font_size(ThemeMode::Dark, 0);
    preferences.set_code_font_size(ThemeMode::Dark, 255);
    let dark = preferences.typography_for(ThemeMode::Dark);
    assert_eq!((dark.ui_font_size, dark.code_font_size), (14, 24));
    let light = preferences.typography_for(ThemeMode::Light);
    assert_eq!((light.ui_font_size, light.code_font_size), (18, 13));
}

#[test]
fn touch_workspace_moves_to_front_and_bounds_the_list() {
    let mut preferences = Preferences::default();
    for index in 0..(MAX_RECENT_WORKSPACES + 4) {
        assert!(preferences.touch_workspace(&format!("/ws-{index}")));
    }
    assert_eq!(preferences.recent_workspaces.len(), MAX_RECENT_WORKSPACES);
    assert_eq!(preferences.recent_workspaces[0], format!("/ws-{}", MAX_RECENT_WORKSPACES + 3));

    assert!(preferences.touch_workspace("/ws-5"));
    assert_eq!(preferences.recent_workspaces[0], "/ws-5");
    assert_eq!(
        preferences.recent_workspaces.iter().filter(|path| **path == "/ws-5").count(),
        1,
        "re-touching moves the entry instead of duplicating it"
    );
    assert!(!preferences.touch_workspace("/ws-5"), "restoring the first workspace needs no write");
    let _previous = preferences
        .workspace_permissions
        .insert("/stale".into(), vtcode_desktop_protocol::PermissionMode::Ask);
    assert!(preferences.touch_workspace("/ws-5"), "stale permissions still need pruning");
    assert!(preferences.workspace_permissions.is_empty());
}

#[test]
fn widths_are_clamped_to_usable_bounds() {
    let mut preferences = Preferences::default();
    assert!((preferences.sidebar_width() - DEFAULT_SIDEBAR_WIDTH).abs() < f32::EPSILON);
    assert!((preferences.inspector_width() - DEFAULT_INSPECTOR_WIDTH).abs() < f32::EPSILON);

    preferences.set_widths(40.0, 2_000.0);
    assert!((preferences.sidebar_width() - MIN_PANE_WIDTH).abs() < f32::EPSILON);
    assert!((preferences.inspector_width() - MAX_PANE_WIDTH).abs() < f32::EPSILON);
}

#[test]
fn window_maximized_defaults_to_true_and_round_trips() {
    let legacy: Preferences = serde_json::from_str("{}").unwrap();
    assert!(legacy.window_maximized(), "fresh installs launch maximized");

    let mut preferences = Preferences::default();
    preferences.set_window_maximized(false);
    let serialized = serde_json::to_string(&preferences).unwrap();
    assert!(serialized.contains("\"windowMaximized\":false"), "saved key is stable: {serialized}");
    let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
    assert!(!loaded.window_maximized());

    preferences.set_window_maximized(true);
    let loaded: Preferences = serde_json::from_str(&serde_json::to_string(&preferences).unwrap()).unwrap();
    assert!(loaded.window_maximized());
}

#[test]
fn round_trips_through_json() {
    let mut preferences = Preferences {
        theme: Some(ThemeId::ciapre::BASE.to_string()),
        inspector_open: Some(false),
        navigation_on_right: Some(false),
        navigation_visible: Some(false),
        ..Preferences::default()
    };
    assert!(preferences.touch_workspace("/tmp/ws"));
    preferences.set_widths(240.0, 380.0);

    let content = serde_json::to_string(&preferences).expect("serialize");
    let parsed: Preferences = serde_json::from_str(&content).expect("deserialize");
    assert_eq!(parsed.theme.as_deref(), Some(ThemeId::ciapre::BASE));
    assert_eq!(parsed.recent_workspaces, vec!["/tmp/ws"]);
    assert_eq!(parsed.inspector_open, Some(false));
    assert!(!parsed.navigation_on_right());
    assert!(!parsed.navigation_visible());
    assert!((parsed.sidebar_width() - 240.0).abs() < f32::EPSILON);
    assert!((parsed.inspector_width() - 380.0).abs() < f32::EPSILON);

    let empty: Preferences = serde_json::from_str("{}").expect("defaults");
    assert_eq!(empty.theme, None);
    assert!(empty.recent_workspaces.is_empty());
    assert!(empty.navigation_on_right(), "new and legacy preferences default navigation to the right");
    assert!(empty.navigation_visible(), "new and legacy preferences show navigation by default");
}

#[test]
fn notification_preferences_default_on_and_round_trip() {
    // Legacy files without the block keep every category enabled and
    // turn-terminal notifications background-only.
    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    let notifications = &legacy.notifications;
    assert!(notifications.enabled());
    assert_eq!(notifications.turn_completion(), TurnCompletionMode::Unfocused);
    assert!(notifications.permission_prompts());
    assert!(notifications.questions());
    assert!(notifications.updates());
    assert_eq!(notifications.last_notified_update, None);
    assert_eq!(notifications.last_seen_changelog_version, None);

    // Asymmetric fixtures: explicit choices survive a round trip while
    // untouched toggles keep their defaults.
    let mut preferences = Preferences::default();
    preferences.notifications.enabled = Some(false);
    preferences.notifications.set_turn_completion(TurnCompletionMode::Always);
    preferences.notifications.questions = Some(false);
    preferences.notifications.last_notified_update = Some("0.181.0".to_string());
    preferences.notifications.last_seen_changelog_version = Some("0.181.0".to_string());
    let serialized = serde_json::to_string(&preferences).unwrap();
    assert!(serialized.contains(r#""turnCompletion":"always""#), "{serialized}");
    let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
    assert!(!loaded.notifications.enabled());
    assert_eq!(loaded.notifications.turn_completion(), TurnCompletionMode::Always);
    assert!(loaded.notifications.permission_prompts());
    assert!(!loaded.notifications.questions());
    assert!(loaded.notifications.updates());
    assert_eq!(loaded.notifications.last_notified_update.as_deref(), Some("0.181.0"));
    assert_eq!(loaded.notifications.last_seen_changelog_version.as_deref(), Some("0.181.0"));
}

#[test]
fn available_efforts_default_to_every_level_and_ignore_unknown_entries() {
    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    // The default is every canonical level: derive the expectation from
    // `allowed_values()` (the single source list) so adding a level such
    // as `persistent` cannot strand this copy again.
    assert_eq!(
        legacy.available_efforts(),
        vtcode_commons::reasoning::ReasoningEffortLevel::allowed_values()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    );

    let shuffled: Preferences = serde_json::from_str(r#"{"availableEfforts":["max","bogus","low","low"]}"#).unwrap();
    assert_eq!(shuffled.available_efforts(), vec!["low".to_string(), "max".to_string()]);

    let serialized = serde_json::to_string(&shuffled).unwrap();
    let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
    assert_eq!(loaded.available_efforts(), vec!["low".to_string(), "max".to_string()]);
}

#[test]
fn turn_completion_mode_parsing_is_case_insensitive_with_unfocused_fallback() {
    assert_eq!(TurnCompletionMode::default(), TurnCompletionMode::Unfocused);
    for mode in TurnCompletionMode::ALL {
        assert_eq!(TurnCompletionMode::from_saved(Some(mode.id())), mode);
    }
    assert_eq!(TurnCompletionMode::from_saved(Some("  ALWAYS ")), TurnCompletionMode::Always);
    assert_eq!(TurnCompletionMode::from_saved(Some("Never")), TurnCompletionMode::Never);
    for saved in [None, Some(""), Some("sometimes")] {
        assert_eq!(TurnCompletionMode::from_saved(saved), TurnCompletionMode::Unfocused, "{saved:?}");
    }
}

#[test]
fn ui_font_size_follows_the_system_scale_only_when_unset() {
    // Test builds pin the system scale at 1.0 for determinism; the scale math
    // itself is a pure function exercised here.
    assert_eq!(scaled_ui_font_size(None, 1.0), 16);
    // A larger accessibility text setting scales the unset baseline up.
    assert_eq!(scaled_ui_font_size(None, 1.2), 19);
    // The clamp bounds both directions of the system slider.
    assert_eq!(scaled_ui_font_size(None, 1.5), MAX_UI_FONT_SIZE);
    assert_eq!(scaled_ui_font_size(None, 0.5), MIN_UI_FONT_SIZE);
    // An explicit user choice overrides the system scale, still clamped.
    assert_eq!(scaled_ui_font_size(Some(18), 1.5), 18);
    assert_eq!(scaled_ui_font_size(Some(12), 1.0), MIN_UI_FONT_SIZE);
}

#[test]
fn diff_mode_round_trips_and_invalid_values_fall_back_to_unified() {
    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    assert_eq!(legacy.diff_mode(), DiffMode::Unified);

    let mut preferences = legacy;
    for mode in [DiffMode::Split, DiffMode::Unified] {
        preferences.set_diff_mode(mode);
        let serialized = serde_json::to_string(&preferences).unwrap();
        let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
        assert_eq!(loaded.diff_mode(), mode);
        assert_eq!(loaded.theme.as_deref(), Some(ThemeId::ciapre::BASE));
    }

    for saved in ["", "  ", "sideways"] {
        let parsed: Preferences = serde_json::from_str(&format!(r#"{{"diffMode":"{saved}"}}"#)).unwrap();
        assert_eq!(parsed.diff_mode(), DiffMode::Unified, "{saved:?}");
    }
    let cased: Preferences = serde_json::from_str(r#"{"diffMode":"  SPLIT "}"#).unwrap();
    assert_eq!(cased.diff_mode(), DiffMode::Split);
}

#[test]
fn new_diff_struct_wins_over_legacy_layout_key() {
    let both: Preferences = serde_json::from_str(r#"{"diffMode":"split","diff":{"mode":"unified"}}"#).unwrap();
    assert_eq!(both.diff_mode(), DiffMode::Unified);
    let legacy: Preferences = serde_json::from_str(r#"{"diffMode":"split"}"#).unwrap();
    assert_eq!(legacy.diff_mode(), DiffMode::Split);

    let mut upgraded = legacy;
    upgraded.set_diff_mode(DiffMode::Unified);
    assert_eq!(upgraded.diff.mode.as_deref(), Some("unified"));
    assert_eq!(upgraded.diff_mode.as_deref(), Some("split"), "the legacy key stays inert, never rewritten");
}

#[test]
fn try_save_reports_an_unwritable_preferences_path() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().expect("isolated unwritable probe");
    let blocked = dir.path().join("blocked");
    std::fs::create_dir(&blocked).expect("seed blocked directory");
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o555)).expect("remove write permission");
    set_test_preferences_path(blocked.join("preferences.json"));
    let result = Preferences::default().try_save();
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o755)).expect("restore write permission");
    assert!(result.is_err(), "an unwritable path must fail loudly instead of dropping the save");
}

#[test]
fn corrupt_preferences_file_is_quarantined_and_defaults_loaded() {
    let dir = tempfile::tempdir().expect("isolated corrupt-file probe");
    let path = dir.path().join("preferences.json");
    let corrupt = r#"{"theme":"ciapre","contrast":oops"#;
    std::fs::write(&path, corrupt).expect("seed corrupt preferences");
    set_test_preferences_path(path.clone());

    let loaded = Preferences::load();

    assert!(loaded.theme.is_none(), "corrupt content must not partially load");
    assert!(loaded.shortcuts.is_empty());
    assert!(!path.exists(), "the corrupt file must move aside");
    let quarantined = path.with_extension("json.corrupt");
    assert_eq!(std::fs::read_to_string(&quarantined).expect("quarantine holds the evidence"), corrupt);
}

#[test]
fn missing_preferences_file_loads_defaults_without_quarantine() {
    let dir = tempfile::tempdir().expect("isolated missing-file probe");
    let path = dir.path().join("preferences.json");
    set_test_preferences_path(path.clone());

    let loaded = Preferences::load();

    assert!(loaded.theme.is_none());
    assert!(loaded.shortcuts.is_empty());
    assert!(!path.with_extension("json.corrupt").exists(), "a missing file is not corruption");
}

#[test]
fn valid_preferences_file_loads_values_without_quarantine() {
    let dir = tempfile::tempdir().expect("isolated valid-file probe");
    let path = dir.path().join("preferences.json");
    std::fs::write(&path, r#"{"theme":"ciapre","contrast":42}"#).expect("seed valid preferences");
    set_test_preferences_path(path.clone());

    let loaded = Preferences::load();

    assert_eq!(loaded.theme.as_deref(), Some(ThemeId::ciapre::BASE));
    assert_eq!(loaded.contrast(), 42);
    assert!(!path.with_extension("json.corrupt").exists(), "a valid file must not quarantine");
}

#[test]
fn canonical_preferences_win_over_legacy_when_both_exist() {
    let dir = tempfile::tempdir().expect("isolated canonical/legacy probe");
    let canonical_dir = dir.path().join("canonical");
    let legacy_dir = dir.path().join("legacy");
    std::fs::create_dir_all(&canonical_dir).expect("create canonical dir");
    std::fs::create_dir_all(&legacy_dir).expect("create legacy dir");
    let canonical = canonical_dir.join("preferences.json");
    let legacy = legacy_dir.join("preferences.json");
    std::fs::write(&canonical, r#"{"theme":"ciapre","contrast":42}"#).expect("seed canonical preferences");
    std::fs::write(&legacy, r#"{"contrast":99}"#).expect("seed legacy preferences");

    let loaded = Preferences::load_from(&canonical, Some(&legacy));

    assert_eq!(loaded.theme.as_deref(), Some(ThemeId::ciapre::BASE));
    assert_eq!(loaded.contrast(), 42);
    assert_eq!(std::fs::read_to_string(&legacy).expect("legacy file survives"), r#"{"contrast":99}"#);
}

#[test]
fn legacy_preferences_are_read_only_when_canonical_is_absent() {
    let dir = tempfile::tempdir().expect("isolated legacy fallback probe");
    let canonical = dir.path().join("canonical/preferences.json");
    let legacy = dir.path().join("legacy/preferences.json");
    std::fs::create_dir_all(legacy.parent().unwrap()).expect("create legacy dir");
    std::fs::write(&legacy, r#"{"theme":"ciapre","contrast":17}"#).expect("seed legacy preferences");

    let loaded = Preferences::load_from(&canonical, Some(&legacy));

    assert_eq!(loaded.theme.as_deref(), Some(ThemeId::ciapre::BASE));
    assert_eq!(loaded.contrast(), 17);
    assert!(legacy.exists(), "fallback must not quarantine the legacy file");
    assert!(!canonical.with_extension("json.corrupt").exists());
}

#[test]
fn corrupt_canonical_does_not_fall_back_to_legacy() {
    let dir = tempfile::tempdir().expect("isolated corrupt canonical probe");
    let canonical = dir.path().join("preferences.json");
    let legacy = dir.path().join("legacy/preferences.json");
    std::fs::create_dir_all(legacy.parent().unwrap()).expect("create legacy dir");
    std::fs::write(&canonical, r#"{"theme":"ciapre","contrast":oops"#).expect("seed corrupt canonical");
    std::fs::write(&legacy, r#"{"contrast":55}"#).expect("seed legacy preferences");

    let loaded = Preferences::load_from(&canonical, Some(&legacy));

    assert!(loaded.theme.is_none(), "corrupt canonical must not partially load");
    assert!(canonical.with_extension("json.corrupt").exists(), "canonical evidence is quarantined");
    assert_eq!(std::fs::read_to_string(&legacy).expect("legacy file survives"), r#"{"contrast":55}"#);
}

#[test]
fn corrupt_legacy_preferences_yield_defaults_without_quarantine() {
    let dir = tempfile::tempdir().expect("isolated corrupt legacy probe");
    let canonical = dir.path().join("canonical/preferences.json");
    let legacy = dir.path().join("legacy/preferences.json");
    std::fs::create_dir_all(legacy.parent().unwrap()).expect("create legacy dir");
    std::fs::write(&legacy, r#"{"theme":"ciapre","contrast":oops"#).expect("seed corrupt legacy");

    let loaded = Preferences::load_from(&canonical, Some(&legacy));

    assert!(loaded.theme.is_none(), "corrupt legacy must not partially load");
    assert!(legacy.exists(), "legacy file is read-only and survives a parse failure");
    assert!(!legacy.with_extension("json.corrupt").exists(), "legacy file must not be quarantined");
}

#[test]
fn zen_mode_defaults_to_zen_and_round_trips_both_choices() {
    let legacy: Preferences = serde_json::from_str(r#"{"theme":"ciapre"}"#).unwrap();
    assert!(legacy.zen_mode(), "missing values keep fresh installs in zen");

    for choice in [false, true] {
        let preferences = Preferences { zen_mode: Some(choice), ..Preferences::default() };
        let serialized = serde_json::to_string(&preferences).unwrap();
        assert!(serialized.contains(&format!("\"zenMode\":{choice}")), "saved key is stable: {serialized}");
        let loaded: Preferences = serde_json::from_str(&serialized).unwrap();
        assert_eq!(loaded.zen_mode(), choice);
    }
}
