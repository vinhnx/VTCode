//! Protocol-level regressions for the SDK 5.x v1 entry point.
//!
//! These tests drive the real handler stack over an in-process duplex
//! connection. They pin the handshake and the custom lifecycle methods, whose
//! JSON-RPC traits changed shape in `agent-client-protocol` 5.0
//! (`parse_message` now takes a `&Value`, `JsonRpcResponse::from_value` became
//! `from_json`, and `Builder`/`Responder`/`ConnectionTo` are versioned).

use std::path::Path;
use std::sync::Arc;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    CancelNotification, InitializeRequest, InitializeResponse, NewSessionRequest, NewSessionResponse, PromptRequest,
    RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse, SelectedPermissionOutcome,
    SessionId, StopReason,
};
use agent_client_protocol::{Agent, Channel, Client, Error, on_receive_request};
use assert_fs::TempDir;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::ZedAgent;
use super::handlers::install_handlers;
use super::lifecycle::{SessionForkRequest, SessionForkResponse, install_lifecycle_handlers};
use super::test_support::build_agent;
use crate::reports::TOOL_PERMISSION_ALLOW_OPTION_ID;
use crate::zed::connection::ConnectionHandle;

type HandshakeResults = (
    InitializeResponse,
    NewSessionResponse,
    Result<SessionForkResponse, Error>,
    Result<SessionForkResponse, Error>,
);

/// Drive one agent↔client conversation and report the handshake and fork
/// results back to the test body.
async fn run_handshake(workspace: &Path) -> HandshakeResults {
    let agent = Arc::new(build_agent(workspace).await);
    let known_session = agent
        .new_session(NewSessionRequest::new(workspace.to_path_buf()))
        .await
        .expect("seed session");

    let (agent_channel, client_channel) = Channel::duplex();
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();

    // A `connect_with` runner that returns immediately closes the connection,
    // which races the first initialize request. Keep the agent side alive
    // until the client has finished its conversation.
    let agent_task =
        install_lifecycle_handlers(install_handlers(Agent.v1().name("vtcode"), Arc::clone(&agent)), Arc::clone(&agent))
            .connect_with(agent_channel, async move |_cx: ConnectionTo<Client>| {
                drop(done_rx.await);
                Ok(())
            });

    let client_task = Client.v1().connect_with(client_channel, async move |cx: ConnectionTo<Agent>| {
        let initialize = cx
            .send_request(InitializeRequest::new(ProtocolVersion::V1))
            .block_task()
            .await?;
        let created = cx
            .send_request(NewSessionRequest::new(workspace.to_path_buf()))
            .block_task()
            .await?;
        let forked = cx
            .send_request(SessionForkRequest { session_id: known_session.session_id.clone() })
            .block_task()
            .await;
        let missing = cx
            .send_request(SessionForkRequest {
                session_id: SessionId::new(Arc::from("vtcode-zed-session-404")),
            })
            .block_task()
            .await;
        drop(reply_tx.send((initialize, created, forked, missing)));
        assert!(done_tx.send(()).is_ok(), "agent runner should still be waiting");
        Ok(())
    });

    let (agent_result, client_result) = tokio::join!(agent_task, client_task);
    agent_result.expect("agent duplex connection should complete");
    client_result.expect("client duplex connection should complete");
    reply_rx.await.expect("client should report handshake results")
}

#[tokio::test]
async fn sdk_v1_handshake_negotiates_v1_and_routes_lifecycle_extensions() {
    let temp = TempDir::new().expect("workspace");
    let (initialize, created, forked, missing) = run_handshake(temp.path()).await;

    assert_eq!(initialize.protocol_version, ProtocolVersion::V1);
    assert!(initialize.agent_capabilities.load_session, "load_session must be advertised");
    assert!(
        initialize.agent_capabilities.session_capabilities.list.is_some(),
        "session/list capability must be advertised"
    );
    assert!(!initialize.auth_methods.is_empty(), "at least one auth method must be advertised");
    assert_eq!(initialize.agent_info.as_ref().map(|info| info.name.as_ref()), Some("vtcode"));

    assert!(!created.session_id.0.is_empty(), "session/new must allocate an id");
    let forked = forked.expect("session/fork should route through the extension handler");
    assert_ne!(forked.session_id, created.session_id, "fork must allocate a new session id");

    let missing = missing.expect_err("unknown sessions must fail closed");
    assert_eq!(
        missing
            .data
            .as_ref()
            .and_then(|data| data.get("reason"))
            .and_then(|value| value.as_str()),
        Some("unknown_session")
    );
}

/// Run `scenario` as the client of an agent whose model is a local listener. The
/// scenario gets the connection, the session, the listener, and the agent, and
/// decides what the model answers. The listener also proves the session's
/// provider uses the configured endpoint. The client allows every tool call.
async fn with_model_server(
    scenario: impl AsyncFnOnce(ConnectionTo<Agent>, SessionId, TcpListener, Arc<ZedAgent>) -> Result<(), Error>,
) {
    let anthropic = |agent: &mut ZedAgent, endpoint: String| {
        agent.config.provider = "anthropic".to_string();
        agent.config.model = "claude-sonnet-5-5".to_string();
        agent.config.api_key = "fixture-anthropic-key".to_string();
        agent
            .settings
            .provider_overrides
            .entry("anthropic".to_string())
            .or_default()
            .base_url = Some(endpoint);
    };
    with_configured_model_server(anthropic, scenario).await;
}

/// [`with_model_server`] for a model that `configure` sets up on the endpoint.
async fn with_configured_model_server(
    configure: impl FnOnce(&mut ZedAgent, String),
    scenario: impl AsyncFnOnce(ConnectionTo<Agent>, SessionId, TcpListener, Arc<ZedAgent>) -> Result<(), Error>,
) {
    let temp = TempDir::new().expect("workspace");
    let model_server = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let endpoint = format!("http://{}/v1", model_server.local_addr().expect("address"));

    let mut agent = build_agent(temp.path()).await;
    configure(&mut agent, endpoint);
    let agent = Arc::new(agent);

    let (agent_channel, client_channel) = Channel::duplex();
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
    let agent_task = install_handlers(Agent.v1().name("vtcode"), Arc::clone(&agent)).connect_with(agent_channel, {
        let agent = Arc::clone(&agent);
        async move |cx: ConnectionTo<Client>| {
            agent.attach_client(ConnectionHandle::new(cx));
            drop(done_rx.await);
            Ok(())
        }
    });
    let workspace = temp.path();
    let client = Client.v1().on_receive_request(
        async move |_request: RequestPermissionRequest, responder, _connection| {
            responder.respond(RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
                SelectedPermissionOutcome::new(TOOL_PERMISSION_ALLOW_OPTION_ID),
            )))
        },
        on_receive_request!(),
    );
    let client_task = client.connect_with(client_channel, async move |cx: ConnectionTo<Agent>| {
        let _: InitializeResponse = cx
            .send_request(InitializeRequest::new(ProtocolVersion::V1))
            .block_task()
            .await?;
        let created = cx
            .send_request(NewSessionRequest::new(workspace.to_path_buf()))
            .block_task()
            .await?;
        tokio::time::timeout(std::time::Duration::from_secs(20), scenario(cx, created.session_id, model_server, agent))
            .await
            .expect("the scenario must not hang")?;
        assert!(done_tx.send(()).is_ok(), "agent runner should still be waiting");
        Ok(())
    });

    let (agent_result, client_result) = tokio::join!(agent_task, client_task);
    agent_result.expect("agent connection");
    client_result.expect("client connection");
}

/// A model that never answers must not keep a cancelled prompt open.
#[tokio::test]
async fn cancel_ends_a_prompt_while_the_model_is_silent() {
    with_model_server(async |cx, session, model, _agent| {
        let prompt = cx.send_request(PromptRequest::new(session.clone(), vec!["hello".into()]));
        // Hold the accepted connection open so the request stays in flight.
        let _connection = model.accept().await.expect("model request");
        cx.send_notification(CancelNotification::new(session))?;
        assert_eq!(prompt.block_task().await?.stop_reason, StopReason::Cancelled);
        Ok(())
    })
    .await;
}

/// An editor can send the next prompt right behind the cancel. The cancel still
/// belongs to the prompt that was running, and only to that one.
#[tokio::test]
async fn a_prompt_sent_right_after_a_cancel_does_not_revive_the_cancelled_one() {
    with_model_server(async |cx, session, model, _agent| {
        let first = cx.send_request(PromptRequest::new(session.clone(), vec!["first".into()]));
        let _first_connection = model.accept().await.expect("first model request");
        cx.send_notification(CancelNotification::new(session.clone()))?;
        let second = cx.send_request(PromptRequest::new(session.clone(), vec!["second".into()]));
        assert_eq!(first.block_task().await?.stop_reason, StopReason::Cancelled);

        // The second prompt reaches the model, so the earlier cancel did not end it.
        let _second_connection = model.accept().await.expect("second model request");
        cx.send_notification(CancelNotification::new(session))?;
        assert_eq!(second.block_task().await?.stop_reason, StopReason::Cancelled);
        Ok(())
    })
    .await;
}

/// Accept one model request and answer it with `status` and `body`.
async fn answer_model_request(model: &TcpListener, status: &str, body: &Value) {
    answer_model_request_with(model, status, "application/json", &body.to_string()).await;
}

async fn answer_model_request_with(model: &TcpListener, status: &str, content_type: &str, body: &str) {
    let (mut connection, _) = model.accept().await.expect("model request");
    let mut request = Vec::new();
    loop {
        let mut chunk = [0_u8; 8192];
        let read = connection.read(&mut chunk).await.expect("read request");
        assert_ne!(read, 0, "the client closed the request early");
        request.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&request);
        let Some((head, sent)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let expected = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .expect("content length");
        if sent.len() >= expected {
            break;
        }
    }
    let response = format!(
        "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    connection.write_all(response.as_bytes()).await.expect("write response");
}

fn model_message(content: &Value, stop_reason: &str) -> Value {
    json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-sonnet-5-5",
        "content": [content], "stop_reason": stop_reason, "stop_sequence": null,
        "usage": { "input_tokens": 1, "output_tokens": 1 }
    })
}

fn overloaded() -> Value {
    json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } })
}

/// One overloaded response must not end the user's prompt.
#[tokio::test]
async fn a_transient_model_error_is_retried() {
    with_model_server(async |cx, session, model, _agent| {
        let prompt = cx.send_request(PromptRequest::new(session, vec!["hello".into()]));
        answer_model_request(&model, "503 Service Unavailable", &overloaded()).await;
        let answer = model_message(&json!({ "type": "text", "text": "hi" }), "end_turn");
        answer_model_request(&model, "200 OK", &answer).await;
        assert_eq!(prompt.block_task().await?.stop_reason, StopReason::EndTurn);
        Ok(())
    })
    .await;
}

/// A request the model rejects would fail the same way again.
#[tokio::test]
async fn a_permanent_model_error_is_not_retried() {
    with_model_server(async |cx, session, model, _agent| {
        let prompt = cx.send_request(PromptRequest::new(session, vec!["hello".into()]));
        let rejected = json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "bad" } });
        answer_model_request(&model, "400 Bad Request", &rejected).await;
        assert!(prompt.block_task().await.is_err(), "the rejection must reach the client");
        Ok(())
    })
    .await;
}

/// Stopping a prompt stops the command it is waiting for, and no other session's.
#[tokio::test]
async fn cancel_stops_the_command_the_prompt_is_running() {
    with_model_server(async |cx, session, model, agent| {
        let registry = &agent.local_tool_registry;
        let other = json!({ "command": "sleep 60", "yield_time_ms": 250 });
        let started = agent
            .execute_local_tool("exec_command", &other, "call-other", None, true, "build")
            .await;
        assert!(started.llm_response.contains("session_id"), "{}", started.llm_response);
        let others: Vec<_> = registry.in_progress_exec_sessions(8).await.into_iter().map(|s| s.id).collect();
        assert_eq!(others.len(), 1, "the other session's command must be running");

        let prompt = cx.send_request(PromptRequest::new(session.clone(), vec!["wait".into()]));
        let call = json!({
            "type": "tool_use", "id": "toolu_1", "name": "exec_command",
            "input": { "cmd": "sleep 61", "yield_time_ms": 600_000 }
        });
        answer_model_request(&model, "200 OK", &model_message(&call, "tool_use")).await;
        while registry.in_progress_exec_sessions(8).await.len() < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        cx.send_notification(CancelNotification::new(session))?;
        assert_eq!(prompt.block_task().await?.stop_reason, StopReason::Cancelled);
        let running: Vec<_> = registry.in_progress_exec_sessions(8).await.into_iter().map(|s| s.id).collect();
        assert_eq!(running, others, "only the cancelled prompt's command must stop");
        registry.terminate_all_exec_sessions_async().await.expect("cleanup");
        Ok(())
    })
    .await;
}

/// Text the client already shows stays in the history when the stream fails, so
/// a follow-up such as "continue" refers to something the model can see.
#[tokio::test]
async fn text_shown_before_a_failed_stream_stays_in_the_history() {
    // Only a model without tools streams its answer to the client.
    let toolless = |agent: &mut ZedAgent, endpoint: String| {
        vtcode_core::llm::factory::register_custom_providers(&[vtcode_config::core::CustomProviderConfig {
            name: "toolless".to_string(),
            display_name: "Toolless".to_string(),
            base_url: endpoint,
            model: "plain".to_string(),
            supports_tools: Some(false),
            ..Default::default()
        }]);
        agent.config.provider = "toolless".to_string();
        agent.config.model = "plain".to_string();
        agent.config.reasoning_effort = vtcode_core::config::types::ReasoningEffortLevel::None;
        agent.config.api_key = "fixture-key".to_string();
    };
    with_configured_model_server(toolless, async |cx, session, model, agent| {
        let handle = agent.session_handle(&session).expect("session");
        let prompt = cx.send_request(PromptRequest::new(session, vec!["explain".into()]));
        let body = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"first half\"}}]}\n\n";
        answer_model_request_with(&model, "200 OK", "text/event-stream", body).await;
        assert!(prompt.block_task().await.is_err(), "the failure must reach the client");
        let history = agent.resolved_messages(&handle);
        let last = history.last().expect("history");
        assert_eq!(
            (&last.role, last.content.as_text().as_ref()),
            (&vtcode_core::llm::provider::MessageRole::Assistant, "first half")
        );
        Ok(())
    })
    .await;
}
