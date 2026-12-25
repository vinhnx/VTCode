use super::*;
use crate::tui::core_tui::app::session::AppSession;
use crate::tui::core_tui::app::types::InlineCommand;
use crate::tui::core_tui::session::config::AppearanceConfig;
use crate::tui::core_tui::types::{InlineSegment, InlineTextStyle, InlineTheme};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::tui::core_tui::runner::TuiSessionDriver;

mod search;
fn test_session() -> AppSession {
    AppSession::new(InlineTheme::default(), None, 24)
}

#[test]
fn theme_change_rebuilds_unchanged_capture_styles() {
    let mut session = test_session();
    add_block(&mut session, &["captured output"]);
    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    let before = viewer.messages[0].rich_lines.clone();
    session.handle_command(InlineCommand::SetTheme {
        theme: InlineTheme {
            foreground: Some(anstyle::Color::Rgb(anstyle::RgbColor(12, 34, 56))),
            ..Default::default()
        },
    });
    viewer.refresh(&session, 40, 10);
    let fresh = ToolOutputViewerState::open(&session, 40, 10);
    assert_ne!(before, viewer.messages[0].rich_lines);
    assert_eq!(viewer.messages[0].rich_lines, fresh.messages[0].rich_lines);
}

#[test]
fn shrinking_viewer_keeps_bottom_follow() {
    let mut session = test_session();
    for _ in 0..20 {
        add_block(&mut session, &["output"]);
    }
    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    assert!(viewer.is_at_bottom(10));
    viewer.refresh(&session, 40, 5);
    assert!(viewer.is_at_bottom(5));
}

fn text_segment(text: impl Into<String>) -> InlineSegment {
    InlineSegment {
        text: text.into(),
        style: Arc::new(InlineTextStyle::default()),
    }
}

fn add_block(session: &mut AppSession, lines: &[&str]) {
    session.tool_output_blocks.push(ToolOutputBlock {
        lines: lines.iter().map(|line| (*line).to_string()).collect(),
        ..Default::default()
    });
    session.tool_output_revision += 1;
}

#[test]
fn unanchored_capture_stays_at_its_recorded_transcript_position() {
    let mut session = test_session();
    session.core.push_line(InlineMessageKind::Agent, vec![text_segment("before")]);
    session.handle_command(InlineCommand::RecordToolOutput { id: 91, lines: vec!["captured output".to_string()] });
    session.core.push_line(InlineMessageKind::Agent, vec![text_segment("after")]);

    let mut viewer = ToolOutputViewerState::open(&session, 60, 8);
    let export = viewer.export_text();
    assert!(export.find("before").unwrap() < export.find("captured output").unwrap());
    assert!(export.find("captured output").unwrap() < export.find("after").unwrap());
}

#[test]
fn prompt_gutter_shows_in_review_but_never_in_its_export() {
    let mut session = test_session();
    let prompt = text_segment("cargo nextest run --locked with every feature enabled");
    session.core.push_line(InlineMessageKind::User, vec![prompt]);

    let mut viewer = ToolOutputViewerState::open(&session, 30, 8);
    let shown = viewer.messages[0]
        .rich_lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    assert!(shown.iter().any(|row| row.starts_with(">\u{a0}cargo")), "{shown:?}");
    assert!(shown.iter().any(|row| row.starts_with("\u{a0}\u{a0}with")), "{shown:?}");
    let export = viewer.export_text();
    assert!(!export.contains(['>', '\u{a0}']), "{export:?}");
    assert!(export.contains("cargo nextest run --locked\nwith every feature enabled"), "{export:?}");
}

#[test]
fn refresh_appends_without_rebuilding_unchanged_blocks() {
    let mut session = test_session();
    add_block(&mut session, &["• Ran first", "  └ alpha"]);
    add_block(&mut session, &["• Ran second", "  └ beta"]);

    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    let original_first = viewer.messages[0].revision;

    add_block(&mut session, &["• Ran third", "  └ gamma"]);
    viewer.refresh(&session, 40, 10);

    assert_eq!(viewer.messages[0].revision, original_first);
    assert_eq!(viewer.messages.len(), 3);
    assert!(viewer.export_text().contains("gamma"));
}

#[test]
fn refresh_rebuilds_grouped_info_head_after_detail_append() {
    let mut session = test_session();
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Info,
        segments: vec![text_segment("first diagnostic detail")],
    });
    let mut viewer = ToolOutputViewerState::open(&session, 60, 10);
    assert!(
        viewer.messages[0]
            .lines
            .iter()
            .any(|line| line.contains("first diagnostic detail"))
    );

    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Info,
        segments: vec![text_segment("second diagnostic detail")],
    });
    viewer.refresh(&session, 60, 10);

    assert!(
        viewer.messages[0]
            .lines
            .iter()
            .any(|line| line.contains("second diagnostic detail"))
    );
    assert!(
        viewer.messages[0]
            .rich_lines
            .iter()
            .map(line_text)
            .any(|line| line.contains("second diagnostic detail"))
    );
}

#[test]
fn grouped_review_revision_aggregates_only_the_group_head() {
    let mut session = test_session();
    for detail in ["first detail", "second detail", "third detail"] {
        session.handle_command(InlineCommand::AppendLine {
            kind: InlineMessageKind::Info,
            segments: vec![text_segment(detail)],
        });
    }

    let sources = collect_review_sources(&session);
    let revisions = sources
        .into_iter()
        .filter_map(|source| match source.kind {
            ReviewSourceKind::Core(index) if index < 3 => Some(source.revision),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(revisions, vec![3, 2, 3]);
}

#[test]
fn refresh_reflows_blocks_when_width_changes() {
    let mut session = test_session();
    add_block(&mut session, &["• Ran a command with a long output line"]);

    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    let wide_lines = viewer.messages[0].lines.len();
    viewer.refresh(&session, 12, 10);

    assert!(viewer.messages[0].lines.len() > wide_lines);
}

#[test]
fn search_uses_cached_lowercase_lines() {
    let mut session = test_session();
    add_block(&mut session, &["• Ran Alpha"]);
    add_block(&mut session, &["  └ beta alpha"]);

    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    viewer.search.query = "alpha".to_string();
    viewer.recompute_matches();
    let lowered = viewer.messages[0].lowered_lines.as_ref().expect("lowered lines cached")[0].clone();

    viewer.jump_next_match(10);
    viewer.recompute_matches();

    assert!(lowered.contains("alpha"));
    assert_eq!(viewer.search.matches, vec![0, 1]);
}

fn flash_search_fixture() -> ToolOutputViewerState {
    let mut viewer = ToolOutputViewerState {
        messages: vec![CachedToolOutputBlock {
            lines: vec!["alpha one".into(), "plain filler".into(), "alpha two".into()],
            rich_lines: vec![
                Line::raw("alpha one"),
                Line::raw("plain filler"),
                Line::raw("alpha two"),
            ],
            ..Default::default()
        }],
        ..Default::default()
    };
    viewer.update_row_offsets();
    viewer
}

#[test]
fn search_jump_flashes_landing_row_and_next_match_moves_it() {
    let mut viewer = flash_search_fixture();
    viewer.start_search();
    viewer.insert_search_text("alpha");
    viewer.commit_search(3);
    assert_eq!(viewer.search.matches, vec![0, 2]);
    assert!(viewer.row_flashed(0));
    assert!(!viewer.row_flashed(1));
    assert!(!viewer.row_flashed(2));
    let lines = viewer.visible_lines(3);
    for (row, line) in lines.iter().enumerate().take(3) {
        let modifiers = line.style.add_modifier;
        if row == 0 {
            assert!(modifiers.contains(Modifier::REVERSED), "landing row keeps the match mark");
            assert!(modifiers.contains(Modifier::BOLD), "landing row flashes bold");
        } else {
            assert!(!modifiers.contains(Modifier::REVERSED), "row {row} is not the current match");
            assert!(!modifiers.contains(Modifier::BOLD), "row {row} does not flash");
        }
    }
    // Cycling re-arms: the flash moves with the current match.
    viewer.jump_next_match(3);
    assert_eq!(viewer.current_match_line(), Some(2));
    assert!(!viewer.row_flashed(0));
    assert!(viewer.row_flashed(2));
    let lines = viewer.visible_lines(3);
    assert!(!lines[0].style.add_modifier.contains(Modifier::BOLD));
    assert!(lines[2].style.add_modifier.contains(Modifier::REVERSED));
    assert!(lines[2].style.add_modifier.contains(Modifier::BOLD));
}

#[test]
fn flash_expires_on_deadline_and_keeps_the_persistent_match_mark() {
    let mut viewer = flash_search_fixture();
    viewer.start_search();
    viewer.insert_search_text("alpha");
    viewer.commit_search(3);
    assert!(viewer.row_flashed(0));
    viewer.flash.as_mut().expect("jump arms a flash").expires_at = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .expect("test clock backdates 1s");
    viewer.expire_flash();
    assert!(viewer.flash.is_none());
    assert!(!viewer.row_flashed(0));
    let lines = viewer.visible_lines(3);
    assert!(lines[0].style.add_modifier.contains(Modifier::REVERSED), "expired flash keeps the match mark");
    assert!(!lines[0].style.add_modifier.contains(Modifier::BOLD), "expired flash drops bold");
}

#[test]
fn zero_match_commit_clears_a_live_flash() {
    let mut viewer = flash_search_fixture();
    viewer.start_search();
    viewer.insert_search_text("alpha");
    viewer.commit_search(3);
    assert!(viewer.flash.is_some());
    viewer.start_search();
    // Pending seeds from the committed query, so this commits "alphazz": zero matches.
    viewer.insert_search_text("zzz");
    viewer.commit_search(3);
    assert!(viewer.search.matches.is_empty());
    assert!(viewer.flash.is_none(), "a 0-match state tints nothing");
}

#[test]
fn export_text_is_cached_until_a_new_block_arrives() {
    let mut session = test_session();
    add_block(&mut session, &["• Ran alpha"]);

    let mut viewer = ToolOutputViewerState::open(&session, 40, 10);
    let exported = viewer.export_text();
    assert!(exported.contains("alpha"));
    assert_eq!(viewer.cached_export_text.as_deref(), Some(exported.as_str()));

    add_block(&mut session, &["• Ran beta"]);
    viewer.refresh(&session, 40, 10);

    assert_eq!(viewer.cached_export_text, None);
    let refreshed = viewer.export_text();
    assert!(refreshed.contains("alpha"));
    assert!(refreshed.contains("beta"));
}

#[test]
fn viewer_keeps_complete_output_for_each_tool_call() {
    let mut session = test_session();
    add_block(
        &mut session,
        &[
            "• Ran cargo check",
            "  └ first complete line",
            "    final complete line",
        ],
    );
    add_block(&mut session, &["• Ran cargo fmt", "  └ fmt complete"]);

    let viewer = ToolOutputViewerState::open(&session, 80, 10);
    let export = viewer.clone().export_text();

    assert!(export.contains("first complete line"));
    assert!(export.contains("final complete line"));
    assert!(export.contains("• Ran cargo fmt"));
    assert!(!export.contains("Ran 2 commands"));
}

#[test]
fn raw_export_strips_ansi_from_complete_captures() {
    let mut session = test_session();
    add_block(&mut session, &["\u{1b}[31m• Ran colored\u{1b}[0m", "\u{1b}[32mcomplete\u{1b}[0m"]);

    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    let export = viewer.export_text();

    // The painted row drops the marker; copied and exported text keeps it.
    let painted: String = viewer.messages[0].rich_lines[0]
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(painted.starts_with("  Ran colored"), "{painted:?}");
    assert_eq!(export, "• Ran colored\ncomplete");
    assert!(!export.contains('\u{1b}'));
}

#[test]
fn whole_conversation_export_preserves_order_and_complete_tool_output() {
    let mut session = test_session();
    session.handle_command(InlineCommand::AppendPastedMessage {
        kind: InlineMessageKind::User,
        text: "user request".to_string(),
        line_count: 1,
    });
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Agent,
        segments: vec![text_segment("assistant before tool")],
    });
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Policy,
        segments: vec![text_segment("reasoning")],
    });
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 0,
        lines: vec![
            "• Ran cargo check".to_string(),
            "  └ complete stdout".to_string(),
            "    complete stderr".to_string(),
        ],
    });
    session.handle_command(InlineCommand::AppendToolOutputLine {
        id: 0,
        kind: InlineMessageKind::Info,
        segments: vec![text_segment("• Ran cargo check")],
    });
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Warning,
        segments: vec![text_segment("warning after tool")],
    });
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Error,
        segments: vec![text_segment("error after tool")],
    });
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Agent,
        segments: vec![text_segment("assistant after tool")],
    });

    let mut viewer = ToolOutputViewerState::open(&session, 100, 20);
    let export = viewer.export_text();
    let ordered = [
        "user request",
        "assistant before tool",
        "reasoning",
        "• Ran cargo check",
        "complete stdout",
        "complete stderr",
        "warning after tool",
        "error after tool",
        "assistant after tool",
    ];
    let positions = ordered
        .iter()
        .map(|needle| export.find(needle).expect("conversation entry in export"))
        .collect::<Vec<_>>();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(
        viewer
            .messages
            .iter()
            .filter(|message| message.key == ReviewBlockKey::Tool(0))
            .count(),
        1
    );

    let rich_mode = viewer.render_mode();
    viewer.toggle_render_mode();
    assert_eq!(rich_mode, TranscriptRenderMode::Rich);
    assert_eq!(viewer.render_mode(), TranscriptRenderMode::Raw);
    assert_eq!(viewer.export_text(), export);
}

#[test]
fn whole_review_stops_before_following_anchored_pty_call() {
    let mut session = test_session();
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 1,
        lines: vec!["• Ran first".to_string(), "  └ first output".to_string()],
    });
    session.handle_command(InlineCommand::AppendCompactActivity(
        vtcode_commons::ui_protocol::CompactActivityMetadata {
            group_id: 1,
            facts: vtcode_commons::activity_summary::ActivityFacts { commands: 1, ..Default::default() },
            command: Some("first".to_string().into()),
            hidden_line_count: 1,
            suffix: None,
            review_anchor: Some(1),
            review_anchors: vec![1],
        },
    ));
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Pty,
        segments: vec![text_segment("• Ran second")],
    });
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 2,
        lines: vec!["• Ran second".to_string(), "  └ second output".to_string()],
    });

    let mut viewer = ToolOutputViewerState::open(&session, 100, 20);
    let export = viewer.export_text();
    assert!(export.find("first output").unwrap() < export.find("second output").unwrap());
    assert_eq!(export.matches("• Ran second").count(), 1);
}

#[test]
fn whole_conversation_export_keeps_follow_up_guidance() {
    let mut session = test_session();
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 7,
        lines: vec![
            "• Ran cargo check".to_string(),
            "  └ complete output".to_string(),
            "    Review the result before continuing.".to_string(),
        ],
    });
    session.handle_command(InlineCommand::AppendToolOutputLine {
        id: 7,
        kind: InlineMessageKind::Info,
        segments: vec![text_segment("• Ran cargo check")],
    });

    let mut viewer = ToolOutputViewerState::open(&session, 100, 20);
    assert!(viewer.export_text().contains("Review the result before continuing."));
}

#[test]
fn active_transcript_updates_refresh_without_reopening() {
    let mut session = test_session();
    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Agent,
        segments: vec![text_segment("initial response")],
    });
    let mut viewer = ToolOutputViewerState::open(&session, 80, 10);
    assert!(viewer.export_text().contains("initial response"));

    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Agent,
        segments: vec![text_segment("streamed continuation")],
    });
    viewer.refresh(&session, 80, 10);
    let export = viewer.export_text();
    assert!(export.contains("streamed continuation"));
}

fn two_capture_group_session() -> AppSession {
    let mut session = test_session();
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 11,
        lines: vec!["• Ran first".to_string(), "  └ first output".to_string()],
    });
    session.handle_command(InlineCommand::AppendCompactActivity(
        vtcode_commons::ui_protocol::CompactActivityMetadata {
            group_id: 1,
            facts: vtcode_commons::activity_summary::ActivityFacts { commands: 1, ..Default::default() },
            command: Some("first".to_string().into()),
            hidden_line_count: 1,
            suffix: None,
            review_anchor: Some(11),
            review_anchors: vec![11],
        },
    ));
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 12,
        lines: vec!["• Ran second".to_string(), "  └ second output".to_string()],
    });
    session.handle_command(InlineCommand::ReplaceCompactActivity(
        vtcode_commons::ui_protocol::CompactActivityMetadata {
            group_id: 1,
            facts: vtcode_commons::activity_summary::ActivityFacts { commands: 2, ..Default::default() },
            command: None,
            hidden_line_count: 2,
            suffix: None,
            review_anchor: Some(11),
            review_anchors: vec![11, 12],
        },
    ));
    session
}

#[test]
fn focused_open_flashes_logical_row_when_viewport_clamps_scroll() {
    let session = two_capture_group_session();
    // Tall viewport: everything fits, so scroll clamps to 0 while the
    // requested capture still starts at its logical row.
    let viewer = ToolOutputViewerState::open_focused(&session, 80, 20, Some(12));
    assert_eq!(viewer.scroll_top, 0);
    assert!(viewer.row_flashed(2), "tint lands on the capture, not the clamped top");
    assert!(!viewer.row_flashed(0));
}

#[test]
fn viewer_flash_requests_animation_ticks_until_cleared() {
    let mut session = two_capture_group_session();
    assert!(!session.needs_animation_tick(), "idle session rests");
    session.open_tool_output_viewer(80, 20, Some(12));
    assert!(
        session.tool_output_viewer_state.as_ref().expect("viewer open").flash_live(),
        "focused open arms a tint"
    );
    assert!(session.needs_animation_tick(), "armed tint needs ticks");
    {
        let viewer = session.tool_output_viewer_state.as_mut().expect("viewer open");
        viewer.flash.as_mut().expect("tint armed").expires_at = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .expect("test clock backdates 1s");
    }
    {
        // What the tick-driven render runs before painting.
        let viewer = session.tool_output_viewer_state.as_mut().expect("viewer open");
        viewer.expire_flash();
    }
    assert!(!session.needs_animation_tick(), "cleared tint rests");
}

#[test]
fn hidden_viewer_flash_skips_animation_ticks_until_visible() {
    let mut session = two_capture_group_session();
    session.open_tool_output_viewer(80, 20, Some(12));
    assert!(session.needs_animation_tick(), "armed tint needs ticks while visible");
    session.core.apply_terminal_visibility_report(false);
    assert!(!session.needs_animation_tick(), "hidden view must suppress ticks despite armed tint");
    session.core.apply_terminal_visibility_report(true);
    assert!(session.needs_animation_tick(), "returning visible must resume ticks for live tint");
}

#[test]
fn focused_review_jumps_to_the_requested_capture_in_a_group() {
    let session = two_capture_group_session();

    let viewer = ToolOutputViewerState::open_focused(&session, 80, 2, Some(12));

    assert_eq!(
        viewer.messages.iter().map(|message| message.key).collect::<Vec<_>>(),
        vec![ReviewBlockKey::Tool(11), ReviewBlockKey::Tool(12)]
    );
    assert_eq!(viewer.scroll_top, 2);
    assert_eq!(viewer.focus_target, None);
    assert!(viewer.row_flashed(2), "deeplink landing tints");
    assert!(!viewer.row_flashed(0), "other rows stay untinted");
    // Baseline-relative: rich rows may already be bold from shell styling; the
    // tint must add REVERSED without adding match-bold.
    let base_bold = viewer
        .line_for_mode_at(2)
        .is_some_and(|line| line.style.add_modifier.contains(Modifier::BOLD));
    let lines = viewer.visible_lines(2);
    assert!(lines[0].style.add_modifier.contains(Modifier::REVERSED), "tint reads without a search match");
    assert_eq!(lines[0].style.add_modifier.contains(Modifier::BOLD), base_bold, "tint without a match adds no bold");
}

#[test]
fn compact_activity_hint_uses_the_primary_review_binding() {
    let session = test_session();
    let hint = compact_activity_hint_text(&session).expect("default review binding should have a hint");
    assert_eq!(hint, "Ctrl+T");
}

#[test]
fn compact_activity_hint_underlines_click_affordance() {
    let session = test_session();
    let metadata = vtcode_commons::ui_protocol::CompactActivityMetadata {
        group_id: 7,
        facts: vtcode_commons::activity_summary::ActivityFacts { commands: 2, ..Default::default() },
        command: None,
        hidden_line_count: 0,
        suffix: None,
        review_anchor: Some(7),
        review_anchors: vec![7],
    };
    let segments = compact_activity_segments(&session, &metadata);
    let text: String = segments.iter().map(|segment| segment.text.as_str()).collect();
    assert!(text.contains("2 commands"));
    assert!(text.contains("Ctrl+T"));
    let action = segments
        .iter()
        .find(|segment| segment.text == "Ctrl+T")
        .expect("click affordance");
    assert!(action.style.effects.contains(anstyle::Effects::UNDERLINE));
}

#[test]
fn compact_activity_hint_refreshes_when_review_binding_changes() {
    let mut session = test_session();
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 12,
        lines: vec!["• Ran printf hint".to_string(), "  └ output".to_string()],
    });
    session.handle_command(InlineCommand::AppendCompactActivity(
        vtcode_commons::ui_protocol::CompactActivityMetadata {
            group_id: 12,
            facts: vtcode_commons::activity_summary::ActivityFacts { commands: 1, ..Default::default() },
            command: Some("printf hint".to_string().into()),
            hidden_line_count: 1,
            suffix: None,
            review_anchor: Some(12),
            review_anchors: vec![12],
        },
    ));

    let initial = session.core.lines[0]
        .segments
        .iter()
        .map(|segment| segment.text.as_str())
        .collect::<String>();
    assert!(initial.contains("Ctrl+T"));

    let mut bindings = hashbrown::HashMap::new();
    bindings.insert("open_transcript_review".to_string(), vec!["ctrl+x".to_string()]);
    session.handle_command(InlineCommand::SetKeyBindings { bindings });

    let refreshed = session.core.lines[0]
        .segments
        .iter()
        .map(|segment| segment.text.as_str())
        .collect::<String>();
    assert!(refreshed.contains("Ctrl+X"));
    assert!(!refreshed.contains("Ctrl+T"));
}

#[test]
fn transcript_review_controls_follow_appearance_configuration() {
    let appearance = AppearanceConfig {
        show_transcript_review_hints: false,
        show_transcript_review_shortcut_guide: false,
        show_transcript_review_close_button: false,
        ..AppearanceConfig::default()
    };
    let session = AppSession::new_with_logs(
        InlineTheme::default(),
        None,
        24,
        true,
        Some(appearance),
        Vec::new(),
        "Agent TUI".to_string(),
    );

    assert!(compact_activity_hint_text(&session).is_none());
    assert!(transcript_review_shortcut_hint(&session, false).is_none());
    assert!(transcript_review_shortcut_hint(&session, true).is_none());
    assert!(!session.core.transcript_review_close_button_visible());
    let metadata = vtcode_commons::ui_protocol::CompactActivityMetadata {
        group_id: 1,
        facts: vtcode_commons::activity_summary::ActivityFacts { commands: 1, ..Default::default() },
        command: Some("printf configured".to_string().into()),
        hidden_line_count: 1,
        suffix: None,
        review_anchor: Some(1),
        review_anchors: vec![1],
    };
    let segs = compact_activity_segments(&session, &metadata);
    // Unified count form: •, Ran, count + hidden count, no headline.
    assert!(segs.len() > 1);
    let text: String = segs.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(text, "• Ran a command · +1 line");
    assert!(!text.contains("Ctrl+T"));
}

#[test]
fn compact_activity_hint_updates_when_appearance_is_reloaded() {
    let mut session = test_session();
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 48,
        lines: vec!["• Ran printf reload".to_string(), "  └ complete output".to_string()],
    });
    session.handle_command(InlineCommand::AppendCompactActivity(
        vtcode_commons::ui_protocol::CompactActivityMetadata {
            group_id: 48,
            facts: vtcode_commons::activity_summary::ActivityFacts { commands: 1, ..Default::default() },
            command: Some("printf reload".to_string().into()),
            hidden_line_count: 1,
            suffix: None,
            review_anchor: Some(48),
            review_anchors: vec![48],
        },
    ));
    // Count form: •, Ran, count, hidden count, plus hint segments (separator, binding).
    assert!(session.core.lines[0].segments.len() > 3);
    let hint_text: String = session.core.lines[0].segments.iter().map(|s| s.text.as_str()).collect();
    assert!(hint_text.contains("Ctrl+T"));

    let mut appearance = session.core.appearance.clone();
    appearance.show_transcript_review_hints = false;
    session.handle_command(InlineCommand::SetAppearance { appearance });

    // Without hint, the count-form segments remain.
    assert!(session.core.lines[0].segments.len() > 1);
    let plain_text: String = session.core.lines[0].segments.iter().map(|s| s.text.as_str()).collect();
    assert!(!plain_text.contains("click to expand"));
}

#[test]
fn repeated_command_captures_keep_their_identity_and_order() {
    let mut session = test_session();
    for (id, output) in [(1, "first capture"), (2, "second capture")] {
        session.handle_command(InlineCommand::RecordToolOutput {
            id,
            lines: vec![format!("capture block {id}"), format!("  └ {output}")],
        });
        session.handle_command(InlineCommand::AppendToolOutputLine {
            id,
            kind: InlineMessageKind::Info,
            segments: vec![text_segment("• Ran cargo check")],
        });
    }

    let viewer = ToolOutputViewerState::open(&session, 100, 20);
    let export = viewer.clone().export_text();
    assert!(
        export.find("first capture").expect("first capture") < export.find("second capture").expect("second capture")
    );
}

#[test]
fn unanchored_failed_capture_stays_before_following_compact_activity() {
    let mut session = test_session();
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 21,
        lines: vec![
            "• Ran failed command".to_string(),
            "    failed: command exited with status 1".to_string(),
        ],
    });
    session.handle_command(InlineCommand::RecordToolOutput {
        id: 22,
        lines: vec!["• Ran successful command".to_string(), "  └ success output".to_string()],
    });
    session.handle_command(InlineCommand::AppendCompactActivity(
        vtcode_commons::ui_protocol::CompactActivityMetadata {
            group_id: 22,
            facts: vtcode_commons::activity_summary::ActivityFacts { commands: 1, ..Default::default() },
            command: Some("successful command".to_string().into()),
            hidden_line_count: 1,
            suffix: None,
            review_anchor: Some(22),
            review_anchors: vec![22],
        },
    ));

    let mut viewer = ToolOutputViewerState::open(&session, 100, 20);
    let export = viewer.export_text();
    assert!(
        export.find("failed: command exited").expect("failed capture")
            < export.find("success output").expect("successful capture")
    );
}
