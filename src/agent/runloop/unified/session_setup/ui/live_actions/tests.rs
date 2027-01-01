use std::time::Duration;

use tokio::sync::mpsc::unbounded_channel;
use vtcode_core::config::ToolDisplayMode;
use vtcode_core::config::types::ReasoningEffortLevel;
use vtcode_ui::tui::app::InlineCommand;

use super::*;
use crate::agent::runloop::unified::session_settings::shared_settings_snapshot;

fn context() -> (LiveActionContext, UnboundedReceiver<InlineCommand>) {
    let (sender, commands) = unbounded_channel();
    let context = LiveActionContext {
        handle: InlineHandle::new_for_tests(sender),
        state: Arc::new(CtrlCState::new()),
        handles: None,
        settings: shared_settings_snapshot("p", "m", ReasoningEffortLevel::Medium, None),
        workspace: std::env::temp_dir(),
        display_mode: SharedToolDisplayMode::default(),
    };
    (context, commands)
}

/// Text of the next row, which must be one that a live block cannot replace.
async fn next_row(commands: &mut UnboundedReceiver<InlineCommand>) -> String {
    let next = async {
        while let Some(command) = commands.recv().await {
            if let InlineCommand::AppendAside { lines } = command {
                return lines
                    .iter()
                    .flat_map(|line| line.segments.iter().map(|segment| segment.text.as_str()))
                    .collect();
            }
        }
        panic!("the lane closed without printing a row");
    };
    tokio::time::timeout(Duration::from_secs(5), next)
        .await
        .expect("a row within the timeout")
}

#[tokio::test]
async fn the_display_mode_switches_for_every_renderer_at_once() {
    let (context, mut commands) = context();
    let mut turn_renderer = AnsiRenderer::with_inline_ui(context.handle.clone(), Default::default());
    turn_renderer.share_tool_display_mode(context.display_mode.clone());
    turn_renderer.set_tool_display_mode(ToolDisplayMode::Compact);
    let (actions, receiver) = unbounded_channel();
    let lane = tokio::spawn(run(receiver, context));
    actions.send(LiveAction::ToggleToolDisplayMode).expect("lane open");
    assert!(next_row(&mut commands).await.contains("Tool summaries: expanded"));
    assert!(!turn_renderer.is_compact_display());
    drop(actions);
    lane.await.expect("the lane stops with its senders");
}

#[tokio::test]
async fn a_slow_action_does_not_hold_up_the_next_click() {
    let (context, mut commands) = context();
    let _open_editor = crate::agent::runloop::unified::external_editor::occupy_terminal().await;
    let (actions, receiver) = unbounded_channel();
    let _lane = tokio::spawn(run(receiver, context));
    actions.send(LiveAction::ScrollToolOutput("out".into())).expect("lane open");
    actions.send(LiveAction::Notice("still awake")).expect("lane open");
    assert!(next_row(&mut commands).await.contains("still awake"));
}

#[tokio::test]
async fn an_action_before_the_runtime_is_ready_says_so() {
    let (context, mut commands) = context();
    let (actions, receiver) = unbounded_channel();
    let _lane = tokio::spawn(run(receiver, context));
    actions.send(LiveAction::Slash(LiveSlashCommand::Jobs)).expect("lane open");
    assert!(next_row(&mut commands).await.contains("still starting"));
}
