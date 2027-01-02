use std::sync::Arc;

use serde_json::Value;
use vtcode_core::tools::{SafetyDecision, SafetyGateway, ToolInvocationId};

/// Turn off the gateway's rate limits: the runloop already throttles adaptively,
/// and one call must not be limited twice.
pub(crate) fn unpaced(gateway: Arc<SafetyGateway>) -> Arc<SafetyGateway> {
    gateway.set_rate_limit_enforcement(false);
    gateway
}

/// Check a call before the pipeline runs it, so the registry need not check it again.
pub(crate) async fn validate_tool_call_safety(
    gateway: &SafetyGateway,
    tool_name: &str,
    args: &Value,
    invocation_id: ToolInvocationId,
) -> SafetyDecision {
    gateway
        .check_and_record("runloop-safety-validator", tool_name, args, invocation_id)
        .await
}

pub(crate) fn invocation_id_from_call_id(call_id: &str) -> ToolInvocationId {
    ToolInvocationId::parse(call_id).unwrap_or_default()
}
