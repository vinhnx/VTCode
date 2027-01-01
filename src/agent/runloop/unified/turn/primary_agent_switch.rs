//! Switches of the active primary agent that the user asks for.

use anyhow::Result;
use vtcode_config::SubagentSpec;
use vtcode_config::core::permissions::PermissionDefault;
use vtcode_core::core::interfaces::session::PlanningEntrySource;
use vtcode_core::exec::events::PlanApprovalDecision;
use vtcode_core::primary_agent::ActivePrimaryAgent;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use super::Session;
use super::primary_agent_display::{publish_primary_agent_header, queued_agent_differs};
use super::primary_agent_runtime::{apply_primary_agent_tool_policy_overrides, load_primary_agent_specs};
use crate::agent::runloop::unified::planning_workflow::{
    PlanningFinishReason, clear_stale_recovery_directives_for_execution, finish_planning_workflow,
    resolve_plan_approval,
};
use crate::agent::runloop::unified::planning_workflow_state::transition_to_planning_workflow;
use crate::startup::{auto_grant_tui_full_auto_workspace_trust, ensure_full_auto_workspace_trust};

const PLAN_AGENT: &str = "plan";
/// Agents first in the cycle. Custom agents follow by name.
const CYCLE_ORDER: [&str; 4] = ["build", "duck", PLAN_AGENT, "auto"];

pub(crate) async fn cycle_primary_agent(s: &mut Session<'_>) -> Result<()> {
    let Some(specs) = load_specs_or_report(s).await? else {
        return Ok(());
    };
    match next_agent_name(s.active_primary_agent.active(), &specs) {
        Some(name) => select_primary_agent(s, Some(&name)).await,
        None => s.renderer.line(MessageStyle::Error, "No primary agents are available."),
    }
}

/// Go to the agent a queued input was written for.
///
/// Re-select only when the tag names a different agent: a matching tag ("Plan"
/// vs identity "plan") must not re-run selection, which re-enters planning for
/// the plan agent and re-syncs the runtime. A matching non-plan tag still closes
/// a half-switched planning state (planning active under an execution agent,
/// e.g. after a cancelled mid-turn `start_planning`), as re-selection did.
pub(crate) async fn select_queued_agent(s: &mut Session<'_>, tag: Option<&str>) -> Result<()> {
    let active = s.active_primary_agent.active();
    if queued_agent_differs(active, tag) {
        select_primary_agent(s, tag).await
    } else if tag.is_some() && !is_plan(active.name()) {
        leave_planning(s).await
    } else {
        Ok(())
    }
}

/// Make `name` the active agent, or the default agent without a name.
pub(crate) async fn select_primary_agent(s: &mut Session<'_>, name: Option<&str>) -> Result<()> {
    let Some(specs) = load_specs_or_report(s).await? else {
        return Ok(());
    };

    // Check workspace trust BEFORE switching to avoid the switch-then-revert
    // flicker that corrupts the TUI display.
    if name.is_some_and(|name| needs_trust(&specs, name)) {
        auto_grant_tui_full_auto_workspace_trust(&s.config.workspace).await?;
        if !ensure_full_auto_workspace_trust(&s.config.workspace).await? {
            return s
                .renderer
                .line(MessageStyle::Warning, "Workspace trust required for auto agent. Keeping previous agent.");
        }
    }

    let previous = s.active_primary_agent.active().name().to_string();
    if let Some(name) = name {
        if s.active_primary_agent.select_from_specs(&specs, name).is_err() {
            return s
                .renderer
                .line(MessageStyle::Error, &format!("Unknown primary agent '{name}'."));
        }
    } else {
        s.active_primary_agent.reset_to_default_from_specs(&specs);
    }

    // Closing the planning gate can fail. Before that the new agent gets its own
    // tool policy, so a failure never leaves it with the previous agent's.
    // Runtime changes come after it, so they cannot leave a dangling approval.
    let plan = is_plan(s.active_primary_agent.active().name());
    apply_primary_agent_tool_policy_overrides(&s.tool_registry, s.active_primary_agent.active()).await;
    if !plan {
        leave_planning(s).await?;
    }
    s.sync_primary_agent().await?;
    publish_primary_agent_header(&mut s.header_context, &s.handle, s.active_primary_agent.active());
    // No researching indicator here: no request exists yet; the turn start
    // renders it.
    if plan && !s.tool_registry.is_planning_active() {
        transition_to_planning_workflow(
            &s.tool_registry,
            &mut s.session_stats,
            &mut s.plan_session,
            &s.handle,
            PlanningEntrySource::AgentSelection,
            Some(previous),
            s.vt_cfg.as_ref().map(|cfg| cfg.default_primary_agent.clone()),
            true,
            true,
        )
        .await;
    }
    Ok(())
}

async fn leave_planning(s: &mut Session<'_>) -> Result<()> {
    let removed = clear_stale_recovery_directives_for_execution(s.runtime.state.messages_mut());
    if removed > 0 {
        tracing::info!(removed, "Cleared stale recovery directives during execution-agent switch");
    }
    if !s.tool_registry.is_planning_active() {
        return Ok(());
    }
    resolve_plan_approval(
        &mut s.plan_session,
        s.harness_emitter.as_ref(),
        &s.turn_run_id.0,
        &s.turn_run_id.0,
        PlanApprovalDecision::Cancel,
        false,
    );
    finish_planning_workflow(&s.tool_registry, &mut s.plan_session, &s.handle, PlanningFinishReason::Cancelled).await?;
    Ok(())
}

async fn load_specs_or_report(s: &mut Session<'_>) -> Result<Option<Vec<SubagentSpec>>> {
    match load_primary_agent_specs(&s.tool_registry, &s.config.workspace).await {
        Ok(specs) => Ok(Some(specs)),
        Err(err) => {
            s.renderer
                .line(MessageStyle::Error, &format!("Failed to discover primary agents: {err}"))?;
            Ok(None)
        }
    }
}

fn is_plan(name: &str) -> bool {
    name.eq_ignore_ascii_case(PLAN_AGENT)
}

fn next_agent_name(active: &ActivePrimaryAgent, specs: &[SubagentSpec]) -> Option<String> {
    let mut names = cycle_names(specs);
    let next = names
        .iter()
        .position(|name| *name == active.identity.name)
        .map_or(0, |index| index + 1);
    (!names.is_empty()).then(|| names.swap_remove(next % names.len()))
}

fn cycle_names(specs: &[SubagentSpec]) -> Vec<String> {
    let mut names: Vec<_> = specs
        .iter()
        .filter(|spec| spec.is_primary())
        .map(|spec| spec.name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    names.sort_by_cached_key(|name| {
        let name = name.to_ascii_lowercase();
        let rank = CYCLE_ORDER.iter().position(|builtin| *builtin == name);
        (rank.unwrap_or(CYCLE_ORDER.len()), name)
    });
    names.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    names
}

/// Agents with automatic permissions need full-auto trust in the workspace.
fn needs_trust(specs: &[SubagentSpec], name: &str) -> bool {
    specs
        .iter()
        .any(|spec| spec.name.eq_ignore_ascii_case(name) && spec.permissions.default == PermissionDefault::Auto)
}

#[cfg(test)]
mod tests;
