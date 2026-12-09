use agent_client_protocol::v1::schema::{
    PermissionOption, PermissionOptionId, PermissionOptionKind, RequestPermissionOutcome,
};
use vtcode_core::exec::events::PermissionDecision;

use super::{PermissionGate, PermissionVerdict, resolve_permission};

fn option(id: &str, kind: PermissionOptionKind) -> PermissionOption {
    serde_json::from_value(serde_json::json!({"optionId": id, "name": id, "kind": kind})).expect("option")
}

/// The option set Antigravity 1.5.25 offered in the spike transcript.
fn antigravity_options() -> Vec<PermissionOption> {
    vec![
        option("allow", PermissionOptionKind::AllowOnce),
        option("deny", PermissionOptionKind::RejectOnce),
    ]
}

fn selected_id(outcome: &RequestPermissionOutcome) -> Option<String> {
    match outcome {
        RequestPermissionOutcome::Selected(selected) => Some(selected.option_id.to_string()),
        _ => None,
    }
}

fn pick(id: &str) -> PermissionVerdict {
    PermissionVerdict::Selected(PermissionOptionId::new(id))
}

#[test]
fn external_acp_permission_explicit_choices_pass_through() {
    let allow = resolve_permission(&antigravity_options(), &pick("allow"));
    assert_eq!(selected_id(&allow.outcome).as_deref(), Some("allow"));
    assert_eq!(allow.decision, PermissionDecision::Allow);

    let deny = resolve_permission(&antigravity_options(), &pick("deny"));
    assert_eq!(selected_id(&deny.outcome).as_deref(), Some("deny"));
    assert_eq!(deny.decision, PermissionDecision::Deny);
}

#[test]
fn external_acp_permission_unknown_choice_and_no_answer_reject_once() {
    for verdict in [pick("allow_everything"), PermissionVerdict::Denied] {
        let resolved = resolve_permission(&antigravity_options(), &verdict);
        assert_eq!(selected_id(&resolved.outcome).as_deref(), Some("deny"), "{verdict:?}");
        assert_eq!(resolved.decision, PermissionDecision::Deny);
    }
}

#[test]
fn external_acp_permission_never_picks_a_persistent_rule_or_allow_by_default() {
    let options = vec![
        option("always", PermissionOptionKind::AllowAlways),
        option("once", PermissionOptionKind::AllowOnce),
        option("never", PermissionOptionKind::RejectAlways),
    ];
    let resolved = resolve_permission(&options, &PermissionVerdict::Denied);
    assert_eq!(resolved.outcome, RequestPermissionOutcome::Cancelled);
    assert_eq!(resolved.decision, PermissionDecision::Cancelled);
}

#[test]
fn external_acp_permission_turn_cancel_wins_over_reject_option() {
    let resolved = resolve_permission(&antigravity_options(), &PermissionVerdict::TurnCancelled);
    assert_eq!(resolved.outcome, RequestPermissionOutcome::Cancelled);
    assert_eq!(resolved.decision, PermissionDecision::Cancelled);
}

#[test]
fn external_acp_permission_gate_cancels_pending_turn_only() {
    let gate = PermissionGate::default();
    gate.begin_turn();
    let pending = gate.current();
    gate.cancel_turn();
    assert!(pending.is_cancelled());
    assert!(gate.current().is_cancelled(), "requests racing the cancel see it too");

    gate.begin_turn();
    assert!(!gate.current().is_cancelled(), "a new turn starts clean");
    assert!(pending.is_cancelled());
}
