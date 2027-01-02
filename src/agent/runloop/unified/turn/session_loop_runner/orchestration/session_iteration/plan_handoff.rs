//! Agent switches around the planning workflow.
//!
//! An approved plan must run under a write-capable agent, and a confirmed
//! planning entry under the plan agent. Every path here keeps the plan when a
//! switch fails, so the user can retry it.

use anyhow::Result;
use vtcode_commons::ui_protocol::ActivityState;
use vtcode_core::hooks::SessionEndReason;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use super::super::super::handoff::{
    append_approved_plan_execution_input, build_approved_plan_execution_prompt, report_plan_approval_selection_failure,
    select_approved_plan_execution_agent,
};
use super::super::super::plan_seed::load_active_plan_seed;
use super::super::super::support::force_reload_workspace_config_for_execution;
use super::super::super::turn_tail::{FinishedTurn, persist_turn_tail};
use super::{Phase, Session, TurnExit};
use crate::agent::runloop::unified::planning_workflow::{
    PlanExecutionContext, PlanExecutionTarget, complete_approved_plan_handoff, load_plan_text_for_approval,
    plan_approval_decision_for_target, resolve_plan_approval,
};
use crate::agent::runloop::unified::planning_workflow_state::PLAN_PRIMARY_AGENT_NAME;

/// Load the approved plan and close the planning workflow on it.
async fn complete_handoff(s: &mut Session<'_>, target: PlanExecutionTarget) -> Result<()> {
    let plan = load_plan_text_for_approval(&s.tool_registry).await?;
    complete_approved_plan_handoff(&s.tool_registry, &mut s.plan_session, &s.handle, plan, target)
        .await
        .map(|_| ())
}

/// Activate the write-capable agent for an approved plan, and say so when it
/// is not the requested one.
async fn select_execution_agent(s: &mut Session<'_>, requested: &str) -> Result<Result<String>> {
    let configured_default = s
        .vt_cfg
        .as_ref()
        .map(|cfg| cfg.default_primary_agent.as_str())
        .filter(|name| !name.trim().is_empty());
    let selected = select_approved_plan_execution_agent(
        &mut s.active_primary_agent,
        &s.tool_registry,
        &s.config.workspace,
        Some(requested),
        configured_default,
    )
    .await;
    if let Ok(agent) = &selected
        && agent != requested
    {
        tracing::warn!(
            target: "vtcode.planning_workflow",
            switch_path = "plan_approval",
            requested_agent = %requested,
            resolved_agent = %agent,
            "Approved plan requested a non-executable primary agent; using a write-capable agent"
        );
        s.renderer.line(
            MessageStyle::Info,
            &format!("Approved plan requires a write-capable agent; switching to {agent}."),
        )?;
    }
    Ok(selected)
}

/// Selection failure must stay recoverable, so an approved plan is not lost to
/// a session abort. The iteration may already have produced history, so
/// persist the turn tail instead of deferring it to the next turn.
async fn abandon_selection(
    s: &mut Session<'_>,
    requested: &str,
    error: &anyhow::Error,
    turn: FinishedTurn<'_>,
) -> Result<TurnExit> {
    let message = report_plan_approval_selection_failure(requested, error);
    s.renderer.line(MessageStyle::Error, &message)?;
    persist_turn_tail(s, turn).await;
    Ok(TurnExit::NextTurn)
}

async fn reload_config(s: &mut Session<'_>) -> Result<()> {
    if let Err(error) = force_reload_workspace_config_for_execution(
        &s.config.workspace,
        s.config,
        s.vt_cfg,
        &mut s.tool_registry,
        s.async_mcp_manager.as_deref(),
    )
    .await
    {
        tracing::warn!(%error, "Failed to reload workspace configuration before approved-plan execution");
        s.renderer
            .line(MessageStyle::Error, &format!("Failed to reload configuration: {error}"))?;
    }
    Ok(())
}

fn push_execution_directive(s: &mut Session<'_>, context: PlanExecutionContext, plan_seed: Option<&str>) {
    let directive = build_approved_plan_execution_prompt(context, plan_seed);
    s.runtime
        .state
        .messages_mut()
        .push(vtcode_core::llm::provider::Message::system(directive));
    s.handle.set_activity_state(ActivityState::Building);
}

/// Repair the execution boundary before a queued implementation turn.
///
/// The approval turn may have ended before the handoff state was fully applied
/// (for example after recovery or a stale primary-agent catalog). Repairing it
/// here keeps a read-only `plan` agent from surviving the approval and denying
/// the first shell or edit call.
pub(super) async fn restore_execution_boundary(s: &mut Session<'_>) -> Phase {
    if s.tool_registry.is_planning_active() {
        let target = PlanExecutionTarget::build(PlanExecutionContext::Current, s.skips_confirmations());
        if let Err(error) = complete_handoff(s, target).await {
            s.pending_approved_plan_execution_input = false;
            s.renderer
                .line(MessageStyle::Error, &format!("Approved-plan execution is blocked: {error}"))?;
            return Err(TurnExit::NextTurn);
        }
    }
    let current = s.active_primary_agent.active().name().to_string();
    if let Err(error) = select_execution_agent(s, &current).await? {
        s.pending_approved_plan_execution_input = false;
        return Err(abandon_selection(s, &current, &error, FinishedTurn::not_run()).await?);
    }
    reload_config(s).await?;
    s.sync_primary_agent().await?;
    s.publish_harness_switch();
    Ok(())
}

/// Retry text shared by the two ways an approval can fail before it is
/// resolved. Re-entry resets the planning session, so the still-open request
/// is carried across it: the plan stays approvable and retrying the selection
/// passes the idle-loop pending-approval gate instead of being ignored.
async fn retain_plan_for_retry(s: &mut Session<'_>, error: anyhow::Error) -> Result<TurnExit> {
    s.handle.set_activity_state(ActivityState::Idle);
    s.renderer.line(
        MessageStyle::Error,
        &format!("Approved-plan execution is blocked: {error}. The plan was retained; please retry approval."),
    )?;
    let pending = s.plan_session.take_pending_plan_approval();
    s.reenter_planning().await;
    if let Some(pending) = pending {
        s.plan_session.mark_plan_approval_pending(pending.thread_id, pending.turn_id);
    }
    Ok(TurnExit::NextTurn)
}

/// Report a fresh execution that could not start, and go back to planning.
async fn abandon_fresh_execution(s: &mut Session<'_>, message: &str) -> Result<TurnExit> {
    s.handle.set_activity_state(ActivityState::Idle);
    s.renderer.line(MessageStyle::Error, message)?;
    s.reenter_planning().await;
    Ok(TurnExit::NextTurn)
}

/// Turn a plan approved at the prompt into the implementation turn's input.
pub(super) async fn start_approved_plan(
    s: &mut Session<'_>,
    target: PlanExecutionTarget,
) -> Phase<(String, Option<usize>)> {
    if let Err(error) = complete_handoff(s, target).await {
        return Err(retain_plan_for_retry(s, error).await?);
    }
    resolve_plan_approval(
        &mut s.plan_session,
        s.harness_emitter.as_ref(),
        &s.turn_run_id.0,
        &s.turn_id,
        plan_approval_decision_for_target(target),
        false,
    );
    let fresh = target.execution_context == PlanExecutionContext::Fresh;
    if fresh {
        s.handle.set_activity_state(ActivityState::PreparingFreshExecutionThread);
    }
    let plan_seed = load_active_plan_seed(&s.tool_registry).await;
    if fresh && plan_seed.is_none() {
        let message = "Fresh execution could not start because the approved plan was not found. The plan was retained; type `implement` to review it again.";
        return Err(abandon_fresh_execution(s, message).await?);
    }
    let requested = target.agent_name();
    if let Err(error) = select_execution_agent(s, requested).await? {
        if !fresh {
            return Err(abandon_selection(s, requested, &error, FinishedTurn::not_run()).await?);
        }
        let message = format!("Fresh execution could not select a build agent: {error}");
        let exit = abandon_fresh_execution(s, &message).await?;
        persist_turn_tail(s, FinishedTurn::not_run()).await;
        return Err(exit);
    }
    reload_config(s).await?;
    if let Err(error) = s.sync_primary_agent().await {
        if fresh {
            let message = format!("Fresh execution could not restore the build runtime: {error}");
            return Err(abandon_fresh_execution(s, &message).await?);
        }
        tracing::error!(%error, "approved-plan runtime restoration failed");
        s.session_end_reason = SessionEndReason::Error;
        return Err(TurnExit::EndSession);
    }
    if fresh {
        s.handle.set_activity_state(ActivityState::RestoringApprovedPlan);
        s.reset_for_fresh_execution();
    }
    s.publish_harness_switch();
    s.set_skip_confirmations(target.skip_confirmations);
    if fresh {
        s.handle.set_activity_state(ActivityState::StartingBuild);
    }
    s.renderer.line(MessageStyle::Info, "Executing approved plan...")?;
    push_execution_directive(s, target.execution_context, plan_seed.as_deref());
    let (input, prompt_message_index) = append_approved_plan_execution_input(&mut s.runtime);
    Ok((input, Some(prompt_message_index)))
}

/// Apply the agent switch a finished turn asked for.
pub(super) async fn switch_agent_after_turn(
    s: &mut Session<'_>,
    target: Option<PlanExecutionTarget>,
    switch_primary_agent: Option<String>,
    turn: FinishedTurn<'_>,
) -> Phase {
    let requested = match (target, switch_primary_agent) {
        (Some(target), _) => target.agent_name().to_owned(),
        (None, Some(agent)) => agent,
        (None, None) => return Ok(()),
    };
    if target.is_none() && crate::agent::runloop::unified::turn::turn_loop::is_plan_entry_handoff(&requested) {
        // Planning stays active even when the switch fails.
        if s.select_agent_or_warn(PLAN_PRIMARY_AGENT_NAME).await? {
            s.publish_harness_switch();
            s.persist_primary_agent();
        }
        return Ok(());
    }
    let agent = match select_execution_agent(s, &requested).await? {
        Ok(agent) => agent,
        Err(error) => {
            s.persist_primary_agent();
            return Err(abandon_selection(s, &requested, &error, turn).await?);
        }
    };
    // The approval choice, rather than the destination agent name, owns
    // confirmation policy. This keeps a manual Execute/Switch Build handoff
    // prompting even if an earlier agent or fallback happens to be named `auto`.
    s.set_skip_confirmations(target.is_some_and(|target| target.skip_confirmations));
    if let Err(error) = s.sync_primary_agent().await {
        tracing::error!(
            target: "vtcode.planning_workflow",
            switch_path = "plan_approval",
            %agent,
            %error,
            "Approved-plan runtime sync failed; plan remains approved and can be retried"
        );
        s.renderer
            .line(MessageStyle::Error, &format!("Approved plan is ready, but mode switch failed: {error}"))?;
    }
    s.publish_harness_switch();
    tracing::info!(
        target: "vtcode.planning_workflow",
        switch_path = "plan_approval",
        %agent,
        "Switched primary agent after plan approval"
    );
    s.persist_primary_agent();
    Ok(())
}

/// Queue the implementation turn for a plan approved inside the last turn.
pub(super) async fn queue_approved_plan(
    s: &mut Session<'_>,
    target: Option<PlanExecutionTarget>,
    agent_switched: bool,
) -> Phase {
    if !agent_switched {
        s.set_skip_confirmations(target.is_some_and(|target| target.skip_confirmations));
    }
    let context = target.map_or(PlanExecutionContext::Current, |target| target.execution_context);
    let fresh = context == PlanExecutionContext::Fresh;
    if fresh {
        s.handle.set_activity_state(ActivityState::PreparingFreshExecutionThread);
    }
    let plan_seed = load_active_plan_seed(&s.tool_registry).await;
    if fresh {
        if plan_seed.is_none() {
            s.handle.set_activity_state(ActivityState::Idle);
            s.renderer.line(
                MessageStyle::Error,
                "Fresh execution could not start because the approved plan was not found. The plan was retained; please retry approval.",
            )?;
            return Err(TurnExit::NextTurn);
        }
        s.handle.set_activity_state(ActivityState::RestoringApprovedPlan);
        s.reset_for_fresh_execution();
        s.handle.set_activity_state(ActivityState::StartingBuild);
    }
    s.approved_plan_execution_turn = true;
    s.pending_approved_plan_execution_input = true;
    push_execution_directive(s, context, plan_seed.as_deref());
    s.persist_primary_agent();
    Ok(())
}
