//! Display surfaces that mirror the active primary agent.
//!
//! The runloop keeps its own copy of the active agent name in
//! `InlineHeaderContext::primary_agent`, and every queued input is tagged
//! from that copy. Dispatching a queued input re-selects its tagged agent, and
//! selecting the plan agent re-enters the planning workflow. A handoff that
//! only refreshes the TUI badge therefore leaves a stale tag behind that
//! silently reverts the session to its previous mode on the next queued
//! dispatch. Every agent switch publishes through this module so the header
//! copy, the badge, and (for harness switches) pending queue tags agree.

use std::collections::VecDeque;
use std::sync::Arc;

use vtcode_core::primary_agent::ActivePrimaryAgent;
use vtcode_ui::tui::app::{InlineHandle, InlineHeaderContext};

use crate::agent::runloop::unified::inline_events::{QueuedInput, retag_pending_primary_agent};
use crate::agent::runloop::unified::state::CtrlCState;

/// Mutable runloop surfaces a harness-driven agent switch must update.
pub(crate) struct PrimaryAgentDisplay<'a> {
    pub(crate) header_context: &'a mut InlineHeaderContext,
    pub(crate) queued_inputs: &'a mut VecDeque<QueuedInput>,
    /// Shared pending-steer registry: retag republication merges
    /// pending-steer rows instead of clobbering them.
    steer_state: Arc<CtrlCState>,
}

impl<'a> PrimaryAgentDisplay<'a> {
    pub(crate) fn new(
        header_context: &'a mut InlineHeaderContext,
        queued_inputs: &'a mut VecDeque<QueuedInput>,
        steer_state: &Arc<CtrlCState>,
    ) -> Self {
        Self {
            header_context,
            queued_inputs,
            steer_state: steer_state.clone(),
        }
    }

    /// Publish a harness-driven switch (plan approval, plan entry, approved
    /// plan boundary repair). The switch supersedes the agent captured on
    /// inputs queued before it, so pending entries are retagged to the new
    /// agent and dispatching them cannot revert the switch. Only entries
    /// captured under the replaced agent move; the header copy is read before
    /// it is overwritten because queued tags are taken from it.
    pub(crate) fn publish_harness_switch(&mut self, handle: &InlineHandle, active: &ActivePrimaryAgent) {
        let previous = self.header_context.primary_agent.clone().unwrap_or_default();
        publish_primary_agent_header(self.header_context, handle, active);
        if retag_pending_primary_agent(self.queued_inputs, &previous, &active.display_name) {
            self.steer_state
                .publish_merged_with_queue(handle, vtcode_ui::tui::queue::queue_snapshot(self.queued_inputs));
        }
    }
}

/// Update the runloop header copy and the TUI badge from the active agent.
///
/// Explicit user selections use this directly: they leave queued tags alone
/// because inputs the user queued earlier keep the agent they chose.
pub(crate) fn publish_primary_agent_header(
    header_context: &mut InlineHeaderContext,
    handle: &InlineHandle,
    active: &ActivePrimaryAgent,
) {
    publish_primary_agent_header_named(header_context, handle, &active.display_name, active.color.clone());
}

/// Publish an agent identity that is not (yet) an `ActivePrimaryAgent`: the
/// canonical Plan fallback when plan selection fails, and the `/plan off`
/// exit name. This is the single writer of the header copy and the badge, so
/// the two cannot drift. Blank colors are dropped.
pub(crate) fn publish_primary_agent_header_named(
    header_context: &mut InlineHeaderContext,
    handle: &InlineHandle,
    name: &str,
    color: Option<String>,
) {
    let color = color.filter(|color| !color.trim().is_empty());
    header_context.primary_agent = Some(name.to_owned());
    header_context.primary_agent_color = color.clone();
    handle.set_primary_agent(Some(name.to_owned()), color);
}

/// Publish the canonical Plan identity for the selection-failure fallback, so
/// the header copy that queued inputs are tagged from still reads Plan.
pub(crate) fn publish_plan_fallback_header(header_context: &mut InlineHeaderContext, handle: &InlineHandle) {
    publish_primary_agent_header_named(
        header_context,
        handle,
        crate::agent::runloop::unified::planning_workflow_state::PLAN_PRIMARY_AGENT_NAME,
        Some(vtcode_config::constants::ui::AGENT_COLOR_PLAN.to_string()),
    );
}

/// Whether a queued input's agent tag names an agent other than the active
/// one. Tags are display names ("Plan") while specs are keyed by identity
/// name ("plan"), so the comparison spans both, case-insensitively. Aliases
/// are deliberately excluded: tags are never created from them, and an alias
/// of the active agent may equal another agent's display name. A missing or
/// blank tag never requests a switch.
pub(crate) fn queued_agent_differs(active: &ActivePrimaryAgent, tag: Option<&str>) -> bool {
    let Some(tag) = tag.map(str::trim).filter(|tag| !tag.is_empty()) else {
        return false;
    };
    let matches = |candidate: &str| candidate.trim().eq_ignore_ascii_case(tag);
    !(matches(&active.identity.name) || matches(&active.display_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_config::{builtin_plan_agent, builtin_primary_build_agent};
    use vtcode_ui::tui::app::SubmittedInput;

    fn handle() -> InlineHandle {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        InlineHandle::new_for_tests(tx)
    }

    #[test]
    fn harness_switch_syncs_header_copy_and_retags_queued_inputs() {
        let plan = ActivePrimaryAgent::from_spec(&builtin_plan_agent());
        let mut build = ActivePrimaryAgent::from_spec(&builtin_primary_build_agent());
        build.color = Some("  ".to_string());
        let mut header = InlineHeaderContext {
            primary_agent: Some(plan.display_name.clone()),
            primary_agent_color: Some("magenta".to_string()),
            ..InlineHeaderContext::default()
        };
        let mut queued = VecDeque::from([
            QueuedInput::new(SubmittedInput::from("commit"), Some(plan.display_name.clone())),
            QueuedInput::new(SubmittedInput::from("review"), Some("duck".to_string())),
            QueuedInput::new(SubmittedInput::from("untagged"), None),
        ]);

        let steer_state = Arc::new(CtrlCState::new());
        PrimaryAgentDisplay::new(&mut header, &mut queued, &steer_state).publish_harness_switch(&handle(), &build);

        assert_eq!(header.primary_agent.as_deref(), Some(build.display_name.as_str()));
        assert_eq!(header.primary_agent_color, None, "blank colors must not leak into the header");
        let tags: Vec<_> = queued.iter().map(|entry| entry.primary_agent.as_deref()).collect();
        assert_eq!(
            tags,
            vec![Some(build.display_name.as_str()), Some("duck"), None],
            "only tags captured under the replaced agent follow the harness switch"
        );
        // The formerly "Plan"-tagged input must no longer ask to switch away.
        assert!(!queued_agent_differs(&build, queued[0].primary_agent.as_deref()));
    }

    #[test]
    fn user_header_publish_leaves_queue_untouched() {
        let build = ActivePrimaryAgent::from_spec(&builtin_primary_build_agent());
        let mut header = InlineHeaderContext::default();

        publish_primary_agent_header(&mut header, &handle(), &build);

        assert_eq!(header.primary_agent.as_deref(), Some(build.display_name.as_str()));
    }

    #[test]
    fn named_publish_updates_header_copy_and_drops_blank_colors() {
        let mut header = InlineHeaderContext {
            primary_agent: Some("Build".to_string()),
            primary_agent_color: Some("green".to_string()),
            ..InlineHeaderContext::default()
        };

        publish_primary_agent_header_named(&mut header, &handle(), "Custom", Some("   ".to_string()));
        assert_eq!(header.primary_agent.as_deref(), Some("Custom"));
        assert_eq!(header.primary_agent_color, None);

        publish_primary_agent_header_named(&mut header, &handle(), "Build", Some("green".to_string()));
        assert_eq!(header.primary_agent.as_deref(), Some("Build"));
        assert_eq!(header.primary_agent_color.as_deref(), Some("green"));
    }

    #[test]
    fn plan_fallback_header_keeps_queued_plan_tags_in_step() {
        let plan = ActivePrimaryAgent::from_spec(&builtin_plan_agent());
        let build = ActivePrimaryAgent::from_spec(&builtin_primary_build_agent());
        let mut header = InlineHeaderContext {
            primary_agent: Some(build.display_name.clone()),
            ..InlineHeaderContext::default()
        };

        publish_plan_fallback_header(&mut header, &handle());

        let tag = header.primary_agent.as_deref();
        assert!(tag.is_some(), "the header copy must be written, not just the badge");
        // A queued input tagged from the header copy must not ask to leave
        // Plan once the fallback is published, and must still differ from Build.
        assert!(!queued_agent_differs(&plan, tag));
        assert!(queued_agent_differs(&build, tag));
        assert!(header.primary_agent_color.is_some());
    }

    #[test]
    fn queued_agent_differs_spans_name_display_name_and_case() {
        let plan = ActivePrimaryAgent::from_spec(&builtin_plan_agent());
        let build = ActivePrimaryAgent::from_spec(&builtin_primary_build_agent());

        // Display-name tag against the same agent keyed by identity name.
        assert!(!queued_agent_differs(&plan, Some(&plan.display_name)));
        assert!(!queued_agent_differs(&plan, Some(&plan.identity.name.to_ascii_uppercase())));
        // A stale "Plan" tag against Build is a real switch request.
        assert!(queued_agent_differs(&build, Some(&plan.display_name)));
        assert!(queued_agent_differs(&plan, Some(&build.display_name)));
        // Aliases never match: tags are only created from display names.
        let mut aliased = build.clone();
        aliased.aliases = vec!["review".to_string()];
        assert!(queued_agent_differs(&aliased, Some("Review")));
        // Missing or blank tags never request a switch.
        assert!(!queued_agent_differs(&build, None));
        assert!(!queued_agent_differs(&build, Some("   ")));
    }
}
