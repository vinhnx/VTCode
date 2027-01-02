use super::*;
use vtcode_core::exec::events::{ItemCompletedEvent, ItemUpdatedEvent, ThreadEvent, VersionedThreadEvent};

pub(super) fn run_on_desktop_test_thread(test: impl FnOnce() + Send + 'static) {
    // Runtime::block_on polls on this thread, not on a Tokio worker.
    std::thread::Builder::new()
        .name("desktop-output-test".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(test)
        .expect("start desktop test thread")
        .join()
        .expect("desktop test thread");
}

pub(super) async fn emit(context: &ServiceContext, session: &str, generation: uuid::Uuid, events: Vec<ThreadEvent>) {
    let (commands, command_receiver) = mpsc::channel(1);
    let (sender, receiver) = protocol::live_event_channel(events.len().max(1));
    let pump = spawn_session_pump(
        session.into(),
        command_receiver,
        receiver,
        context.state.clone(),
        context.notifications.clone(),
        context.turn_finished.clone(),
        Some(generation),
    );
    for event in events {
        sender.publish(VersionedThreadEvent::new(event)).unwrap();
    }
    drop(commands);
    drop(sender);
    timeout(Duration::from_secs(2), pump).await.unwrap().unwrap();
}

pub(super) fn completed(id: &str, path: Option<&str>) -> ThreadEvent {
    ThreadEvent::ItemCompleted(ItemCompletedEvent { item: tool_output_item(id, path, "preview") })
}

pub(super) async fn read(context: &ServiceContext, session: &str, item: &str, offset: u64) -> Result<Value> {
    let (page, _) = handle_request(
        context,
        &Request {
            jsonrpc: "2.0".into(),
            id: RequestId::String("read".into()),
            method: protocol::method::SESSION_OUTPUT_READ.into(),
            params: json!({ "sessionId": session, "requestId": "request", "itemId": item, "offset": offset }),
        },
    )
    .await?;
    Ok(page)
}

#[test]
fn live_output_read_pages_only_current_completed_events() {
    run_on_desktop_test_thread(|| {
        block_on_with_desktop_stack(async {
            let dir = tempfile::tempdir().unwrap();
            let workspace = vtcode_commons::canonicalize(dir.path()).unwrap();
            let spool_path = ".vtcode/context/tool_outputs/live.txt";
            let file = workspace.join(spool_path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let text = format!("{}界end", "a".repeat(protocol::MAX_SESSION_OUTPUT_PAGE_BYTES - 1));
            std::fs::write(&file, &text).unwrap();
            let (context, _notifications) = test_service_context(test_startup_context(&workspace), workspace);
            let generation = uuid::Uuid::new_v4();
            {
                let mut state = context.state.lock().await;
                state.initialized = true;
                state.session_id = Some("current".into());
                state.runtime_generation = Some(generation);
            }
            emit(
                &context,
                "current",
                generation,
                vec![
                    ThreadEvent::ItemUpdated(ItemUpdatedEvent {
                        item: tool_output_item("updated", Some(spool_path), "preview"),
                    }),
                    completed("live", Some(spool_path)),
                ],
            )
            .await;
            let first = read(&context, "current", "live", 0).await.unwrap();
            let next = (protocol::MAX_SESSION_OUTPUT_PAGE_BYTES - 1) as u64;
            assert_eq!(
                first,
                json!({
                    "sessionId": "current", "requestId": "request", "itemId": "live",
                    "offset": 0, "nextOffset": next, "totalBytes": text.len(),
                    "text": "a".repeat(next as usize), "hasMore": true
                })
            );
            assert_eq!(
                read(&context, "current", "live", next).await.unwrap(),
                json!({
                    "sessionId": "current", "requestId": "request", "itemId": "live",
                    "offset": next, "nextOffset": text.len(), "totalBytes": text.len(),
                    "text": "界end", "hasMore": false
                })
            );
            assert!(read(&context, "current", "updated", 0).await.is_err());
            assert!(read(&context, "other", "live", 0).await.is_err());
            assert!(read(&context, "current", "live", text.len() as u64 + 1).await.is_err());

            emit(
                &context,
                "other",
                generation,
                vec![completed("wrong-session", Some(spool_path)), completed("live", None)],
            )
            .await;
            emit(
                &context,
                "current",
                uuid::Uuid::new_v4(),
                vec![completed("stale", Some(spool_path)), completed("live", None)],
            )
            .await;
            assert!(read(&context, "current", "wrong-session", 0).await.is_err());
            assert!(read(&context, "current", "stale", 0).await.is_err());
            assert_eq!(read(&context, "current", "live", next).await.unwrap()["text"], "界end");
            emit(&context, "current", generation, vec![completed("live", None)]).await;
            assert!(read(&context, "current", "live", 0).await.is_err());
            emit(&context, "current", generation, vec![completed("live", Some(spool_path))]).await;
            context.state.lock().await.runtime_generation = Some(uuid::Uuid::new_v4());
            assert!(read(&context, "current", "live", 0).await.is_err());
        });
    });
}

#[test]
fn live_output_read_rejects_unsafe_and_missing_spools_and_preserves_restored() {
    run_on_desktop_test_thread(|| {
        block_on_with_desktop_stack(async {
            let dir = tempfile::tempdir().unwrap();
            let workspace = vtcode_commons::canonicalize(dir.path()).unwrap();
            let outside = tempfile::tempdir().unwrap();
            let outside_file = outside.path().join("secret.txt");
            std::fs::write(&outside_file, "secret").unwrap();
            let spool_dir = workspace.join(".vtcode/context/tool_outputs");
            std::fs::create_dir_all(&spool_dir).unwrap();
            std::os::unix::fs::symlink(&outside_file, spool_dir.join("link.txt")).unwrap();
            std::fs::write(spool_dir.join("restored.txt"), "restored").unwrap();
            let (context, _notifications) = test_service_context(test_startup_context(&workspace), workspace);
            let generation = uuid::Uuid::new_v4();
            {
                let mut state = context.state.lock().await;
                state.initialized = true;
                state.session_id = Some("current".into());
                state.runtime_generation = Some(generation);
                state
                    .restored_output_spools
                    .insert("restored".into(), ".vtcode/context/tool_outputs/restored.txt".into());
            }

            emit(
                &context,
                "current",
                generation,
                vec![
                    completed("missing", Some(".vtcode/context/tool_outputs/missing.txt")),
                    completed("link", Some(".vtcode/context/tool_outputs/link.txt")),
                    completed("escape", Some(".vtcode/context/tool_outputs/../../../secret.txt")),
                    completed("outside", outside_file.to_str()),
                    completed("no-spool", None),
                ],
            )
            .await;
            for id in ["missing", "link", "escape", "outside", "no-spool"] {
                assert!(read(&context, "current", id, 0).await.is_err(), "{id}");
            }
            assert_eq!(
                read(&context, "current", "restored", 0).await.unwrap(),
                json!({
                    "sessionId": "current", "requestId": "request", "itemId": "restored",
                    "offset": 0, "nextOffset": 8, "totalBytes": 8, "text": "restored", "hasMore": false
                })
            );
            let request = Request {
                jsonrpc: "2.0".into(),
                id: RequestId::String("read".into()),
                method: protocol::method::SESSION_OUTPUT_READ.into(),
                params: json!({
                    "sessionId": "current", "requestId": "request", "itemId": "restored", "offset": 0,
                    "spoolPath": outside_file.to_str().unwrap()
                }),
            };
            if let Ok((page, _)) = handle_request(&context, &request).await {
                assert_eq!(page["text"], "restored");
            }
        });
    });
}

#[test]
fn installing_another_session_discards_live_output_references() {
    run_on_desktop_test_thread(|| {
        block_on_with_desktop_stack(async {
            let dir = tempfile::tempdir().unwrap();
            let workspace = vtcode_commons::canonicalize(dir.path()).unwrap();
            let path = ".vtcode/context/tool_outputs/live.txt";
            let file = workspace.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "old session").unwrap();
            let (context, _notifications) = test_service_context(test_startup_context(&workspace), workspace);
            let generation = uuid::Uuid::new_v4();
            {
                let mut state = context.state.lock().await;
                state.initialized = true;
                state.session_id = Some("old".into());
                state.runtime_generation = Some(generation);
            }
            emit(&context, "old", generation, vec![completed("output", Some(path))]).await;
            let (input, _input_receiver) = mpsc::unbounded_channel();
            let (_exit_sender, exit) = oneshot::channel();
            let runtime_task = tokio::spawn(std::future::pending::<()>());
            let (_commands, command_receiver) = mpsc::channel(1);
            let (_events, event_receiver) = protocol::live_event_channel(1);
            install_session_runtime(
                &context,
                RuntimeSession {
                    session_id: "new".into(),
                    input,
                    stop: stop_requests::new_stop_handle_slot(),
                    exit,
                    abort: runtime_task.abort_handle(),
                    command_forwarder: std::thread::spawn(|| {}),
                },
                command_receiver,
                event_receiver,
            )
            .await;
            assert!(context.state.lock().await.live_output_spools.is_empty());
            assert!(read(&context, "new", "output", 0).await.is_err());
            emit(&context, "old", generation, vec![completed("output", Some(path))]).await;
            assert!(read(&context, "new", "output", 0).await.is_err());
            runtime_task.abort();
        });
    });
}
