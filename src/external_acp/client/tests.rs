use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_client_protocol::v1::schema::{
    AudioContent, ContentBlock, SessionConfigId, SessionConfigOptionValue, TextContent,
};
use serde_json::json;
use vtcode_commons::provider::ExternalAcpPresetId;

use super::{ExternalAcpClient, SessionRoots, Unadvertised};
use crate::external_acp::connection::RpcError;
use crate::external_acp::permissions::PermissionGate;
use crate::external_acp::preset::PresetSpec;
use crate::external_acp::test_support::{ScriptedConnection, Sent, fixture_result};

const DEADLINE: Duration = Duration::from_secs(5);

async fn connect(
    preset: ExternalAcpPresetId,
    handshake_fixture: &str,
) -> (Arc<ScriptedConnection>, Arc<PermissionGate>, ExternalAcpClient) {
    let connection = Arc::new(ScriptedConnection::default());
    connection.reply("initialize", Ok(fixture_result(handshake_fixture, 1)));
    let gate = Arc::new(PermissionGate::default());
    let client = ExternalAcpClient::initialize(connection.clone(), PresetSpec::for_id(preset), gate.clone(), DEADLINE)
        .await
        .expect("initialize");
    (connection, gate, client)
}

fn roots(additional: &[&str]) -> SessionRoots {
    SessionRoots {
        cwd: PathBuf::from("/workspace"),
        additional_directories: additional.iter().map(PathBuf::from).collect(),
        mcp_servers: Vec::new(),
    }
}

fn unadvertised(error: &anyhow::Error) -> Option<&Unadvertised> {
    error.chain().find_map(|cause| cause.downcast_ref::<Unadvertised>())
}

#[tokio::test]
async fn external_acp_initialize_advertises_identity_and_records_antigravity_caps() {
    let (connection, _gate, client) = connect(ExternalAcpPresetId::Antigravity, "antigravity/handshake.jsonl").await;

    let sent = connection.sent();
    let [Sent::Call { method, params, deadline }] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(method, "initialize");
    assert_eq!(*deadline, Some(DEADLINE));
    assert_eq!(params["protocolVersion"], 1);
    assert_eq!(params["clientInfo"]["name"], "vtcode");
    assert_eq!(params["clientCapabilities"]["fs"], json!({"readTextFile": false, "writeTextFile": false}));
    assert_eq!(params["clientCapabilities"]["terminal"], false);

    let caps = &client.agent().capabilities;
    assert!(caps.load_session);
    assert!(caps.session_capabilities.resume.is_some());
    assert!(caps.session_capabilities.close.is_some());
    assert!(caps.session_capabilities.additional_directories.is_some());
    assert!(caps.prompt_capabilities.image && !caps.prompt_capabilities.audio);
    let methods: Vec<_> = client
        .agent()
        .auth_methods
        .iter()
        .map(|method| method.id().to_string())
        .collect();
    assert_eq!(methods, ["oauth-personal", "oauth-business", "gemini-api-key", "agent-platform"]);
}

#[tokio::test]
async fn external_acp_initialize_rejects_other_protocol_versions() {
    let connection = Arc::new(ScriptedConnection::default());
    connection.reply("initialize", Ok(json!({"protocolVersion": 2, "agentCapabilities": {}})));
    let result = ExternalAcpClient::initialize(
        connection,
        PresetSpec::for_id(ExternalAcpPresetId::CopilotCli),
        Arc::new(PermissionGate::default()),
        DEADLINE,
    )
    .await;
    let error = result.err().expect("version 2 must be rejected");
    assert!(error.to_string().contains("supports only version 1"), "{error:#}");
}

#[tokio::test]
async fn external_acp_unadvertised_lifecycle_calls_never_reach_the_wire() {
    // Copilot 1.0.117 advertises close and list but not resume or
    // additionalDirectories, and no audio prompts.
    let (connection, _gate, client) = connect(ExternalAcpPresetId::CopilotCli, "copilot-cli/handshake.jsonl").await;

    let resume = client.resume_session("s1", &roots(&[]), DEADLINE).await.expect_err("resume");
    assert_eq!(unadvertised(&resume).map(|missing| missing.feature), Some("session/resume"));

    let new = client
        .new_session(&roots(&["/other"]), DEADLINE)
        .await
        .expect_err("additional dirs");
    assert_eq!(unadvertised(&new).map(|missing| missing.feature), Some("additional workspace directories"));

    let audio = ContentBlock::Audio(AudioContent::new("AAAA", "audio/wav"));
    let prompt = client.prompt("s1", vec![audio]).await.expect_err("audio");
    assert_eq!(unadvertised(&prompt).map(|missing| missing.feature), Some("audio prompts"));

    assert_eq!(connection.sent_methods(), ["initialize"]);
}

#[tokio::test]
async fn external_acp_prompt_waits_without_deadline_and_cancel_resolves_permissions() {
    let (connection, gate, client) = connect(ExternalAcpPresetId::Antigravity, "antigravity/handshake.jsonl").await;
    connection.reply("session/prompt", Ok(json!({"stopReason": "cancelled"})));

    let response = client
        .prompt("s1", vec![ContentBlock::Text(TextContent::new("hi"))])
        .await
        .expect("prompt");
    assert_eq!(serde_json::to_value(response.stop_reason).expect("stop reason"), "cancelled");
    let turn = gate.current();
    assert!(!turn.is_cancelled());

    client.cancel("s1").expect("cancel");
    assert!(turn.is_cancelled(), "cancel must resolve pending permission requests");

    let sent = connection.sent();
    let Sent::Call { method, params, deadline } = &sent[1] else {
        panic!("{sent:?}")
    };
    assert_eq!((method.as_str(), *deadline), ("session/prompt", None));
    assert_eq!(params["prompt"], json!([{"type": "text", "text": "hi"}]));
    assert_eq!(
        sent[2],
        Sent::Notify {
            method: "session/cancel".into(),
            params: json!({"sessionId": "s1"})
        }
    );
}

#[tokio::test]
async fn external_acp_remote_errors_keep_their_json_rpc_code() {
    let (connection, _gate, client) = connect(ExternalAcpPresetId::Antigravity, "antigravity/handshake.jsonl").await;
    connection.reply(
        "session/new",
        Err(RpcError::Remote {
            code: -32000,
            message: "Authentication required".into(),
        }),
    );
    let error = client.new_session(&roots(&[]), DEADLINE).await.expect_err("auth required");
    let code = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<RpcError>())
        .and_then(RpcError::code);
    assert_eq!(code, Some(-32000));
}

#[tokio::test]
async fn external_acp_set_config_option_sends_typed_request_and_returns_options() {
    let (connection, _gate, client) = connect(ExternalAcpPresetId::CodexAcp, "antigravity/handshake.jsonl").await;
    connection.reply(
        "session/set_config_option",
        Ok(json!({"configOptions": [{
            "id": "model",
            "name": "Model",
            "category": "model",
            "type": "select",
            "currentValue": "gpt-5.6-luna",
            "options": [{"value": "gpt-5.6-luna", "name": "5.6 Luna"}]
        }]})),
    );

    let response = client
        .set_config_option(
            "s1",
            SessionConfigId::new("model"),
            SessionConfigOptionValue::value_id("gpt-5.6-luna"),
            DEADLINE,
        )
        .await
        .expect("set config option");
    assert_eq!(response.config_options.len(), 1);
    assert_eq!(response.config_options[0].id.0.to_string(), "model");

    let sent = connection.sent();
    let Sent::Call { method, params, deadline } = &sent[1] else {
        panic!("{sent:?}")
    };
    assert_eq!((method.as_str(), *deadline), ("session/set_config_option", Some(DEADLINE)));
    assert_eq!(params["sessionId"], "s1");
    assert_eq!(params["configId"], "model");
    assert!(params["value"].to_string().contains("gpt-5.6-luna"), "value on the wire: {params}");
}
