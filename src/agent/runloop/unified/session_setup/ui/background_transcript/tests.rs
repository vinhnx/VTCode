use super::child::{MAX_VIEWER_MESSAGES, Streaming, ToolResult, streaming_text};
use super::*;
use vtcode_commons::ui_protocol::InlineTranscriptLine;
use vtcode_core::llm::provider as uni;
use vtcode_core::subagents::{SubagentControllerConfig, SubagentStatus};
use vtcode_core::tools::registry::{PtySessionManager, ToolRegistry};
use vtcode_core::{
    AgentMessageItem, ItemCompletedEvent, ItemStartedEvent, ItemUpdatedEvent, ReasoningItem, ThreadEvent, ThreadItem,
    ThreadItemDetails,
};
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

fn child(status: SubagentStatus, messages: Vec<uni::Message>) -> ChildView {
    ChildView {
        status,
        messages,
        streaming: Vec::new(),
        error: None,
    }
}

fn call(id: &str, command: &str) -> uni::ToolCall {
    let arguments = serde_json::json!({ "cmd": command }).to_string();
    uni::ToolCall::function(id.to_string(), "exec_command".to_string(), arguments)
}

fn calls(text: &str, calls: Vec<uni::ToolCall>) -> uni::Message {
    let mut message = uni::Message::assistant(text.to_string());
    message.tool_calls = Some(calls);
    message
}

/// The rows of a view. Nothing may reach the main transcript on the way.
fn rendered(view: &View) -> Vec<String> {
    let (mut renderer, mut main_transcript) = capture_renderer();
    let lines = renderer
        .capture_transcript(|renderer| view.render(renderer, std::path::Path::new("/work")))
        .unwrap();
    assert!(main_transcript.try_recv().is_err(), "rendering never appends to the main transcript");
    row_texts(&lines)
}

fn rendered_child(child: ChildView) -> Vec<String> {
    rendered(&View::Child(Box::new(child)))
}

fn position(rows: &[String], text: &str) -> usize {
    rows.iter()
        .position(|row| row.contains(text))
        .unwrap_or_else(|| panic!("{text:?} is missing: {rows:#?}"))
}

#[test]
fn a_child_shows_its_task_and_each_call_above_its_own_output() {
    let rows = rendered_child(child(
        SubagentStatus::Running,
        vec![
            uni::Message::user("find the package name".to_string()),
            calls("Reading two files.", vec![call("c1", "cat Cargo.toml"), call("c2", "cat README.md")]),
            // Results may arrive in another order than their calls.
            uni::Message::tool_response("c2".to_string(), r#"{"output":"readme text","exit_code":0}"#.to_string()),
            uni::Message::tool_response("c1".to_string(), r#"{"output":"name = vtcode","exit_code":0}"#.to_string()),
        ],
    ));

    let order = [
        "find the package name",
        "Reading two files.",
        "cat Cargo.toml",
        "name = vtcode",
        "cat README.md",
        "readme text",
    ]
    .map(|text| position(&rows, text));
    assert!(order.is_sorted(), "{order:?} in {rows:#?}");
    for raw in ["tool_call_id", "exit_code", "c1"] {
        assert!(!rows.iter().any(|row| row.contains(raw)), "{raw} is not for readers: {rows:#?}");
    }
}

#[test]
fn a_call_without_a_result_is_running_until_the_child_ends() {
    for (status, expected) in [
        (SubagentStatus::Running, "running…"),
        (SubagentStatus::Failed, "stopped before it finished"),
    ] {
        let rows = rendered_child(child(status, vec![calls("", vec![call("c1", "sleep 9")])]));
        assert_eq!(position(&rows, expected), position(&rows, "sleep 9") + 1, "{rows:#?}");
    }
}

#[test]
fn a_failed_child_ends_with_its_whole_error() {
    let reason = format!("Invalid 'prompt_cache_key': {}string too long", "x".repeat(300));
    let mut failed = child(SubagentStatus::Failed, vec![uni::Message::user("review".to_string())]);
    failed.error = Some(reason.clone());
    let rows = rendered_child(failed);
    assert_eq!(position(&rows, &reason), rows.len() - 1, "{rows:#?}");
}

#[test]
fn a_child_that_has_not_started_says_so() {
    assert!(position(&rendered_child(child(SubagentStatus::Queued, Vec::new())), "Starting…") == 0);
}

#[test]
fn long_output_keeps_its_start_and_its_end() {
    let output = (0..40).map(|index| format!("line-{index}.")).collect::<Vec<_>>().join("\n");
    let rows = rendered_child(child(
        SubagentStatus::Running,
        vec![
            calls("", vec![call("c1", "seq")]),
            uni::Message::tool_response("c1".to_string(), output),
        ],
    ));
    for shown in ["line-0.", "line-39."] {
        position(&rows, shown);
    }
    assert!(!rows.iter().any(|row| row.contains("line-20.")), "{rows:#?}");
    assert!(rows.iter().any(|row| row.contains("29")), "the gap says how many lines it hides: {rows:#?}");
}

#[test]
fn long_histories_render_only_the_newest_messages() {
    let history = (0..MAX_VIEWER_MESSAGES + 3)
        .map(|index| uni::Message::user(format!("message {index}.")))
        .collect::<Vec<_>>();
    let rows = rendered_child(child(SubagentStatus::Running, history));
    position(&rows, "3 earlier messages are not shown.");
    position(&rows, "message 3.");
    position(&rows, &format!("message {}.", MAX_VIEWER_MESSAGES + 2));
    assert!(!rows.iter().any(|row| row.contains("message 2.")));
}

#[test]
fn tool_results_read_as_text() {
    let secret = format!("sk-{}", "x".repeat(32));
    for (content, text, failed) in [
        ("plain \u{1b}[31mred\u{1b}[0m", "plain red", false),
        (r#"{"output":"ok","exit_code":0}"#, "ok", false),
        (r#"{"output":"","exit_code":0}"#, "", false),
        (r#"{"output":"boom","exit_code":2}"#, "boom\nExit code: 2", true),
        (r#"{"error":"denied"}"#, "Error: denied", true),
        (r#"{"error":{"message":"no file"}}"#, "Error: no file", true),
        (r#"{"matches":3}"#, "{\n  \"matches\": 3\n}", false),
        ("10%\r55%\r100%\ndone", "100%\ndone", false),
    ] {
        assert_eq!(ToolResult::parse(content), ToolResult { text: text.to_string(), failed }, "{content}");
    }
    assert!(!ToolResult::parse(&format!("key {secret}")).text.contains(secret.as_str()));
}

fn item(id: &str, details: ThreadItemDetails) -> ThreadItem {
    ThreadItem { context: None, id: id.to_string(), details }
}

fn reply(id: &str, text: &str) -> ThreadItem {
    item(id, ThreadItemDetails::AgentMessage(AgentMessageItem { text: text.to_string() }))
}

#[test]
fn only_unfinished_text_streams() {
    let thinking = item(
        "r1",
        ThreadItemDetails::Reasoning(Box::new(ReasoningItem {
            diagnostic: None,
            text: "Weighing options".to_string(),
            stage: None,
        })),
    );
    let events = vec![
        ThreadEvent::ItemStarted(ItemStartedEvent { item: reply("m1", "Old") }),
        ThreadEvent::ItemCompleted(ItemCompletedEvent { item: reply("m1", "Old reply") }),
        ThreadEvent::ItemStarted(ItemStartedEvent { item: thinking }),
        ThreadEvent::ItemStarted(ItemStartedEvent { item: reply("m2", "Now") }),
        ThreadEvent::ItemUpdated(ItemUpdatedEvent { item: reply("m2", "Now writing") }),
    ];
    let streaming = streaming_text(&events);
    assert_eq!(
        streaming,
        [
            Streaming::Reasoning("Weighing options".to_string()),
            Streaming::Reply("Now writing".to_string())
        ]
    );

    let mut view = child(SubagentStatus::Running, vec![uni::Message::user("start".to_string())]);
    view.streaming = streaming;
    let rows = rendered_child(view);
    assert!(position(&rows, "start") < position(&rows, "Now writing"), "{rows:#?}");
}

#[test]
fn fingerprints_change_only_with_what_is_shown() {
    let history = vec![uni::Message::user("start".to_string())];
    let of = |child: ChildView| View::Child(Box::new(child)).fingerprint();
    let base = of(child(SubagentStatus::Running, history.clone()));
    assert_eq!(base, of(child(SubagentStatus::Running, history.clone())));
    assert_ne!(base, of(child(SubagentStatus::Completed, history.clone())));

    let mut grown = history.clone();
    grown.push(uni::Message::assistant("done".to_string()));
    assert_ne!(base, of(child(SubagentStatus::Running, grown)));

    let mut streaming = child(SubagentStatus::Running, history);
    streaming.streaming = vec![Streaming::Reply("wri".to_string())];
    let partial = of(streaming);
    assert_ne!(base, partial);
}

async fn test_sources(workspace: &std::path::Path) -> BackgroundSources {
    let vt_cfg = VTCodeConfig::default();
    let pty_sessions = PtySessionManager::new(workspace.to_path_buf(), vt_cfg.pty.clone());
    let exec_sessions = ExecSessionManager::new(workspace.to_path_buf(), pty_sessions.clone());
    let controller = Arc::new(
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
            exec_sessions: exec_sessions.clone(),
            pty_manager: pty_sessions.manager().clone(),
            managed_background_runtime: false,
        })
        .await
        .unwrap(),
    );
    BackgroundSources {
        controller: Some(controller),
        exec_sessions,
        workspace: workspace.to_path_buf(),
    }
}

/// Expected deliveries get a generous deadline so a loaded test host never
/// fails them; absence checks use a short quiet window, which can only pass
/// falsely under load, never fail falsely.
const DELIVERY_DEADLINE: Duration = Duration::from_secs(5);
const QUIET_WINDOW: Duration = Duration::from_millis(60);

async fn next_transcript(
    commands: &mut tokio::sync::mpsc::UnboundedReceiver<InlineCommand>,
    within: Duration,
) -> Option<(BackgroundTarget, Vec<String>)> {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        match tokio::time::timeout_at(deadline, commands.recv()).await {
            Ok(Some(InlineCommand::SetBackgroundTranscript { target, lines })) => {
                return Some((target, row_texts(&lines)));
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return None,
        }
    }
}

#[tokio::test]
async fn a_watch_request_is_served_at_once_and_unchanged_rows_are_not_resent() {
    let workspace = tempfile::TempDir::new().unwrap();
    let sources = test_sources(workspace.path()).await;
    let (sender, mut commands) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let (watch_sender, watch) = background_watch_channel();
    let tick = Duration::from_millis(20);
    let task = tokio::spawn(follow(watch, sources, handle.clone(), viewer_renderer(&handle, None), tick));

    let missing = BackgroundTarget {
        kind: LocalAgentKind::Delegated,
        id: "agent-missing".to_string(),
    };
    watch_sender.send_replace(Some(missing.clone()));
    let (target, texts) = next_transcript(&mut commands, DELIVERY_DEADLINE)
        .await
        .expect("the request is served immediately");
    assert_eq!(target, missing);
    assert!(texts.iter().any(|text| text.contains("Nothing to show")), "{texts:?}");

    tokio::time::sleep(tick * 5).await;
    assert!(next_transcript(&mut commands, QUIET_WINDOW).await.is_none(), "an unchanged row is not re-rendered");

    // Reopening the same row renders again: the UI rebuilt an empty viewer.
    watch_sender.send_replace(Some(missing.clone()));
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

#[cfg(unix)]
#[tokio::test]
async fn a_command_streams_its_output_while_it_runs() {
    let workspace = tempfile::TempDir::new().unwrap();
    let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    let response = registry
        .execute_harness_command_session(serde_json::json!({
            "action": "run",
            "command": "echo first; while [ ! -e go ]; do sleep 0.02; done; echo second",
            "tty": false,
            "background": true,
            "yield_time_ms": 250,
        }))
        .await
        .unwrap();
    let id = response["session_id"].as_str().expect("the command still runs").to_string();
    let sources = BackgroundSources {
        controller: None,
        exec_sessions: registry.exec_session_manager(),
        workspace: workspace.path().to_path_buf(),
    };

    let (sender, mut commands) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let (watch_sender, watch) = background_watch_channel();
    let renderer = viewer_renderer(&handle, None);
    let task = tokio::spawn(follow(watch, sources, handle, renderer, Duration::from_millis(20)));
    watch_sender.send_replace(Some(BackgroundTarget { kind: LocalAgentKind::ExecSession, id: id.clone() }));

    let mut rows = Vec::new();
    while !rows.iter().any(|row: &String| row == "first") {
        rows = next_transcript(&mut commands, DELIVERY_DEADLINE).await.expect("first output").1;
    }
    assert!(rows[0].starts_with("$ "), "the command comes first: {rows:#?}");
    assert!(rows[1].contains("cwd ") && rows[1].contains("pid "), "{rows:#?}");
    assert!(!rows.iter().any(|row| row == "second"), "{rows:#?}");

    std::fs::write(workspace.path().join("go"), "").unwrap();
    while !rows.iter().any(|row| row == "second") {
        rows = next_transcript(&mut commands, DELIVERY_DEADLINE).await.expect("later output").1;
    }
    let at = |text: &str| rows.iter().position(|row| row == text);
    assert!(at("first") < at("second"), "{rows:#?}");

    drop(watch_sender);
    task.await.unwrap();
    registry.close_harness_exec_session(&id).await.unwrap();
}

#[test]
fn a_row_that_cannot_be_read_now_is_read_again() {
    let live = Duration::from_millis(20);
    let of = |status| View::Child(Box::new(child(status, Vec::new()))).pause(live);
    assert_eq!(of(SubagentStatus::Running), live);
    assert_eq!(of(SubagentStatus::Completed), REST_INTERVAL);
    assert_eq!(View::Unavailable("state file is busy".to_string()).pause(live), REST_INTERVAL);
}
