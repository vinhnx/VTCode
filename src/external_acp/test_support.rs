//! Test doubles and fixture access shared by the external ACP unit tests.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;

use super::connection::AcpConnection;
use vtcode_commons::stdio_transport::RpcError;

pub(super) fn fixture_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/acp_external")
        .join(relative)
}

/// Agent-to-client messages from a recorded transcript, provenance header
/// excluded.
pub(super) fn fixture_agent_messages(relative: &str) -> Vec<Value> {
    let path = fixture_path(relative);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    text.lines()
        .skip(1)
        .map(|line| serde_json::from_str::<Value>(line).unwrap_or_else(|error| panic!("{relative}: {error}")))
        .filter(|record| record["dir"] == "a2c")
        .map(|mut record| record["msg"].take())
        .collect()
}

/// The `update` objects of every `session/update` in a transcript.
pub(super) fn fixture_session_updates(relative: &str) -> Vec<Value> {
    fixture_agent_messages(relative)
        .into_iter()
        .filter(|message| message["method"] == "session/update")
        .map(|mut message| message["params"]["update"].take())
        .collect()
}

/// The `result` of the agent's reply to the client request with `id`.
pub(super) fn fixture_result(relative: &str, id: i64) -> Value {
    fixture_agent_messages(relative)
        .into_iter()
        .find(|message| message["id"] == id && message.get("result").is_some())
        .map_or_else(|| panic!("{relative}: no result for id {id}"), |mut message| message["result"].take())
}

/// Something the client sent through a [`ScriptedConnection`].
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Sent {
    Call {
        method: String,
        params: Value,
        deadline: Option<Duration>,
    },
    Notify {
        method: String,
        params: Value,
    },
    Respond {
        id: Value,
        result: Value,
    },
    RespondError {
        id: Value,
        code: i32,
    },
}

/// In-memory [`AcpConnection`] that answers calls from a per-method script
/// and records everything sent, in order.
#[derive(Debug, Default)]
pub(super) struct ScriptedConnection {
    replies: Mutex<Vec<(String, Result<Value, RpcError>)>>,
    sent: Mutex<Vec<Sent>>,
}

impl ScriptedConnection {
    /// Queue the reply for the next call to `method`.
    pub(super) fn reply(&self, method: &str, reply: Result<Value, RpcError>) -> &Self {
        self.replies.lock().expect("replies").push((method.to_string(), reply));
        self
    }

    pub(super) fn sent(&self) -> Vec<Sent> {
        self.sent.lock().expect("sent").clone()
    }

    pub(super) fn sent_methods(&self) -> Vec<String> {
        self.sent()
            .into_iter()
            .filter_map(|sent| match sent {
                Sent::Call { method, .. } | Sent::Notify { method, .. } => Some(method),
                Sent::Respond { .. } | Sent::RespondError { .. } => None,
            })
            .collect()
    }
}

#[async_trait]
impl AcpConnection for ScriptedConnection {
    async fn call(&self, method: &str, params: Value, deadline: Option<Duration>) -> Result<Value, RpcError> {
        self.sent
            .lock()
            .expect("sent")
            .push(Sent::Call { method: method.to_string(), params, deadline });
        let mut replies = self.replies.lock().expect("replies");
        let index = replies
            .iter()
            .position(|(scripted, _)| scripted == method)
            .unwrap_or_else(|| panic!("unscripted call to `{method}`"));
        replies.remove(index).1
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.sent
            .lock()
            .expect("sent")
            .push(Sent::Notify { method: method.to_string(), params });
        Ok(())
    }

    fn respond(&self, id: Value, result: Value) -> Result<(), RpcError> {
        self.sent.lock().expect("sent").push(Sent::Respond { id, result });
        Ok(())
    }

    fn respond_error(&self, id: Value, code: i32, _message: &str) -> Result<(), RpcError> {
        self.sent.lock().expect("sent").push(Sent::RespondError { id, code });
        Ok(())
    }
}
