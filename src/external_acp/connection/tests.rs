use serde_json::{Value, json};

use super::Incoming;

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
