use super::*;
use serial_test::serial;
use vtcode_core::llm::provider::Message;
use vtcode_core::utils::session_archive::{SessionArchiveMetadata, SessionMessage, SessionSnapshot};
use vtcode_ui::tui::app::{LocalAgentEntry, LocalAgentKind, LocalAgentStatus};

async fn seed_child(sessions: &Path, session_id: &str, parent: Option<&str>, workspace: &Path, texts: &[&str]) {
    let mut metadata =
        SessionArchiveMetadata::new("workspace", workspace.to_string_lossy(), "model", "provider", "theme", "medium");
    if let Some(parent) = parent {
        metadata = metadata.with_parent_session_id(parent);
    }
    let messages = texts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let message = if index % 2 == 0 {
                Message::user((*text).into())
            } else {
                Message::assistant((*text).into())
            };
            SessionMessage::from(&message)
        })
        .collect::<Vec<_>>();
    let snapshot = SessionSnapshot {
        metadata,
        started_at: chrono::Utc::now(),
        ended_at: chrono::Utc::now(),
        total_messages: messages.len(),
        distinct_tools: Vec::new(),
        transcript: Vec::new(),
        messages,
        progress: None,
        error_logs: Vec::new(),
    };
    vtcode_commons::fs::write_private_json_file(&sessions.join(format!("{session_id}.json")), &snapshot)
        .await
        .expect("seed child archive");
}

fn history_request(child: &str, before_index: Option<usize>) -> Request {
    Request {
        jsonrpc: "2.0".into(),
        id: RequestId::String("history".into()),
        method: protocol::method::SUBAGENT_HISTORY.into(),
        params: serde_json::to_value(protocol::SubagentHistoryParams {
            session_id: "parent".into(),
            child_session_id: child.into(),
            request_id: "r1".into(),
            before_index,
            limit: 2,
        })
        .unwrap(),
    }
}

#[tokio::test]
#[serial]
async fn subagent_history_pages_a_child_of_the_selected_session_only() {
    let sessions = IsolatedSessionStore::new();
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = vtcode_commons::paths::canonicalize(directory.path()).expect("canonical workspace");
    let other = tempfile::tempdir().expect("other workspace");
    let other = vtcode_commons::paths::canonicalize(other.path()).expect("canonical other");
    seed_child(sessions.path(), "child", Some("parent"), &workspace, &["task", "working", "hold builds", "ok"]).await;
    seed_child(sessions.path(), "stranger", Some("someone-else"), &workspace, &["x"]).await;
    seed_child(sessions.path(), "orphan", None, &workspace, &["x"]).await;
    seed_child(sessions.path(), "elsewhere", Some("parent"), &other, &["x"]).await;
    let (context, _) = test_service_context(test_startup_context(&workspace), workspace.clone());
    {
        let mut state = context.state.lock().await;
        state.initialized = true;
        state.session_id = Some("parent".into());
    }

    let (newest, _) = handle_request(&context, &history_request("child", None))
        .await
        .expect("child page");
    let newest: protocol::SessionHistoryPage = serde_json::from_value(newest).unwrap();
    assert_eq!(newest.session_id, "child");
    assert_eq!(newest.request_id, "r1");
    assert_eq!((newest.start_index, newest.has_earlier), (2, true));
    let texts = newest
        .messages
        .iter()
        .map(|message| (message.role.as_str(), message.text.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(texts, [("user", "hold builds"), ("assistant", "ok")], "parent messages render as user turns");

    let (earlier, _) = handle_request(&context, &history_request("child", Some(2)))
        .await
        .expect("earlier page");
    let earlier: protocol::SessionHistoryPage = serde_json::from_value(earlier).unwrap();
    assert_eq!((earlier.start_index, earlier.has_earlier), (0, false));

    for (child, reason) in [
        ("stranger", "not a subagent"),
        ("orphan", "not a subagent"),
        ("elsewhere", "different workspace"),
        ("missing", "not available"),
    ] {
        let error = handle_request(&context, &history_request(child, None))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(reason), "{child}: {error}");
    }
    let error = handle_request(&context, &history_request("child", Some(99)))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("out of range"), "{error}");

    context.state.lock().await.session_id = Some("another".into());
    let error = handle_request(&context, &history_request("child", None))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("not selected"), "{error}");
}

fn local_agent(status: LocalAgentStatus, preview: &str) -> LocalAgentEntry {
    LocalAgentEntry {
        id: "agent-1".into(),
        display_label: "Server".into(),
        agent_name: "worker".into(),
        color: None,
        kind: LocalAgentKind::Delegated,
        program_status: vtcode_commons::program_status::ProgramState::Working,
        updated_at: 7,
        started_at: Some(3),
        status,
        summary: Some("Implementing spool paging".into()),
        preview: preview.into(),
        transcript_path: None,
        session_id: Some("child".into()),
    }
}

#[test]
fn a_command_is_titled_by_its_script_and_an_agent_by_its_own_label() {
    let title = |kind: LocalAgentKind, label: &str| {
        let entry = LocalAgentEntry {
            kind,
            display_label: label.into(),
            ..local_agent(LocalAgentStatus::Running, "")
        };
        crate::cli::desktop_server::subagents::subagents_changed("parent", &[entry]).entries[0]
            .display_label
            .clone()
    };
    for (label, expected) in [
        ("/bin/zsh -c make test", "make test"),
        ("bash -lc cd src && ls -la", "cd src && ls -la"),
        ("cargo check --locked", "cargo check --locked"),
        ("grep -c make test", "grep -c make test"),
        ("/bin/zsh", "/bin/zsh"),
        ("bash -c", "bash -c"),
    ] {
        assert_eq!(title(LocalAgentKind::ExecSession, label), expected);
    }
    assert_eq!(title(LocalAgentKind::Delegated, "bash -c explained"), "bash -c explained");
}

#[tokio::test]
async fn session_pump_forwards_local_agents_once_per_change() {
    let state = std::sync::Arc::new(Mutex::new(ServerState {
        session_id: Some("parent".into()),
        ..Default::default()
    }));
    let (commands, command_receiver) = mpsc::channel(8);
    let (event_sender, event_receiver) = protocol::live_event_channel(1);
    let (notifications, mut received) = mpsc::channel(16);
    let _pump = spawn_session_pump(
        "parent".into(),
        command_receiver,
        event_receiver,
        state,
        notifications,
        std::sync::Arc::new(Notify::new()),
        None,
    );
    let running = local_agent(LocalAgentStatus::Running, "cargo check");
    for entries in [
        vec![running.clone()],
        vec![running],
        vec![local_agent(LocalAgentStatus::Exited { code: Some(2) }, "done")],
    ] {
        commands.send(InlineCommand::SetLocalAgents { entries }).await.unwrap();
    }
    drop(commands);
    drop(event_sender);

    let mut published = Vec::new();
    while let Some(event) = timeout(Duration::from_secs(1), received.recv()).await.unwrap() {
        if event.method() == protocol::method::SUBAGENTS_CHANGED {
            published.push(serde_json::from_value::<protocol::SubagentsChanged>(event.params()).unwrap());
        }
    }
    assert_eq!(published.len(), 2, "the unchanged refresh is not republished");
    let first = &published[0].entries[0];
    assert_eq!(first.session_id.as_deref(), Some("child"));
    assert_eq!((first.started_at_ms, first.updated_at_ms), (Some(3), 7));
    assert_eq!((first.state, first.preview.as_str()), (protocol::SubagentRunState::Running, "cargo check"));
    let last = &published[1].entries[0];
    assert_eq!((last.state, last.exit_code), (protocol::SubagentRunState::Exited, Some(2)));
}

#[test]
fn child_tool_results_render_as_call_headlines() {
    use vtcode_core::llm::provider::ToolCall;
    let workspace = Path::new("/work");
    let archived = [
        Message::user("find the package name".into()),
        Message::assistant_with_tools(
            String::new(),
            vec![ToolCall::function(
                "call-read".into(),
                "read_file".into(),
                r#"{"path":"/work/crates/app/Cargo.toml"}"#.into(),
            )],
        ),
        Message::tool_response("call-read".into(), "[package]\nname = \"vtcode\"".into()),
        Message::tool_response("call-unknown".into(), "orphan raw output".into()),
        Message::assistant("The package is vtcode.".into()),
    ]
    .iter()
    .map(SessionMessage::from)
    .collect::<Vec<_>>();
    let mut page = restored_history_page(&archived, None, archived.len());

    crate::cli::desktop_server::subagents::headline_tool_results(&archived, &mut page.messages, workspace);

    let rows = page
        .messages
        .iter()
        .map(|message| (message.role.as_str(), message.text.as_str()))
        .collect::<Vec<_>>();
    let read = rows[2].1;
    assert_eq!(rows[2].0, "tool");
    assert!(read.starts_with("Read") && read.contains("Cargo.toml"), "{read}");
    assert!(!read.contains("[package]"), "raw tool output never reaches the viewer: {read}");
    assert_eq!(rows[3], ("tool", ""), "a result without a recorded call is blanked");
    assert_eq!(rows[0], ("user", "find the package name"));
    assert_eq!(rows[4], ("assistant", "The package is vtcode."));
}

/// The viewer shows what the child was told and what it answered. The text the
/// harness adds around both has the user role in the archive, tagged or not.
#[test]
fn a_child_transcript_shows_its_prompts_without_the_harness_text() {
    let nudge = "Task tracker steps still open: #1 analyze (pending). Continue with the next one in this run.";
    let tagged = Message::user("Any future notice.".into())
        .with_metadata(vtcode_commons::message_metadata::MessageMetadata::harness_notice(0, 1));
    let archived = [
        Message::user("Fix the parser".into()),
        Message::user("Task: Subagent default\nDescription: find the package name\nand its version".into()),
        Message::user("You are the default VT Code execution subagent.".into()),
        Message::user("Check the lock file too".into()),
        Message::assistant("vtcode 1.0".into()),
        Message::user(nudge.into()),
        tagged,
        Message::user("Task: Subagent default\nDescription: look again".into()),
        Message::user("You are the default VT Code execution subagent.".into()),
        Message::assistant("Still vtcode.".into()),
    ]
    .iter()
    .map(SessionMessage::from)
    .collect::<Vec<_>>();
    let shown = |before: Option<usize>, limit: usize| {
        let mut page = restored_history_page(&archived, before, limit);
        crate::cli::desktop_server::subagents::hide_harness_prompts(&archived, &mut page.messages);
        page.messages
            .into_iter()
            .inspect(|message| assert_eq!(message.hidden, message.text.is_empty()))
            .filter(|message| !message.hidden)
            .map(|message| message.text)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        shown(None, archived.len()),
        [
            "Fix the parser",
            "find the package name\nand its version",
            "Check the lock file too",
            "vtcode 1.0",
            "look again",
            "Still vtcode.",
        ]
    );
    // The instructions stay hidden when their frame is on the page before.
    assert_eq!(shown(Some(5), 3), ["Check the lock file too", "vtcode 1.0"]);
}
