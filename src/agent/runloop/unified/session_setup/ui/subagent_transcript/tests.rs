use super::*;
use vtcode_core::subagents::SubagentControllerConfig;
use vtcode_core::tools::exec_session::ExecSessionManager;
use vtcode_core::tools::registry::PtySessionManager;
use vtcode_ui::tui::app::InlineCommand;

fn row_texts(lines: &[InlineTranscriptLine]) -> Vec<String> {
    lines
        .iter()
        .map(|line| line.segments.iter().map(|segment| segment.text.as_str()).collect())
        .collect()
}

fn capture_renderer() -> (AnsiRenderer, tokio::sync::mpsc::UnboundedReceiver<InlineCommand>) {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    (viewer_renderer(&InlineHandle::new_for_tests(sender), None), receiver)
}

#[test]
fn child_history_renders_like_the_main_transcript_without_touching_it() {
    let (mut renderer, mut main_transcript) = capture_renderer();
    let mut assistant = uni::Message::assistant("Found the package name.".to_string());
    assistant.tool_calls = Some(vec![uni::ToolCall::function(
        "call_1".to_string(),
        "read_file".to_string(),
        "{\"path\":\"Cargo.toml\"}".to_string(),
    )]);
    let history = vec![
        uni::Message::user("find the package name".to_string()),
        assistant,
        uni::Message::tool_response("call_1".to_string(), "name = \"vtcode\"".to_string()),
    ];

    let lines = render_child_transcript(&mut renderer, &history).unwrap();

    let texts = row_texts(&lines);
    assert!(texts.iter().any(|text| text.contains("find the package name")), "{texts:?}");
    assert!(texts.iter().any(|text| text.contains("Found the package name.")), "{texts:?}");
    assert!(texts.iter().any(|text| text.contains("read_file")), "tool calls keep their name: {texts:?}");
    assert!(main_transcript.try_recv().is_err(), "rendering never appends to the main transcript");
}

#[test]
fn long_histories_render_only_the_newest_messages() {
    let (mut renderer, _main) = capture_renderer();
    let history = (0..MAX_VIEWER_MESSAGES + 3)
        .map(|index| uni::Message::user(format!("message {index}")))
        .collect::<Vec<_>>();

    let texts = row_texts(&render_child_transcript(&mut renderer, &history).unwrap());

    assert!(texts.iter().any(|text| text.contains("3 earlier messages are not shown.")), "{texts:?}");
    assert!(!texts.iter().any(|text| text == "message 2"), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|text| text.contains(&format!("message {}", MAX_VIEWER_MESSAGES + 2)))
    );
}

#[test]
fn fingerprints_change_with_status_or_history_only() {
    let history = vec![uni::Message::user("start".to_string())];
    let base = HistoryFingerprint::of(SubagentStatus::Running, &history);
    assert_eq!(base, HistoryFingerprint::of(SubagentStatus::Running, &history.clone()));
    assert_ne!(base, HistoryFingerprint::of(SubagentStatus::Completed, &history));
    let mut grown = history.clone();
    grown.push(uni::Message::assistant("done".to_string()));
    assert_ne!(base, HistoryFingerprint::of(SubagentStatus::Running, &grown));
}

async fn test_controller(workspace: &std::path::Path) -> Arc<SubagentController> {
    let vt_cfg = VTCodeConfig::default();
    let pty_sessions = PtySessionManager::new(workspace.to_path_buf(), vt_cfg.pty.clone());
    let exec_sessions = ExecSessionManager::new(workspace.to_path_buf(), pty_sessions.clone());
    Arc::new(
        SubagentController::new(SubagentControllerConfig {
            workspace_root: workspace.to_path_buf(),
            parent_session_id: "parent".to_string(),
            parent_model: "test-model".to_string(),
            parent_provider: "openai".to_string(),
            parent_reasoning_effort: Default::default(),
            api_key: String::new(),
            vt_cfg,
            depth: 0,
            workspace_gated: false,
            exec_sessions,
            pty_manager: pty_sessions.manager().clone(),
            managed_background_runtime: false,
        })
        .await
        .unwrap(),
    )
}

/// Expected deliveries get a generous deadline so a loaded test host never
/// fails them; absence checks use a short quiet window, which can only pass
/// falsely under load, never fail falsely.
const DELIVERY_DEADLINE: Duration = Duration::from_secs(5);
const QUIET_WINDOW: Duration = Duration::from_millis(60);

async fn next_transcript(
    commands: &mut tokio::sync::mpsc::UnboundedReceiver<InlineCommand>,
    within: Duration,
) -> Option<(String, Vec<String>)> {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        match tokio::time::timeout_at(deadline, commands.recv()).await {
            Ok(Some(InlineCommand::SetSubagentTranscript { id, lines })) => return Some((id, row_texts(&lines))),
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return None,
        }
    }
}

#[tokio::test]
async fn a_watch_request_is_served_at_once_and_unchanged_children_are_not_resent() {
    let workspace = tempfile::TempDir::new().unwrap();
    let controller = test_controller(workspace.path()).await;
    let (sender, mut commands) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let (watch_sender, watch) = subagent_watch_channel();
    let tick = Duration::from_millis(20);
    let task = tokio::spawn(follow(watch, controller, handle.clone(), viewer_renderer(&handle, None), tick));

    watch_sender.send_replace(Some("agent-missing".to_string()));
    let (id, texts) = next_transcript(&mut commands, DELIVERY_DEADLINE)
        .await
        .expect("the request is served immediately");
    assert_eq!(id, "agent-missing");
    assert!(texts.iter().any(|text| text.contains("Transcript unavailable")), "{texts:?}");

    tokio::time::sleep(tick * 5).await;
    assert!(
        next_transcript(&mut commands, QUIET_WINDOW).await.is_none(),
        "an unchanged child is not re-rendered"
    );

    // Reopening the same child renders again: the UI rebuilt an empty viewer.
    watch_sender.send_replace(Some("agent-missing".to_string()));
    assert!(next_transcript(&mut commands, DELIVERY_DEADLINE).await.is_some());

    watch_sender.send_replace(None);
    tokio::time::sleep(tick * 5).await;
    assert!(next_transcript(&mut commands, QUIET_WINDOW).await.is_none(), "a closed viewer is not fed");

    drop(watch_sender);
    tokio::time::timeout(Duration::from_secs(1), task)
        .await
        .expect("the feeder stops with the session")
        .unwrap();
}
