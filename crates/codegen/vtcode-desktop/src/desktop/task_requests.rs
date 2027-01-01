//! Requests about one piece of running work, and which of them an answer
//! belongs to. A plain response names only its method, which cannot tell two
//! stopped tasks apart.

use serde_json::Value;
use vtcode_desktop_protocol as protocol;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TaskRequest {
    /// Move the foreground command to the background.
    Background { session_id: String },
    /// End one task.
    Stop { session_id: String, task_id: String },
    /// Send one agent a follow-up.
    Message {
        session_id: String,
        agent_id: String,
        message: String,
    },
    /// Read a page of an agent's transcript.
    History { request_id: String },
}

impl TaskRequest {
    /// The request that `method` and `params` make, or `None` for any other.
    pub(super) fn from_params(method: &str, params: &Value) -> Option<Self> {
        match method {
            protocol::method::EXEC_BACKGROUND => {
                let params: protocol::SessionIdParams = serde_json::from_value(params.clone()).ok()?;
                Some(Self::Background { session_id: params.session_id })
            }
            protocol::method::TASK_STOP => {
                let params: protocol::TaskStopParams = serde_json::from_value(params.clone()).ok()?;
                Some(Self::Stop {
                    session_id: params.session_id,
                    task_id: params.task_id,
                })
            }
            protocol::method::SUBAGENT_MESSAGE => {
                let params: protocol::SubagentMessageParams = serde_json::from_value(params.clone()).ok()?;
                Some(Self::Message {
                    session_id: params.session_id,
                    agent_id: params.agent_id,
                    message: params.message,
                })
            }
            protocol::method::SUBAGENT_HISTORY => {
                let params: protocol::SubagentHistoryParams = serde_json::from_value(params.clone()).ok()?;
                Some(Self::History { request_id: params.request_id })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_answer_keeps_the_identity_of_its_request() {
        let stop = json!({ "sessionId": "s", "taskId": "run-2", "kind": "exec_session" });
        assert_eq!(
            TaskRequest::from_params("session/task/stop", &stop),
            Some(TaskRequest::Stop { session_id: "s".into(), task_id: "run-2".into() })
        );
        assert_eq!(
            TaskRequest::from_params("session/exec/background", &json!({ "sessionId": "s" })),
            Some(TaskRequest::Background { session_id: "s".into() })
        );
        let message = json!({ "sessionId": "s", "agentId": "a", "message": "look in src" });
        assert_eq!(
            TaskRequest::from_params("session/subagent/message", &message),
            Some(TaskRequest::Message {
                session_id: "s".into(),
                agent_id: "a".into(),
                message: "look in src".into()
            })
        );
        assert_eq!(TaskRequest::from_params("session/exec/force-cancel", &json!({ "sessionId": "s" })), None);
        assert_eq!(TaskRequest::from_params("session/task/stop", &json!({})), None);
    }
}
