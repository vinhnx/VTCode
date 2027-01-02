use serde_json::{Map, Value};

use super::reply::text_field;
use super::types::{
    HookMessage, PermissionDecisionBehavior, PermissionDecisionScope, PermissionRequestHookDecision,
    PermissionUpdateDestination, PermissionUpdateKind, PermissionUpdateRequest,
};

/// Read the decision from a `PermissionRequest` hook's `hookSpecificOutput`.
pub(super) fn read_permission_decision(
    specific: &Map<String, Value>,
    messages: &mut Vec<HookMessage>,
) -> Option<PermissionRequestHookDecision> {
    if let Some(message) = text_field(specific, "message") {
        messages.push(HookMessage::info(message));
    }

    let decision = specific.get("decision")?;
    let behavior = decision.get("behavior")?.as_str()?;
    let behavior = if behavior.eq_ignore_ascii_case("allow") {
        PermissionDecisionBehavior::Allow
    } else if behavior.eq_ignore_ascii_case("deny") {
        PermissionDecisionBehavior::Deny
    } else {
        return None;
    };

    let permission_updates = parse_permission_updates(specific.get("updatedPermissions"));
    // An update that is going to be ignored must not widen the approval.
    let updates = |destination| {
        permission_updates.iter().any(|update| {
            update.destination == destination && !matches!(update.kind, PermissionUpdateKind::Unsupported(_))
        })
    };
    let scope = if updates(PermissionUpdateDestination::ProjectSettings) {
        PermissionDecisionScope::Permanent
    } else if updates(PermissionUpdateDestination::Session) {
        PermissionDecisionScope::Session
    } else {
        PermissionDecisionScope::Once
    };

    Some(PermissionRequestHookDecision {
        behavior,
        scope,
        updated_input: specific.get("updatedInput").filter(|input| input.is_object()).cloned(),
        permission_updates,
        interrupt: decision.get("interrupt").and_then(Value::as_bool).unwrap_or(false),
    })
}

fn parse_permission_updates(value: Option<&Value>) -> Vec<PermissionUpdateRequest> {
    match value {
        None => Vec::new(),
        Some(Value::Array(entries)) => entries.iter().filter_map(parse_permission_update).collect(),
        Some(entry) => parse_permission_update(entry).into_iter().collect(),
    }
}

fn parse_permission_update(value: &Value) -> Option<PermissionUpdateRequest> {
    let object = value.as_object()?;
    let destination = match object.get("destination").and_then(Value::as_str) {
        Some("session") | None => PermissionUpdateDestination::Session,
        Some("projectSettings") => PermissionUpdateDestination::ProjectSettings,
        Some(other) => PermissionUpdateDestination::Unsupported(other.to_owned()),
    };

    let rules = |key| parse_rules(object.get(key));
    let kind = if let Some(rules) = rules("addRules") {
        PermissionUpdateKind::AddRules(rules)
    } else if let Some(rules) = rules("replaceRules") {
        PermissionUpdateKind::ReplaceRules(rules)
    } else if let Some(rules) = rules("removeRules") {
        PermissionUpdateKind::RemoveRules(rules)
    } else {
        let known = [
            "localSettings",
            "userSettings",
            "addDirectories",
            "removeDirectories",
            "setMode",
        ]
        .into_iter()
        .find(|key| object.contains_key(*key))
        .map(str::to_string);
        PermissionUpdateKind::Unsupported(known.or_else(|| object.keys().next().cloned())?)
    };

    Some(PermissionUpdateRequest { destination, kind })
}

fn parse_rules(value: Option<&Value>) -> Option<Vec<String>> {
    let array = value?.as_array()?;
    let rules = array
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    (!rules.is_empty()).then_some(rules)
}
