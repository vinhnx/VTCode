use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::v1::schema::{PermissionOptionId, RequestPermissionRequest};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{ClientHandler, spawn_router};
use crate::external_acp::connection::{INVALID_PARAMS, Inbound, Incoming, METHOD_NOT_FOUND};
use crate::external_acp::permissions::{PermissionGate, PermissionVerdict, ResolvedPermission};
use crate::external_acp::test_support::{ScriptedConnection, Sent, fixture_agent_messages};

#[derive(Default)]
struct RecordingHandler {
    /// `None` never answers, so only a turn cancel can resolve the request.
    verdict: Option<PermissionVerdict>,
    updates: Mutex<Vec<(String, String)>>,
    resolved: Mutex<Vec<ResolvedPermission>>,
}

#[async_trait]
impl ClientHandler for RecordingHandler {
    fn session_update(&self, session_id: &str, update: Value) {
        let tag = update["sessionUpdate"].as_str().unwrap_or_default().to_string();
        self.updates.lock().expect("updates").push((session_id.to_string(), tag));
    }

    async fn request_permission(&self, _request: &RequestPermissionRequest) -> PermissionVerdict {
        match &self.verdict {
            Some(verdict) => verdict.clone(),
            None => std::future::pending().await,
        }
    }

    fn permission_resolved(&self, _request: &RequestPermissionRequest, resolved: &ResolvedPermission) {
        self.resolved.lock().expect("resolved").push(resolved.clone());
    }
}

async fn wait_for_replies(connection: &ScriptedConnection, count: usize) -> Vec<Sent> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let sent = connection.sent();
            if sent.len() >= count {
                return sent;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("router replies")
}

/// The permission request Antigravity sent in the cancel spike (string id "1").
fn antigravity_permission_request() -> Incoming {
    let message = fixture_agent_messages("antigravity/cancel_during_permission.jsonl")
        .into_iter()
        .find(|message| message["method"] == "session/request_permission")
        .expect("permission request in fixture");
    Incoming::Request {
        id: message["id"].clone(),
        method: "session/request_permission".into(),
        params: message["params"].clone(),
    }
}

fn start(
    handler: Arc<RecordingHandler>,
) -> (mpsc::UnboundedSender<Inbound>, Arc<ScriptedConnection>, Arc<PermissionGate>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let connection = Arc::new(ScriptedConnection::default());
    let gate = Arc::new(PermissionGate::default());
    drop(spawn_router(rx, connection.clone(), handler, gate.clone()));
    (tx, connection, gate)
}

#[tokio::test]
async fn external_acp_router_answers_permission_with_the_agents_string_id() {
    let handler = Arc::new(RecordingHandler {
        verdict: Some(PermissionVerdict::Selected(PermissionOptionId::new("allow"))),
        ..RecordingHandler::default()
    });
    let (tx, connection, _gate) = start(handler.clone());
    tx.send(antigravity_permission_request().into()).expect("send");

    let sent = wait_for_replies(&connection, 1).await;
    assert_eq!(
        sent,
        [Sent::Respond {
            id: json!("1"),
            result: json!({"outcome": {"outcome": "selected", "optionId": "allow"}})
        }]
    );
    assert_eq!(handler.resolved.lock().expect("resolved").len(), 1);
}

#[tokio::test]
async fn external_acp_router_cancel_resolves_an_unanswered_permission() {
    let handler = Arc::new(RecordingHandler::default());
    let (tx, connection, gate) = start(handler);
    gate.begin_turn();
    tx.send(antigravity_permission_request().into()).expect("send");
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(connection.sent().is_empty(), "the request is still waiting on the user");

    gate.cancel_turn();
    let sent = wait_for_replies(&connection, 1).await;
    assert_eq!(
        sent,
        [Sent::Respond {
            id: json!("1"),
            result: json!({"outcome": {"outcome": "cancelled"}})
        }]
    );
}

#[tokio::test]
async fn external_acp_router_rejects_unadvertised_methods_and_bad_params() {
    let handler = Arc::new(RecordingHandler::default());
    let (tx, connection, _gate) = start(handler);
    tx.send(
        Incoming::Request {
            id: json!(9),
            method: "fs/read_text_file".into(),
            params: json!({}),
        }
        .into(),
    )
    .expect("send");
    tx.send(
        Incoming::Request {
            id: json!(10),
            method: "session/request_permission".into(),
            params: json!({"nope": 1}),
        }
        .into(),
    )
    .expect("send");

    let mut sent = wait_for_replies(&connection, 2).await;
    sent.sort_by_key(|sent| match sent {
        Sent::RespondError { id, .. } => id.as_i64(),
        _ => None,
    });
    assert_eq!(
        sent,
        [
            Sent::RespondError { id: json!(9), code: METHOD_NOT_FOUND },
            Sent::RespondError { id: json!(10), code: INVALID_PARAMS },
        ]
    );
}

#[tokio::test]
async fn external_acp_router_declines_unadvertised_elicitation() {
    let handler = Arc::new(RecordingHandler::default());
    let (tx, connection, _gate) = start(handler);
    tx.send(
        Incoming::Request {
            id: json!(11),
            method: "elicitation/create".into(),
            params: json!({
                "sessionId": "s1",
                "message": "Which file?",
                "requestedSchema": {"type": "object", "properties": {"path": {"type": "string"}}},
            }),
        }
        .into(),
    )
    .expect("send");

    let sent = wait_for_replies(&connection, 1).await;
    assert_eq!(
        sent,
        [Sent::Respond {
            id: json!(11),
            result: json!({"action": "decline"}),
        }]
    );
}

#[tokio::test]
async fn external_acp_router_delivers_session_updates_in_order() {
    let handler = Arc::new(RecordingHandler::default());
    let (tx, _connection, _gate) = start(handler.clone());
    for message in fixture_agent_messages("antigravity/prompt_permission_denied.jsonl") {
        if message.get("id").is_none() {
            let method = message["method"].as_str().expect("method").to_string();
            tx.send(Incoming::Notification { method, params: message["params"].clone() }.into())
                .expect("send");
        }
    }
    tx.send(Incoming::Notification { method: "_vendor/ping".into(), params: json!({}) }.into())
        .expect("send");
    drop(tx);

    tokio::time::timeout(Duration::from_secs(5), async {
        while handler.updates.lock().expect("updates").len() < 8 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("updates delivered");
    let tags: Vec<_> = handler
        .updates
        .lock()
        .expect("updates")
        .iter()
        .map(|(_, tag)| tag.clone())
        .collect();
    assert_eq!(
        tags,
        [
            "available_commands_update",
            "usage_update",
            "session_info_update",
            "usage_update",
            "tool_call",
            "tool_call_update",
            "tool_call_update",
            "tool_call_update",
        ]
    );
}

#[tokio::test]
async fn external_acp_router_barrier_completes_only_after_earlier_updates_are_dispatched() {
    let handler = Arc::new(RecordingHandler::default());
    let (tx, _connection, _gate) = start(handler.clone());
    for index in 0..50 {
        let params = json!({"sessionId": "s", "update": {"sessionUpdate": format!("u{index}")}});
        tx.send(Incoming::Notification { method: "session/update".into(), params }.into())
            .expect("send");
    }
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    tx.send(Inbound::Barrier(done_tx)).expect("send barrier");
    let late = json!({"sessionId": "s", "update": {"sessionUpdate": "late"}});
    tx.send(Incoming::Notification { method: "session/update".into(), params: late }.into())
        .expect("send");

    tokio::time::timeout(Duration::from_secs(5), done_rx)
        .await
        .expect("barrier completes")
        .expect("router answered the barrier");
    let updates = handler.updates.lock().expect("updates").clone();
    let seen: Vec<_> = updates.iter().map(|(_, tag)| tag.as_str()).take(50).collect();
    let expected: Vec<_> = (0..50).map(|index| format!("u{index}")).collect();
    assert_eq!(seen, expected);
    assert!(updates.len() <= 51, "only the post-barrier update may also have landed");
}
