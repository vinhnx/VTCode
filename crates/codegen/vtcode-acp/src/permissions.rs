use std::sync::Arc;

use crate::acp;
use crate::acp::Error as SdkError;
use crate::zed::connection::ConnectionHandle;
use tracing::{error, warn};

use crate::reports::{
    TOOL_PERMISSION_ALLOW_ALWAYS_OPTION_ID, TOOL_PERMISSION_ALLOW_OPTION_ID, TOOL_PERMISSION_CANCELLED_MESSAGE,
    TOOL_PERMISSION_DENIED_MESSAGE, TOOL_PERMISSION_DENY_ALWAYS_OPTION_ID, TOOL_PERMISSION_DENY_OPTION_ID,
    TOOL_PERMISSION_REQUEST_FAILURE_LOG, TOOL_PERMISSION_REQUEST_FAILURE_MESSAGE, TOOL_PERMISSION_UNKNOWN_OPTION_LOG,
    ToolExecutionReport,
};

fn permission_options(action: &str) -> Vec<acp::PermissionOption> {
    use acp::PermissionOptionKind::{AllowAlways, AllowOnce, RejectAlways, RejectOnce};
    [
        (TOOL_PERMISSION_ALLOW_OPTION_ID, format!("Allow {action} once"), AllowOnce),
        (TOOL_PERMISSION_ALLOW_ALWAYS_OPTION_ID, format!("Allow {action} always"), AllowAlways),
        (TOOL_PERMISSION_DENY_OPTION_ID, format!("Deny {action} once"), RejectOnce),
        (TOOL_PERMISSION_DENY_ALWAYS_OPTION_ID, format!("Deny {action} always"), RejectAlways),
    ]
    .into_iter()
    .map(|(id, name, kind)| acp::PermissionOption::new(acp::PermissionOptionId::from(Arc::from(id)), name, kind))
    .collect()
}

/// Ask the connected ACP client for permission to run `call`.
///
/// `None` means the client chose an allow option. Every other answer, an
/// unknown option and a failed request included, is a report that refuses it.
pub(crate) async fn request_tool_permission(
    client: &ConnectionHandle,
    session_id: &acp::SessionId,
    call: &acp::ToolCall,
    tool_name: &str,
) -> Result<Option<ToolExecutionReport>, SdkError> {
    let fields = acp::ToolCallUpdateFields::default()
        .title(call.title.clone())
        .kind(call.kind)
        .status(acp::ToolCallStatus::Pending)
        .raw_input(call.raw_input.clone());
    let request = acp::RequestPermissionRequest::new(
        session_id.clone(),
        acp::ToolCallUpdate::new(call.tool_call_id.clone(), fields),
        permission_options(&call.title),
    );

    let refusal = match client.request_permission(request).await.map(|response| response.outcome) {
        Ok(acp::RequestPermissionOutcome::Cancelled) => TOOL_PERMISSION_CANCELLED_MESSAGE,
        Ok(acp::RequestPermissionOutcome::Selected(outcome)) => match outcome.option_id.0.as_ref() {
            TOOL_PERMISSION_ALLOW_OPTION_ID | TOOL_PERMISSION_ALLOW_ALWAYS_OPTION_ID => return Ok(None),
            TOOL_PERMISSION_DENY_OPTION_ID | TOOL_PERMISSION_DENY_ALWAYS_OPTION_ID => TOOL_PERMISSION_DENIED_MESSAGE,
            _ => {
                warn!("{}", TOOL_PERMISSION_UNKNOWN_OPTION_LOG);
                TOOL_PERMISSION_DENIED_MESSAGE
            }
        },
        Ok(_) => TOOL_PERMISSION_DENIED_MESSAGE,
        Err(error) => {
            error!(%error, "{}", TOOL_PERMISSION_REQUEST_FAILURE_LOG);
            TOOL_PERMISSION_REQUEST_FAILURE_MESSAGE
        }
    };
    Ok(Some(ToolExecutionReport::failure(tool_name, refusal)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reports::{
        TOOL_PERMISSION_ALLOW_OPTION_ID, TOOL_PERMISSION_CANCELLED_MESSAGE, TOOL_PERMISSION_DENIED_MESSAGE,
        TOOL_PERMISSION_REQUEST_FAILURE_MESSAGE,
    };
    use crate::zed::connection::ConnectionHandle;
    use agent_client_protocol::v1::ConnectionTo;
    use agent_client_protocol::v1::schema::{
        RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse, SelectedPermissionOutcome,
    };
    use agent_client_protocol::{Agent, Channel, Client, on_receive_request};
    use serde_json::json;
    use tokio::sync::oneshot;

    #[derive(Clone, Copy)]
    enum ClientDecision {
        Allow,
        Deny,
        Cancel,
        Unknown,
        RequestFailure,
    }

    async fn run_permission_flow(decision: ClientDecision) -> Option<ToolExecutionReport> {
        let (agent_channel, client_channel) = Channel::duplex();
        let (result_tx, result_rx) = oneshot::channel();
        let session_id = acp::SessionId::new("permission-test-session");
        let call = acp::ToolCall::new("permission-test-call", "Read file src/lib.rs")
            .kind(acp::ToolKind::Read)
            .raw_input(json!({ "path": "src/lib.rs" }));

        let agent = Agent.v1().connect_with(agent_channel, async move |cx: ConnectionTo<Client>| {
            let handle = ConnectionHandle::new(cx);
            let result = request_tool_permission(&handle, &session_id, &call, "read_file").await;
            drop(result_tx.send(result));
            Ok(())
        });

        let client = Client
            .v1()
            .on_receive_request(
                async move |request: RequestPermissionRequest, responder, _connection| {
                    let offered: Vec<_> = request
                        .options
                        .iter()
                        .map(|option| (option.option_id.0.as_ref(), option.name.as_str(), option.kind))
                        .collect();
                    assert_eq!(
                        offered,
                        [
                            ("allow-once", "Allow Read file src/lib.rs once", acp::PermissionOptionKind::AllowOnce),
                            (
                                "allow-always",
                                "Allow Read file src/lib.rs always",
                                acp::PermissionOptionKind::AllowAlways
                            ),
                            ("reject-once", "Deny Read file src/lib.rs once", acp::PermissionOptionKind::RejectOnce),
                            (
                                "reject-always",
                                "Deny Read file src/lib.rs always",
                                acp::PermissionOptionKind::RejectAlways
                            ),
                        ]
                    );
                    assert_eq!(request.tool_call.fields.kind, Some(acp::ToolKind::Read));
                    assert_eq!(request.tool_call.fields.raw_input, Some(json!({ "path": "src/lib.rs" })));
                    let response = match decision {
                        ClientDecision::Allow => RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
                            SelectedPermissionOutcome::new(TOOL_PERMISSION_ALLOW_OPTION_ID),
                        )),
                        ClientDecision::Deny => RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
                            SelectedPermissionOutcome::new(TOOL_PERMISSION_DENY_OPTION_ID),
                        )),
                        ClientDecision::Cancel => RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled),
                        ClientDecision::Unknown => RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
                            SelectedPermissionOutcome::new("unsupported-option"),
                        )),
                        ClientDecision::RequestFailure => {
                            return responder.respond_with_internal_error("simulated permission request failure");
                        }
                    };
                    responder.respond(response)
                },
                on_receive_request!(),
            )
            .connect_to(client_channel);

        let (agent_result, client_result) = tokio::join!(agent, client);
        agent_result.expect("agent duplex connection should complete");
        client_result.expect("client duplex connection should complete");
        result_rx
            .await
            .expect("agent should report the permission result")
            .expect("prompter should return a result")
    }

    #[tokio::test]
    async fn permission_allow_flow_returns_no_failure() {
        assert!(run_permission_flow(ClientDecision::Allow).await.is_none());
    }

    #[tokio::test]
    async fn permission_deny_flow_returns_denied_report() {
        let report = run_permission_flow(ClientDecision::Deny)
            .await
            .expect("deny should produce a report");
        assert!(report.llm_response.contains(TOOL_PERMISSION_DENIED_MESSAGE));
    }

    #[tokio::test]
    async fn permission_cancel_flow_returns_cancelled_report() {
        let report = run_permission_flow(ClientDecision::Cancel)
            .await
            .expect("cancel should produce a report");
        assert!(report.llm_response.contains(TOOL_PERMISSION_CANCELLED_MESSAGE));
    }

    #[tokio::test]
    async fn permission_unknown_option_fails_closed() {
        let report = run_permission_flow(ClientDecision::Unknown)
            .await
            .expect("unknown option should be denied");
        assert!(report.llm_response.contains(TOOL_PERMISSION_DENIED_MESSAGE));
    }

    #[tokio::test]
    async fn permission_request_failure_returns_failure_report() {
        let report = run_permission_flow(ClientDecision::RequestFailure)
            .await
            .expect("request failure should produce a report");
        assert!(report.llm_response.contains(TOOL_PERMISSION_REQUEST_FAILURE_MESSAGE));
    }
}
