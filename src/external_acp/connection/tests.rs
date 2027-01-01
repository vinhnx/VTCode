use serde_json::{Value, json};
use vtcode_acp::AcpError;

use super::{INTERNAL_ERROR, Incoming, RpcError};

#[test]
fn external_acp_classify_keeps_string_and_numeric_request_ids_verbatim() {
    let string_id = Incoming::classify(
        json!({"jsonrpc": "2.0", "id": "1", "method": "session/request_permission", "params": {"a": 1}}),
    );
    assert_eq!(
        string_id,
        Some(Incoming::Request {
            id: json!("1"),
            method: "session/request_permission".into(),
            params: json!({"a": 1})
        })
    );
    let numeric_id = Incoming::classify(json!({"id": 7, "method": "fs/read_text_file"}));
    assert_eq!(
        numeric_id,
        Some(Incoming::Request {
            id: json!(7),
            method: "fs/read_text_file".into(),
            params: Value::Null
        })
    );
}

#[test]
fn external_acp_classify_treats_missing_or_null_id_as_notification() {
    let missing = Incoming::classify(json!({"method": "session/update", "params": {"sessionId": "s"}}));
    assert_eq!(
        missing,
        Some(Incoming::Notification {
            method: "session/update".into(),
            params: json!({"sessionId": "s"})
        })
    );
    let null_id = Incoming::classify(json!({"id": null, "method": "session/update"}));
    assert!(matches!(null_id, Some(Incoming::Notification { .. })));
    assert_eq!(Incoming::classify(json!({"id": 1, "method": 5})), None);
    assert_eq!(Incoming::classify(json!({"id": 1})), None);
}

#[test]
fn external_acp_rpc_error_preserves_remote_code_and_kind() {
    let remote = RpcError::from(AcpError::RemoteError {
        agent_id: "stdio".into(),
        message: "rpc error -32000: Authentication required".into(),
        code: Some(-32000),
    });
    assert_eq!(remote.code(), Some(-32000));
    let codeless = RpcError::from(AcpError::RemoteError {
        agent_id: "stdio".into(),
        message: "x".into(),
        code: None,
    });
    assert_eq!(codeless.code(), Some(INTERNAL_ERROR));
    assert_eq!(
        RpcError::from(AcpError::Timeout("initialize timed out".into())),
        RpcError::Timeout("initialize timed out".into())
    );
    let eof = RpcError::from(AcpError::Internal("stdio transport stdout reached EOF".into()));
    assert_eq!(eof.code(), None);
    assert!(matches!(eof, RpcError::Transport(message) if message.contains("EOF")));
}
