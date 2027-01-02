//! The single safety decision point for tool calls: dotfile protection, risk
//! scoring, the destructive-tool gate, and short-window rate limits.

mod file_targets;
mod rate_window;

use std::fmt;
use std::time::Instant;

use parking_lot::Mutex;
use serde_json::Value;

use crate::dotfile_protection::{AccessRequest, DotfileGuardian, get_global_guardian};
use crate::tools::invocation::ToolInvocationId;
use crate::tools::registry::{RiskLevel, ToolSource, calculate_risk};
use crate::tools::tool_intent::{ToolIntent, action_qualified_policy_name, classify_tool_intent};
use file_targets::{command_text_for_tool, file_access_targets, proposed_changes_preview};
use rate_window::RateWindows;

pub use rate_window::{RateLimitExceeded, RateWindow};

/// Safety decision for one tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "safety decisions must be enforced before execution"]
pub enum SafetyDecision {
    Allow,
    /// The user must approve first; carries the text to show them.
    NeedsApproval(String),
    Deny(SafetyDenial),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafetyDenial {
    /// The dotfile guardian could not decide, so the call fails closed.
    DotfileCheckFailed(String),
    RateLimited(RateLimitExceeded),
}

impl fmt::Display for SafetyDenial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DotfileCheckFailed(error) => write!(f, "Dotfile protection check failed: {error}"),
            Self::RateLimited(exceeded) => exceeded.fmt(f),
        }
    }
}

#[derive(Default)]
pub struct SafetyGateway {
    rate_windows: Mutex<RateWindows>,
}

impl SafetyGateway {
    /// Update rate-limiter thresholds. A zero limit keeps the per-second limit
    /// and removes the per-minute one.
    pub fn set_rate_limits(&self, per_second: usize, per_minute: Option<usize>) {
        self.rate_windows.lock().set_limits(per_second, per_minute);
    }

    /// Enable or disable rate-limit enforcement while preserving counters.
    pub fn set_rate_limit_enforcement(&self, enabled: bool) {
        self.rate_windows.lock().enforced = enabled;
    }

    /// Choose whether local reads take slots in the one-second window.
    pub(crate) fn set_local_read_pacing(&self, enabled: bool) {
        self.rate_windows.lock().pace_local_reads = enabled;
    }

    /// Reset the rate-limiter windows; call at the start of a turn.
    pub fn start_turn(&self) {
        self.rate_windows.lock().clear();
    }

    /// Check one call and reserve its rate-limit slot under one lock.
    pub async fn check_and_record(
        &self,
        session_id: &str,
        tool_name: &str,
        args: &Value,
        invocation_id: ToolInvocationId,
    ) -> SafetyDecision {
        let decision = match evaluate(session_id, tool_name, args).await {
            SafetyDecision::Deny(denial) => SafetyDecision::Deny(denial),
            admitted => match self.rate_windows.lock().admit(tool_name, Instant::now()) {
                Ok(()) => admitted,
                Err(exceeded) => SafetyDecision::Deny(SafetyDenial::RateLimited(exceeded)),
            },
        };
        tracing::debug!(invocation_id = %invocation_id.short(), tool = %tool_name, ?decision, "safety gateway decision");
        decision
    }
}

async fn evaluate(session_id: &str, tool_name: &str, args: &Value) -> SafetyDecision {
    if let Some(guardian) = get_global_guardian() {
        match dotfile_approval_prompt(&guardian, session_id, tool_name, args).await {
            Ok(None) => {}
            Ok(Some(prompt)) => return SafetyDecision::NeedsApproval(prompt),
            Err(error) => {
                tracing::error!("Dotfile protection check failed: {error}");
                return SafetyDecision::Deny(SafetyDenial::DotfileCheckFailed(error.to_string()));
            }
        }
    }

    let source = if tool_name.starts_with("mcp_") {
        ToolSource::Mcp
    } else if tool_name.starts_with("acp_") {
        ToolSource::Acp
    } else {
        ToolSource::Internal
    };
    let intent = classify_tool_intent(tool_name, args);
    let risk_name = action_qualified_policy_name(tool_name, Some(args)).unwrap_or(tool_name);
    let risk = calculate_risk(risk_name, source, Some(&intent));
    if risk >= RiskLevel::Medium {
        return SafetyDecision::NeedsApproval(approval_justification(tool_name, risk, args, &intent));
    }
    if intent.destructive {
        return SafetyDecision::NeedsApproval(format!(
            "Tool '{tool_name}' is destructive and may modify files or execute commands."
        ));
    }
    SafetyDecision::Allow
}

/// Prompt for the first protected dotfile the call would change, if any.
async fn dotfile_approval_prompt(
    guardian: &DotfileGuardian,
    session_id: &str,
    tool_name: &str,
    args: &Value,
) -> anyhow::Result<Option<String>> {
    let proposed_changes = proposed_changes_preview(args);
    for target in file_access_targets(tool_name, args) {
        let request = AccessRequest {
            path: &target.path,
            access_type: target.access_type,
            initiator: tool_name,
            session_id,
            proposed_changes: &proposed_changes,
        };
        if let Some(prompt) = guardian.approval_prompt(&request).await? {
            return Ok(Some(prompt));
        }
    }
    Ok(None)
}

fn approval_justification(tool_name: &str, risk: RiskLevel, args: &Value, intent: &ToolIntent) -> String {
    let mut lines = vec![format!("Tool: {tool_name}"), format!("Risk level: {risk}")];
    if intent.destructive {
        lines.push("This tool may modify or delete files.".to_string());
    }
    if let Some(command) = command_text_for_tool(tool_name, args) {
        lines.push(format!("Command: {command}"));
    }
    if let [target, rest @ ..] = file_access_targets(tool_name, args).as_slice() {
        lines.push(format!("Path: {}", target.path.display()));
        if !rest.is_empty() {
            lines.push(format!("Additional targets: {}", rest.len()));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests;
