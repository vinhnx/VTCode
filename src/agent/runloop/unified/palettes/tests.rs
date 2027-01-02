use super::*;
use chrono::{TimeZone, Utc};
use vtcode_core::utils::session_archive::{SessionArchiveMetadata, SessionSnapshot};
use vtcode_ui::tui::app::InlineCommand;

#[test]
#[serial_test::serial]
fn diff_palette_row_previews_and_leaving_it_restores_the_saved_palette() {
    let (sender, mut commands) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let original_theme_id = theme::active_theme_id();
    let other_theme = theme::available_themes()
        .into_iter()
        .find(|id| *id != original_theme_id)
        .expect("a second theme")
        .to_string();
    let open = || ActivePalette::Theme {
        original_theme_id: original_theme_id.clone(),
        original_diff_palette: DiffPalette::Default,
    };
    let mut repainted = || {
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, InlineCommand::SetTheme { .. }))
    };
    set_diff_palette(DiffPalette::Default);

    let mut preview = |selection| {
        handle_palette_preview(open(), selection, &mut renderer, &handle).expect("preview");
        (theme::active_theme_id(), configured_diff_palette())
    };
    let on_theme = preview(InlineListSelection::Theme(other_theme.clone()));
    let on_row = preview(diff_palette_selection());
    assert!(repainted());
    let back_on_theme = preview(InlineListSelection::Theme(other_theme.clone()));
    preview(diff_palette_selection());
    repainted();
    let closed = handle_palette_cancel(open(), &mut renderer, &handle).expect("cancel");
    let after_cancel = (theme::active_theme_id(), configured_diff_palette());

    assert_eq!(on_theme, (other_theme.clone(), DiffPalette::Default));
    assert_eq!(on_row, (original_theme_id.clone(), DiffPalette::ColorblindDark));
    assert_eq!(back_on_theme, (other_theme, DiffPalette::Default));
    assert!(closed.is_none());
    assert_eq!(after_cancel, (original_theme_id, DiffPalette::Default));
    assert!(repainted(), "Esc must repaint the diffs on screen");
}

#[test]
fn normalize_config_selection_maps_cycle_prev_to_cycle() {
    let selection = InlineListSelection::ConfigAction("ui.display_mode:cycle_prev".to_string());
    let normalized = normalize_config_selection(&selection);
    assert_eq!(normalized, InlineListSelection::ConfigAction("ui.display_mode:cycle".to_string()));
}

#[test]
fn normalize_config_selection_maps_dec_to_inc() {
    let selection = InlineListSelection::ConfigAction("context.max_context_tokens:dec".to_string());
    let normalized = normalize_config_selection(&selection);
    assert_eq!(normalized, InlineListSelection::ConfigAction("context.max_context_tokens:inc".to_string()));
}

#[test]
fn utility_settings_actions_do_not_replace_remembered_entry() {
    for action in [
        ACTION_OPEN_ROOT,
        ACTION_RELOAD,
        ACTION_RESET,
        ACTION_RESET_CANCEL,
        ACTION_RESET_CONFIRM,
        ACTION_BACK,
    ] {
        assert!(!should_remember_settings_selection(&InlineListSelection::ConfigAction(action.to_string(),)));
    }
}

#[test]
fn session_search_value_includes_workspace_model_and_counts() {
    let listing = SessionListing {
        path: "/tmp/session.json".into(),
        snapshot: SessionSnapshot {
            metadata: SessionArchiveMetadata::new(
                "vtcode",
                "/workspace/vtcode",
                "gpt-5.6-sol",
                "openai",
                "sunrise",
                "medium",
            ),
            started_at: Utc.with_ymd_and_hms(2026, 3, 11, 9, 0, 0).unwrap(),
            ended_at: Utc.with_ymd_and_hms(2026, 3, 11, 9, 5, 0).unwrap(),
            total_messages: 12,
            distinct_tools: vec!["exec_command".to_string(), "code_search".to_string()],
            transcript: Vec::new(),
            messages: Vec::new(),
            progress: None,
            error_logs: Vec::new(),
        },
    };

    let value = session_search_value(&listing, "2026-03-11 16:05", "5m 0s", 2);
    assert!(value.contains("vtcode"));
    assert!(value.contains("gpt-5.6-sol"));
    assert!(value.contains("2026-03-11 16:05"));
    assert!(value.contains("5m 0s"));
    assert!(value.contains("12 messages"));
    assert!(value.contains("2 tools"));
}

#[test]
fn program_status_live_reload_projects_opt_in_and_disable() {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let mut cfg = VTCodeConfig::default();
    let bootstrap = SessionBootstrap::default();
    for enabled in [true, false] {
        cfg.ui.program_status.enabled = enabled;
        cfg.ui.program_resume.enabled = enabled;
        apply_ui_config(&mut renderer, &handle, &cfg, &bootstrap);
        let mut projections = Vec::new();
        let mut resume_projections = Vec::new();
        while let Ok(command) = receiver.try_recv() {
            match command {
                InlineCommand::ProgramStatus(update) => projections.push(update),
                InlineCommand::ProgramResume(update) => resume_projections.push(update),
                _ => {}
            }
        }
        assert_eq!(projections, vec![vtcode_commons::program_status::ProgramStatusUpdate::Configure { enabled }]);
        assert_eq!(
            resume_projections,
            vec![vtcode_commons::program_resume::ProgramResumeUpdate::Configure { enabled }]
        );
    }
}
