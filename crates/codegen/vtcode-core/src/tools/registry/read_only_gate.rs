//! Argument-level gate for sessions that may read but not change anything.
//!
//! `exec_command` is one tool for reads and writes, so hiding or offering it by
//! name cannot express "read-only". Preflight and dispatch both ask this gate.

use std::sync::atomic::Ordering;

use serde_json::Value;
use vtcode_commons::{SafeguardDenial, SafeguardKind};

use super::ToolRegistry;
use crate::tools::error_messages::agent_execution;
use crate::tools::tool_intent::{self, ToolIntent};

impl ToolRegistry {
    /// Limit command tools to inspection. There is no way back: a run that
    /// started without anyone to approve changes must not gain them later.
    pub(crate) fn restrict_commands_to_inspection(&self) {
        self.inspection_only.store(true, Ordering::Release);
    }

    pub(crate) fn is_inspection_only(&self) -> bool {
        self.inspection_only.load(Ordering::Acquire)
    }

    /// The refusal for a call the current read-only mode does not permit.
    pub(super) fn read_only_denial(
        &self,
        tool_name: &str,
        display_name: &str,
        args: &Value,
        intent: &ToolIntent,
    ) -> Option<SafeguardDenial> {
        if self.is_inspection_only()
            && tool_intent::is_command_tool(tool_name)
            && let Some(reason) = tool_intent::inspection_command_rejection(args)
        {
            return Some(SafeguardDenial::new(
                SafeguardKind::ToolPolicy,
                agent_execution::inspection_denial_message(display_name, &reason),
            ));
        }
        if self.is_planning_active() && !self.is_planning_active_allowed_with_intent(tool_name, args, intent) {
            let detail = tool_intent::planning_rejected_shell_detail(args);
            return Some(SafeguardDenial::new(
                SafeguardKind::PlanningWorkflow,
                agent_execution::planning_workflow_denial_message_with_detail(display_name, detail.as_deref()),
            ));
        }
        None
    }
}

/// Attach the marker context planning recovery matches on.
pub(super) fn read_only_denial_error(denial: SafeguardDenial) -> anyhow::Error {
    let planning = denial.kind() == SafeguardKind::PlanningWorkflow;
    let error = anyhow::Error::new(denial);
    if planning {
        error.context(agent_execution::PLANNING_DENIED_CONTEXT)
    } else {
        error
    }
}
