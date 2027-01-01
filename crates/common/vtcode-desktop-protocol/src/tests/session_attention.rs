use super::*;

#[test]
fn session_summary_attention_round_trips_and_defaults_to_none_for_legacy_services() {
    let legacy: SessionSummary = serde_json::from_value(serde_json::json!({
        "sessionId": "s1",
        "title": null,
        "workspace": "/ws",
        "completed": true,
        "resumable": true
    }))
    .expect("legacy summary");
    assert_eq!(legacy.needs_attention, None);
    assert!(serde_json::to_value(&legacy).unwrap().get("needsAttention").is_none());

    for (kind, wire) in [
        (SessionAttentionKind::AwaitingInput, "awaiting_input"),
        (SessionAttentionKind::Blocked, "blocked"),
        (SessionAttentionKind::Failed, "failed"),
    ] {
        let summary = SessionSummary { needs_attention: Some(kind), ..legacy.clone() };
        let value = serde_json::to_value(&summary).unwrap();
        assert_eq!(value["needsAttention"], wire);
        assert_eq!(serde_json::from_value::<SessionSummary>(value).unwrap(), summary);
    }
}
