//! Parent tool ceiling for delegated children.
//!
//! The `agent` tool bypasses the `[automation.full_auto].allowed_tools`
//! allow-list as a workflow-coordination tool. That is only safe because
//! delegation can never widen the parent's blast radius: every child toolset
//! is intersected with this ceiling before it is advertised or admitted.
//! Without it, a parent restricted to `exec_command` could spawn a `worker`
//! child and gain `apply_patch`.

use std::sync::Arc;

use crate::config::constants::tools;
use crate::llm::provider::ToolDefinition;

/// Parent allow-lists that bound every delegated child's toolset.
///
/// Each source is `None` when that parent gate is inactive. When both are
/// active a child tool must appear in both (intersection).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ParentToolCeiling {
    /// Live full-auto allow-list enforced by the parent's tool registry
    /// (`exec`, `--auto`, `--full-auto`).
    runtime: Option<Arc<[String]>>,
    /// Allow-list the interactive Auto primary agent applies when shaping
    /// the parent's advertised tools.
    primary_agent: Option<Arc<[String]>>,
}

impl ParentToolCeiling {
    pub(crate) fn set_runtime(&mut self, allowlist: Option<Vec<String>>) {
        self.runtime = allowlist.map(Arc::from);
    }

    pub(crate) fn set_primary_agent(&mut self, allowlist: Option<Vec<String>>) {
        self.primary_agent = allowlist.map(Arc::from);
    }

    /// Returns `true` when at least one parent allow-list bounds children.
    #[must_use]
    pub(crate) fn is_active(&self) -> bool {
        self.runtime.is_some() || self.primary_agent.is_some()
    }

    /// Returns `true` when a child may receive `tool_name`.
    ///
    /// Workflow-coordination tools pass, matching the parent-side exemption.
    /// `computer_use` is deliberately not exempt: the parent only advertises
    /// it outside the allow-list, and its execution there is still denied.
    #[must_use]
    pub(crate) fn permits(&self, tool_name: &str) -> bool {
        if tools::is_workflow_coordination_tool(tool_name) {
            return true;
        }
        let allowed_by = |source: &Option<Arc<[String]>>| {
            source
                .as_deref()
                .is_none_or(|allowlist| allowlist.iter().any(|allowed| allowed == tool_name))
        };
        allowed_by(&self.runtime) && allowed_by(&self.primary_agent)
    }

    /// Drops every tool the ceiling does not permit, preserving order, and
    /// returns the dropped names for diagnostics.
    pub(crate) fn retain_permitted(&self, tool_defs: &mut Vec<ToolDefinition>) -> Vec<String> {
        if !self.is_active() {
            return Vec::new();
        }
        let mut dropped_names = Vec::new();
        tool_defs.retain(|tool| {
            let permitted = self.permits(tool.function_name());
            if !permitted {
                dropped_names.push(tool.function_name().to_string());
            }
            permitted
        });
        dropped_names
    }
}

#[cfg(test)]
mod tests {
    use super::ParentToolCeiling;
    use crate::config::constants::tools;
    use crate::llm::provider::ToolDefinition;

    #[expect(clippy::unnecessary_wraps, reason = "matches the optional ceiling lists under test")]
    fn names(items: &[&str]) -> Option<Vec<String>> {
        Some(items.iter().map(|item| (*item).to_string()).collect())
    }

    #[test]
    fn inactive_ceiling_permits_every_tool() {
        let ceiling = ParentToolCeiling::default();
        assert!(!ceiling.is_active());
        assert!(ceiling.permits(tools::APPLY_PATCH));
        assert!(ceiling.permits(tools::COMPUTER_USE));
    }

    #[test]
    fn runtime_allowlist_alone_bounds_children() {
        let mut ceiling = ParentToolCeiling::default();
        ceiling.set_runtime(names(&[tools::EXEC_COMMAND, tools::CODE_SEARCH]));
        assert!(ceiling.is_active());
        assert!(ceiling.permits(tools::EXEC_COMMAND));
        assert!(ceiling.permits(tools::CODE_SEARCH));
        assert!(!ceiling.permits(tools::APPLY_PATCH));
    }

    #[test]
    fn primary_agent_allowlist_alone_bounds_children() {
        let mut ceiling = ParentToolCeiling::default();
        ceiling.set_primary_agent(names(&[tools::WEB_FETCH]));
        assert!(ceiling.is_active());
        assert!(ceiling.permits(tools::WEB_FETCH));
        assert!(!ceiling.permits(tools::EXEC_COMMAND));
    }

    #[test]
    fn both_sources_intersect() {
        let mut ceiling = ParentToolCeiling::default();
        ceiling.set_runtime(names(&[tools::EXEC_COMMAND, tools::APPLY_PATCH]));
        ceiling.set_primary_agent(names(&[tools::EXEC_COMMAND, tools::WEB_FETCH]));
        assert!(ceiling.permits(tools::EXEC_COMMAND));
        assert!(!ceiling.permits(tools::APPLY_PATCH), "missing from primary-agent list");
        assert!(!ceiling.permits(tools::WEB_FETCH), "missing from runtime list");
    }

    #[test]
    fn workflow_tools_pass_but_computer_use_does_not() {
        let mut ceiling = ParentToolCeiling::default();
        ceiling.set_runtime(names(&[tools::EXEC_COMMAND]));
        for tool in [tools::TASK_TRACKER, tools::REQUEST_USER_INPUT, tools::AGENT] {
            assert!(ceiling.permits(tool), "{tool} is a workflow-coordination tool");
        }
        assert!(!ceiling.permits(tools::COMPUTER_USE));
    }

    #[test]
    fn empty_allowlist_denies_every_execution_tool() {
        let mut ceiling = ParentToolCeiling::default();
        ceiling.set_runtime(Some(Vec::new()));
        assert!(ceiling.is_active());
        assert!(!ceiling.permits(tools::EXEC_COMMAND));
        assert!(ceiling.permits(tools::TASK_TRACKER));
    }

    #[test]
    fn retain_permitted_caps_a_child_toolset_and_reports_drops() {
        let defs = |names: &[&str]| -> Vec<ToolDefinition> {
            names
                .iter()
                .map(|name| ToolDefinition::function((*name).to_string(), String::new(), serde_json::json!({})))
                .collect()
        };
        let child = [
            tools::EXEC_COMMAND,
            tools::APPLY_PATCH,
            tools::CODE_SEARCH,
            tools::TASK_TRACKER,
        ];

        let mut uncapped = defs(&child);
        assert!(ParentToolCeiling::default().retain_permitted(&mut uncapped).is_empty());
        assert_eq!(uncapped.len(), child.len(), "no ceiling keeps the spec toolset");

        let mut ceiling = ParentToolCeiling::default();
        ceiling.set_runtime(names(&[tools::EXEC_COMMAND, tools::CODE_SEARCH]));
        let mut capped = defs(&child);
        let dropped = ceiling.retain_permitted(&mut capped);
        let kept: Vec<&str> = capped.iter().map(ToolDefinition::function_name).collect();
        assert_eq!(kept, vec![tools::EXEC_COMMAND, tools::CODE_SEARCH, tools::TASK_TRACKER]);
        assert_eq!(dropped, vec![tools::APPLY_PATCH.to_string()]);
    }

    #[test]
    fn clearing_a_source_lifts_its_bound() {
        let mut ceiling = ParentToolCeiling::default();
        ceiling.set_runtime(names(&[tools::EXEC_COMMAND]));
        ceiling.set_runtime(None);
        assert!(!ceiling.is_active());
        assert!(ceiling.permits(tools::APPLY_PATCH));
    }
}
