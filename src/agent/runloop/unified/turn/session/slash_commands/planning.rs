use anyhow::Result;
use vtcode_core::core::interfaces::session::PlanningEntrySource;
use vtcode_core::exec::events::PlanApprovalDecision;
use vtcode_core::utils::dot_config::load_workspace_trust_level;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use crate::agent::runloop::slash_commands::PlanAction;
use crate::agent::runloop::unified::planning_workflow::{self, PlanningFinishReason};
use crate::agent::runloop::unified::planning_workflow_state::{
    PLAN_PRIMARY_AGENT_NAME, plan_exit_header_name, render_planning_workflow_next_step_hint,
    transition_to_planning_workflow,
};
use crate::agent::runloop::unified::state::should_enforce_safe_mode_prompts;
use crate::agent::runloop::unified::turn::primary_agent_display::{
    publish_plan_fallback_header, publish_primary_agent_header_named,
};

use super::{Session, SlashCommandControl};

pub(super) async fn handle_plan(s: &mut Session<'_>, action: PlanAction) -> Result<SlashCommandControl> {
    let was_active = s.tool_registry.is_planning_active();
    let prompt = match action {
        PlanAction::Toggle => return set_planning(s, !was_active, false).await,
        PlanAction::Stop => return set_planning(s, false, false).await,
        PlanAction::Start { prompt } => prompt,
    };
    set_planning(s, true, true).await?;
    let Some(prompt) = prompt else {
        return Ok(SlashCommandControl::Continue);
    };
    if was_active {
        restart_planning(s).await?;
    }
    s.plan_session.suppress_next_planning_exit();
    Ok(SlashCommandControl::SubmitPrompt(prompt))
}

/// A new task prompt drops the plan that is open and starts over.
async fn restart_planning(s: &mut Session<'_>) -> Result<()> {
    let previous_agent = s.plan_session.previous_primary_agent().map(str::to_owned);
    let fallback_agent = s.plan_session.fallback_primary_agent().map(str::to_owned);
    planning_workflow::resolve_plan_approval(
        &mut s.plan_session,
        s.harness_emitter.as_ref(),
        &s.turn_run_id.0,
        &s.turn_run_id.0,
        PlanApprovalDecision::Cancel,
        false,
    );
    planning_workflow::clear_stale_planning_recovery_directives(s.runtime.state.messages_mut());
    transition_to_planning_workflow(
        &s.tool_registry,
        &mut s.session_stats,
        &mut s.plan_session,
        &s.handle,
        PlanningEntrySource::UserRequest,
        previous_agent,
        fallback_agent,
        true,
        true,
    )
    .await;
    if let Some(emitter) = s.harness_emitter.as_ref() {
        let checkpoint = planning_workflow::recovery_state::checkpoint_event(
            &s.plan_session.recovery,
            &s.turn_run_id.0,
            "planning-input",
        );
        emitter.persist_checkpoint(&checkpoint).await?;
    }
    Ok(())
}

/// `explicit` marks a start the user asked for, not a toggle.
pub(super) async fn set_planning(s: &mut Session<'_>, new_state: bool, explicit: bool) -> Result<SlashCommandControl> {
    let current = s.tool_registry.is_planning_active();
    if new_state == current {
        if current && explicit {
            s.plan_session.mark_explicit_plan_request();
        }
        sync_workspace_trust_prompt_policy(s).await?;
        s.renderer.line(
            MessageStyle::Info,
            if current {
                "Planning workflow is already active."
            } else {
                "Planning workflow is already inactive."
            },
        )?;
        return Ok(SlashCommandControl::Continue);
    }

    if new_state {
        // Capture the execution agent before the plan switch so `/plan off`
        // can restore it. After selection the active agent is `plan`.
        let previous = s.active_primary_agent.active().name().to_string();
        s.select_agent_or_warn(PLAN_PRIMARY_AGENT_NAME).await?;
        refresh_header_from_active_agent(s);
        transition_to_planning_workflow(
            &s.tool_registry,
            &mut s.session_stats,
            &mut s.plan_session,
            &s.handle,
            PlanningEntrySource::UserRequest,
            Some(previous),
            s.vt_cfg.as_ref().map(|cfg| cfg.default_primary_agent.clone()),
            true,
            true,
        )
        .await;
        // A successful selection already published the plan agent's own
        // name and color to the badge and the header copy; only the
        // selection-failure fallback needs the canonical Plan badge.
        if !s
            .active_primary_agent
            .active()
            .identity
            .name
            .eq_ignore_ascii_case(PLAN_PRIMARY_AGENT_NAME)
        {
            publish_plan_fallback_header(&mut s.header_context, &s.handle);
        }
        sync_workspace_trust_prompt_policy(s).await?;
        s.renderer.line(MessageStyle::Info, "Planning workflow started")?;
        // No researching indicator here: no planning request exists yet. The
        // indicator is rendered once per planning turn when work starts.
        s.renderer
            .line(MessageStyle::Output, "  The agent will focus on analysis and planning with a structured plan.")?;
        s.renderer.line(
            MessageStyle::Output,
            "  Mutating tools are blocked; optional plan-file writes under `.vtcode/plans/` (or an explicit custom plan path) remain allowed.",
        )?;
        s.renderer.line(MessageStyle::Output, "")?;
        s.renderer.line(
            MessageStyle::Info,
            "Allowed tools: exec_command for shell inspection, code_search for a focused literal query with bounded filters, apply_patch for allowed plan file edits, request_user_input for planning interview prompts",
        )?;
        render_planning_workflow_next_step_hint(&mut s.renderer)?;
    } else {
        // Capture restore target before `exit()` clears planning session state.
        let restore_agent = s.plan_session.restore_agent_after_planning().map(str::to_owned);
        planning_workflow::resolve_plan_approval(
            &mut s.plan_session,
            s.harness_emitter.as_ref(),
            &s.turn_run_id.0,
            &s.turn_run_id.0,
            PlanApprovalDecision::Cancel,
            false,
        );
        let removed = planning_workflow::clear_stale_recovery_directives_for_execution(s.runtime.state.messages_mut());
        if removed > 0 {
            tracing::info!(removed, "Cleared stale recovery directives when planning workflow was disabled");
        }
        planning_workflow::finish_planning_workflow(
            &s.tool_registry,
            &mut s.plan_session,
            &s.handle,
            PlanningFinishReason::Cancelled,
        )
        .await?;
        if let Some(agent) = restore_agent.clone() {
            s.select_agent_or_warn(&agent).await?;
        }
        // Always rewrite the header from the exit name so a Plan badge cannot
        // stick after a no-op restore or a failed agent selection.
        let active_display = s.active_primary_agent.active().display_name.clone();
        let exit_name = plan_exit_header_name(restore_agent.as_deref(), &active_display).to_owned();
        let color = s.active_primary_agent.active().color.clone();
        publish_primary_agent_header_named(&mut s.header_context, &s.handle, &exit_name, color);
        tracing::info!(
            target: "vtcode.planning_workflow",
            switch_path = "plan_exit",
            restored_agent = ?restore_agent,
            header_agent = %exit_name,
            "Planning workflow finished via /plan off"
        );
        sync_workspace_trust_prompt_policy(s).await?;
        s.renderer.line(MessageStyle::Info, "Planning workflow finished")?;
        s.renderer.line(
            MessageStyle::Output,
            "  Mutating tools (edits, commands, tests) are now allowed, subject to normal permissions.",
        )?;
    }

    Ok(SlashCommandControl::Continue)
}

fn refresh_header_from_active_agent(s: &mut Session<'_>) {
    // `/plan` is an explicit user choice: sync the header copy that queued
    // inputs are tagged from, but leave already-queued tags alone.
    crate::agent::runloop::unified::turn::primary_agent_display::publish_primary_agent_header(
        &mut s.header_context,
        &s.handle,
        s.active_primary_agent.active(),
    );
}

async fn sync_workspace_trust_prompt_policy(s: &mut Session<'_>) -> Result<()> {
    let workspace_trust_level = match s.session_bootstrap.acp_workspace_trust {
        Some(level) => Some(level.to_workspace_trust_level()),
        None => load_workspace_trust_level(&s.config.workspace).await?,
    };
    let enforce_safe_mode_prompts = should_enforce_safe_mode_prompts(s.full_auto, false, workspace_trust_level);
    s.tool_registry.set_enforce_safe_mode_prompts(enforce_safe_mode_prompts).await;
    Ok(())
}
