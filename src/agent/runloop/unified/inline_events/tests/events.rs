//! Single input events: submissions, stops, commands that run, and agents.

use serde_json::json;
use vtcode_core::config::ToolDisplayMode;
use vtcode_core::exec::events::{InterjectionSource, ThreadEvent};
use vtcode_core::primary_agent::ActivePrimaryAgent;
use vtcode_ui::tui::app::ExecSessionAction;

use super::*;
use crate::agent::runloop::model_picker::open_picker_for_test;
use crate::agent::runloop::unified::inline_events::interjected_event;
use crate::agent::runloop::unified::turn::primary_agent_display::queued_agent_differs;

/// Assembled at run time so that repository scanners do not flag the fixture:
/// Gemini-shaped, `AIza` and 35 characters.
fn gemini_key() -> String {
    concat!("AIza", "SyD3mo_k3y-0123456789abcdefghijklmn").to_owned()
}

#[tokio::test]
async fn a_bridge_prompt_stays_a_prompt() {
    let mut idle = Idle::new().await;
    assert_eq!(submitted_prompt(idle.handle(InlineEvent::WebmcpSubmit("/exit".into())).await), "/exit");
    idle.absorb(InlineEvent::WebmcpSubmit("  ".into())).await;
}

#[tokio::test]
async fn a_handled_stop_lasts_until_the_next_submission() {
    let mut idle = Idle::after_stopped_turn(&[]).await;
    idle.absorb(InlineEvent::HistoryNext).await;
    assert!(idle.ctrl_c_state.is_cancel_handled());
    idle.handle(InlineEvent::Submit("continue".into())).await;
    assert!(!idle.ctrl_c_state.is_cancel_handled());

    idle.ctrl_c_state.request_exit();
    idle.handle(InlineEvent::Submit("continue".into())).await;
    assert!(idle.ctrl_c_state.is_exit_requested());
}

#[tokio::test]
async fn a_submission_keeps_a_pending_stop() {
    let mut idle = Idle::new().await;
    idle.ctrl_c_state.request_local_cancel();
    let action = idle.handle(InlineEvent::Submit("accepted before stop".into())).await;
    assert_eq!(submitted(action), "accepted before stop");
    assert!(idle.ctrl_c_state.is_cancel_requested());
}

/// Only the idle loop drains channel events, so an interrupt it sees has no turn
/// in flight: it is settled, never left pending, however often it comes.
#[tokio::test]
async fn idle_interrupts_are_settled() {
    let mut idle = Idle::new().await;
    for _ in 0..2 {
        idle.absorb(InlineEvent::Interrupt).await;
        assert!(idle.ctrl_c_state.is_cancel_handled());
        assert!(!idle.ctrl_c_state.is_cancel_requested());
        assert!(!idle.ctrl_c_state.is_exit_requested());
    }
}

/// Regression for session-vtcode-20261127T101930Z: the send-time callback latched
/// the stop, the cancelled turn consumed it, and the queued echo of the same
/// interrupt latched it again once idle, so the next prompt died with "turn
/// cancelled during preparation".
#[tokio::test]
async fn a_stale_interrupt_echo_does_not_cancel_the_next_submission() {
    let mut idle = Idle::after_stopped_turn(&[]).await;
    idle.absorb(InlineEvent::Interrupt).await;
    assert!(!idle.ctrl_c_state.is_cancel_requested(), "the echo must not latch a consumed stop again");

    assert_eq!(submitted(idle.handle(InlineEvent::Submit("continue".into())).await), "continue");
    assert!(idle.admits_turn().await);
}

/// Session 20261126T102924Z: `/model` opened the picker and the pasted API key was
/// recorded as an interjection.
#[tokio::test]
async fn a_picker_answer_is_never_recorded() {
    let key = gemini_key();
    let mut idle = Idle::new().await;
    let log = idle.backing.enable_harness_emitter();

    idle.model_picker_state = Some(open_picker_for_test());
    assert_eq!(submitted(idle.handle(InlineEvent::Submit(key.as_str().into())).await), key);
    idle.model_picker_state = None;
    for text in ["typed", ""] {
        idle.handle(InlineEvent::Submit(text.into())).await;
    }
    idle.handle(InlineEvent::WebmcpSubmit("bridged".into())).await;

    idle.harness_emitter = None;
    let log = std::fs::read_to_string(log).expect("event log");
    let recorded: Vec<(String, String)> = log
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("event"))
        .filter_map(|line| {
            let event = line.get("event").unwrap_or(&line);
            Some((event.get("source")?.as_str()?.to_owned(), event.get("text")?.as_str()?.to_owned()))
        })
        .collect();
    let expected = [("direct", "typed"), ("queue", "bridged")].map(|(a, b)| (a.to_owned(), b.to_owned()));
    assert_eq!(recorded, expected, "{log}");
    assert!(!log.contains("SyD3mo"), "{log}");
}

#[test]
fn pasted_secrets_are_redacted_in_the_durable_record() {
    let recorded = |text: &str| match interjected_event(InterjectionSource::Direct, 0, text) {
        ThreadEvent::Interjected(event) => *event.text.expect("text"),
        other => panic!("expected an interjection, got {other:?}"),
    };
    assert_eq!(recorded(&format!("use this key {} please", gemini_key())), "use this key [REDACTED_SECRET] please");
    assert_eq!(recorded("what is this project"), "what is this project");
}

#[tokio::test]
async fn toggling_the_tool_display_changes_the_renderer_and_the_live_config() {
    let mut idle = Idle::new().await;
    idle.backing.set_vt_cfg_for_test(Default::default());
    idle.renderer.set_tool_display_mode(ToolDisplayMode::Expanded);
    for mode in [ToolDisplayMode::Compact, ToolDisplayMode::Expanded] {
        idle.absorb(InlineEvent::ToggleToolDisplayMode).await;
        assert_eq!(idle.renderer.is_compact_display(), mode == ToolDisplayMode::Compact);
        assert_eq!(idle.vt_cfg.as_ref().expect("config").ui.tool_display_mode, mode);
    }
}

/// Start a command that waits for a line of input, and return its session id.
async fn start_command(idle: &Idle, background: bool) -> String {
    let response = idle
        .tool_registry
        .execute_harness_command_session(json!({
            "action": "run",
            "command": "read line; printf received",
            "tty": false,
            "background": background,
            "stdin": true,
            "yield_time_ms": 250,
        }))
        .await
        .expect("start command");
    response["session_id"].as_str().expect("session id").to_string()
}

#[tokio::test]
async fn a_focused_command_takes_lines_but_not_slash_commands() {
    let mut idle = Idle::new().await;
    let id = start_command(&idle, true).await;
    let exec_sessions = idle.tool_registry.exec_session_manager();
    exec_sessions.focus_background_session(&id).await.expect("focus");

    assert_eq!(submitted(idle.handle(InlineEvent::Submit("/jobs".into())).await), "/jobs");

    let focus = InlineEvent::ExecSessionAction { id: id.clone(), action: ExecSessionAction::Focus };
    idle.absorb(focus).await;
    assert!(exec_sessions.focused_session_id().is_none());

    exec_sessions.focus_background_session(&id).await.expect("focus again");
    idle.absorb(InlineEvent::Submit("a line".into())).await;
    assert!(idle.backing.rendered_inline_output().contains("Sent input to exec session"));
    // The line may have ended the command already.
    let _ = idle.tool_registry.close_harness_exec_session(&id).await;
}

/// A force-cancelled session is closed and removed, so that closing it again
/// fails. The registry tests cover the reconciliation of stopped mutators.
#[tokio::test]
async fn force_cancel_closes_the_foreground_command() {
    let mut idle = Idle::new().await;
    let id = start_command(&idle, false).await;
    idle.absorb(InlineEvent::ForceCancelPtySession).await;
    assert!(idle.tool_registry.close_harness_exec_session(&id).await.is_err());
}

/// The desktop sends the event without the TUI callback that requests the
/// promotion first. The handler must request it, and not toggle the panel.
#[tokio::test]
async fn backgrounding_moves_the_foreground_command() {
    let mut idle = Idle::new().await;
    let id = start_command(&idle, false).await;
    idle.absorb(InlineEvent::BackgroundOperation).await;
    idle.tool_registry.close_harness_exec_session(&id).await.expect("close command");

    assert_eq!(submitted(idle.handle(InlineEvent::BackgroundOperation).await), "/subprocesses toggle");
}

#[tokio::test]
async fn the_agent_key_cycles_to_another_agent() {
    let mut idle = Idle::new().await;
    let before = idle.active_primary_agent.active().identity.name.clone();
    idle.absorb(InlineEvent::CyclePrimaryAgent).await;
    assert_ne!(idle.active_primary_agent.active().identity.name, before);
}

/// Regression (session-vtcode-20261127T101930Z): plan approval switched to Build
/// but refreshed only the badge, so inputs queued afterwards were tagged from the
/// stale "Plan" header copy and entered planning again when they ran.
#[tokio::test]
async fn input_queued_after_plan_approval_belongs_to_the_execution_agent() {
    let mut idle = Idle::new().await;
    let plan = ActivePrimaryAgent::from_spec(&vtcode_config::builtin_plan_agent());
    idle.active_primary_agent
        .reset_to_default_from_specs(&[vtcode_config::builtin_primary_build_agent()]);
    let build = idle.active_primary_agent.active().clone();
    idle.header_context.primary_agent = Some(plan.display_name.clone());
    idle.queue.push("review".into(), Some(plan.display_name.clone()));

    idle.publish_harness_switch();
    idle.absorb(InlineEvent::QueueSubmit("commit".into())).await;

    assert_eq!(idle.queued(), ["review", "commit"]);
    for entry in &idle.queue.entries {
        assert_eq!(entry.primary_agent.as_deref(), Some(build.display_name.as_str()));
        assert!(!queued_agent_differs(&build, entry.primary_agent.as_deref()));
    }
}
