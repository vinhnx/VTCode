use anyhow::Context;
use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;

use vtcode_config::models::{ModelId, Provider};
use vtcode_core::config::EditorToolConfig;
use vtcode_core::config::constants::tools as tool_names;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::core::threads::ArchivedSessionIntent;
use vtcode_core::llm::ModelResolver;
use vtcode_core::llm::provider as uni;
use vtcode_core::scheduler::{DurableTaskStore, SchedulerDaemon};
use vtcode_core::tools::continuation::{PtyContinuationArgs, ReadChunkContinuationArgs};
use vtcode_core::tools::tool_intent::{VERIFIER_SHELL_FORM_NOTE, verifier_reference};
use vtcode_tui_runtime::terminal_setup::terminal_app::{EditorLaunchConfig, TerminalAppLauncher};
use vtcode_tui_runtime::ui::theme;
use vtcode_tui_runtime::ui::{inline_theme_from_core_styles, to_tui_appearance, to_tui_fullscreen};
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{ContentPart as UiContentPart, SubmittedInput};

use crate::agent::runloop::prompt::refine_and_enrich_prompt;
use crate::agent::runloop::unified::async_mcp_manager::{AsyncMcpManager, approval_policy_from_human_in_the_loop};
use crate::agent::runloop::unified::external_editor::run_blocking_with_event_loop_suspended;
use crate::agent::runloop::unified::inline_events::InlineLoopAction;
use crate::agent::runloop::unified::interactive_features::{PromptSuggestionSource, generate_inline_prompt_suggestion};
use crate::agent::runloop::unified::turn::primary_agent_runtime::{
    PrimaryAgentRuntimeSyncContext, apply_primary_agent_tool_policy_overrides,
    load_primary_agent_specs as load_primary_agent_specs_for_runtime,
    sync_primary_agent_runtime as sync_primary_agent_runtime_context,
};
use crate::startup::{auto_grant_tui_full_auto_workspace_trust, ensure_full_auto_workspace_trust};

use crate::agent::runloop::unified::planning_workflow::PlanningFinishReason;
use crate::agent::runloop::unified::planning_workflow_state::transition_to_planning_workflow;
use crate::agent::runloop::welcome::SessionBootstrap;
use vtcode_core::core::interfaces::session::PlanningEntrySource;

use super::super::interaction_loop::{InteractionLoopContext, InteractionOutcome, InteractionState};

const FALLBACK_ARGS_PREVIEW_LIMIT: usize = 240;
const TOOL_OUTPUT_SCROLLBACK_EXIT_HINT: &str = "[Native tool-output view. Press Esc or q to return to fullscreen.]";

#[derive(Debug, Deserialize)]
struct ToolErrorPayloadHint {
    #[serde(default)]
    fallback_tool: Option<String>,
    #[serde(default)]
    fallback_tool_args: Option<Value>,
    #[serde(default)]
    is_recoverable: Option<bool>,
}

mod editor_config;
mod image_input;
mod recovery;

pub(super) use editor_config::{
    launch_input_editor_with_draft, open_tool_output_in_editor, open_tool_output_scrollback,
};
pub(in crate::agent::runloop::unified::turn) use image_input::selected_model_supports_image_input;
pub(super) use image_input::submitted_images_are_unsupported;
pub(super) use recovery::{
    fallback_args_preview, stalled_follow_up_recovery_prompt, stalled_verification_resume_directive,
};
mod message_content;
pub(super) use message_content::build_user_message_content;
use message_content::handle_inline_prompt_suggestion_request;
#[cfg(test)]
use message_content::{
    append_agent_reference_metadata, append_file_reference_metadata, append_submitted_attachments,
    build_file_reference_metadata, supports_native_openai_file_inputs,
};

/// Publish non-draining progress snapshots for detached/background commands
/// so their transcript card follows the child as output arrives.
pub(super) fn emit_detached_exec_progress(ctx: &InteractionLoopContext<'_>) {
    let Some(emitter) = ctx.harness_emitter else {
        return;
    };
    for update in ctx.tool_registry.exec_session_manager().drain_detached_progress_updates() {
        let _ = emitter.emit_detached_exec_progress(update.session_id.as_str(), update.preview);
    }
}

pub(super) enum InlineLoopActionResolution {
    ContinueLoop,
    Submit(SubmittedInput),
    SubmitPrompt(SubmittedInput),
    Outcome(InteractionOutcome),
}

pub(super) fn extract_recent_follow_up_hint(history: &[uni::Message]) -> Option<(String, Value)> {
    let mut saw_trailing_tool = false;
    for message in history.iter().rev().take(60) {
        if message.is_tool_response() {
            saw_trailing_tool = true;
        } else if message.role == uni::MessageRole::System {
            continue;
        } else {
            break;
        }

        if !message.is_tool_response() {
            continue;
        }

        let content = message.get_text_content();
        let Some(parsed) = serde_json::from_str::<Value>(content.as_ref()).ok() else {
            continue;
        };
        let Some(obj) = parsed.as_object() else {
            continue;
        };

        if let Some(next_continue) = obj.get("next_continue_args").and_then(PtyContinuationArgs::from_value) {
            return Some((
                tool_names::WRITE_STDIN.to_string(),
                json!({
                    "session_id": next_continue.session_id,
                    "chars": ""
                }),
            ));
        }

        if let Some(next_read) = obj.get("next_read_args").and_then(ReadChunkContinuationArgs::from_value) {
            return Some((
                tool_names::UNIFIED_FILE.to_string(),
                json!({
                    "action": "read",
                    "path": next_read.path,
                    "offset": next_read.offset,
                    "limit": next_read.limit
                }),
            ));
        }

        let content_ref: &str = content.as_ref();
        if content_ref.contains("\"fallback_tool\"") && content_ref.contains("\"fallback_tool_args\"") {
            let Some(parsed) = serde_json::from_str::<ToolErrorPayloadHint>(content_ref).ok() else {
                continue;
            };
            let Some(fallback_tool) = parsed.fallback_tool else {
                continue;
            };
            let Some(fallback_args) = parsed.fallback_tool_args else {
                continue;
            };
            if parsed.is_recoverable == Some(false) {
                continue;
            }
            return Some((fallback_tool, fallback_args));
        }
    }

    if saw_trailing_tool {
        tracing::debug!("No continuation hint found in trailing tool responses");
    }

    None
}

pub(super) fn replace_submitted_input_text(input: &mut SubmittedInput, text: String) {
    input.text = text;
}

pub(super) fn apply_live_theme_and_appearance(
    handle: &vtcode_ui::tui::app::InlineHandle,
    cfg: &VTCodeConfig,
    session_bootstrap: &SessionBootstrap,
) {
    let color_config = theme::ColorAccessibilityConfig {
        minimum_contrast: cfg.ui.effective_minimum_contrast(),
        bold_is_bright: cfg.ui.bold_is_bright,
        safe_colors_only: cfg.ui.safe_colors_only,
    };
    theme::set_color_accessibility_config(color_config);

    let selected = cfg.agent.theme.trim();
    let selected = if selected.is_empty() {
        theme::DEFAULT_THEME_ID
    } else {
        selected
    };
    if let Err(err) = theme::set_active_theme(selected) {
        tracing::warn!(
            theme = selected,
            error = %err,
            "Failed to activate configured theme; falling back to default"
        );
        let _ = theme::set_active_theme(theme::DEFAULT_THEME_ID);
    }

    let styles = theme::active_styles();
    handle.set_theme(inline_theme_from_core_styles(&styles));
    handle.set_appearance(to_tui_appearance(cfg));
    handle.program_status(vtcode_commons::program_status::ProgramStatusUpdate::Configure {
        enabled: cfg.ui.program_status.enabled,
    });
    handle.program_resume(vtcode_commons::program_resume::ProgramResumeUpdate::Configure {
        enabled: cfg.ui.program_resume.enabled,
    });
    handle.set_fullscreen_interaction(to_tui_fullscreen(cfg));
    handle.set_key_bindings(session_bootstrap.effective_key_bindings(cfg));
    crate::agent::runloop::unified::palettes::apply_prompt_style(handle);
    handle.force_redraw();
}

fn sync_mcp_approval_policy(async_mcp_manager: Option<&AsyncMcpManager>, vt_cfg: Option<&VTCodeConfig>) {
    let (Some(mcp_manager), Some(cfg)) = (async_mcp_manager, vt_cfg) else {
        return;
    };
    let desired_policy = approval_policy_from_human_in_the_loop(cfg.security.human_in_the_loop);
    if mcp_manager.approval_policy() != desired_policy {
        mcp_manager.set_approval_policy(desired_policy);
    }
}

pub(super) fn sync_mcp_approval_policy_for_context(ctx: &InteractionLoopContext<'_>) {
    sync_mcp_approval_policy(ctx.async_mcp_manager.as_deref(), ctx.vt_cfg.as_ref());
}

pub(super) fn scheduler_enabled(ctx: &InteractionLoopContext<'_>) -> bool {
    let enabled = ctx
        .vt_cfg
        .as_ref()
        .map(|cfg| cfg.automation.scheduled_tasks.enabled)
        .unwrap_or(false);
    vtcode_core::scheduler::scheduled_tasks_enabled(enabled)
}

pub(super) fn build_durable_scheduler_daemon() -> Result<SchedulerDaemon> {
    let store = DurableTaskStore::new_default()?;
    let executable = std::env::current_exe()?;
    Ok(SchedulerDaemon::new(store, executable))
}

async fn try_resume_archived_session(
    renderer: &mut vtcode_tui_runtime::utils::ansi::AnsiRenderer,
    session_id: &str,
    intent: ArchivedSessionIntent,
    loading_message: &str,
    success_message: &str,
) -> Result<Option<InteractionOutcome>> {
    renderer.line(MessageStyle::Info, &format!("{loading_message}: {session_id}"))?;

    match crate::agent::agents::load_resume_session(session_id, intent).await {
        Ok(Some(resume)) => {
            renderer.line(MessageStyle::Info, &format!("{success_message}: {session_id}"))?;
            Ok(Some(InteractionOutcome::Resume { resume_session: Box::new(resume) }))
        }
        Ok(None) => {
            renderer.line(MessageStyle::Error, &format!("Session not found: {session_id}"))?;
            Ok(None)
        }
        Err(err) => {
            renderer.line(MessageStyle::Error, &format!("Failed to load session: {err}"))?;
            Ok(None)
        }
    }
}

pub(super) async fn resolve_inline_loop_action(
    ctx: &mut InteractionLoopContext<'_>,
    state: &mut InteractionState<'_>,
    inline_action: InlineLoopAction,
) -> Result<InlineLoopActionResolution> {
    let resolution = match inline_action {
        InlineLoopAction::Continue => InlineLoopActionResolution::ContinueLoop,
        InlineLoopAction::Submit(text) => InlineLoopActionResolution::Submit(text),
        InlineLoopAction::SubmitPrompt(text) => InlineLoopActionResolution::SubmitPrompt(text),
        InlineLoopAction::SubmitQueued(queued) => {
            // Re-select only when the tag names a different agent: a matching
            // tag ("Plan" vs identity "plan") must not re-run selection, which
            // re-enters planning for the plan agent and re-syncs the runtime.
            // A matching non-plan tag still closes a half-switched planning
            // state (planning active under an execution agent, e.g. after a
            // cancelled mid-turn `start_planning`), as re-selection did.
            use crate::agent::runloop::unified::turn::primary_agent_display::queued_agent_differs;
            match queued.primary_agent {
                Some(tag) if queued_agent_differs(ctx.active_primary_agent.active(), Some(&tag)) => {
                    handle_select_primary_agent(ctx, state, Some(tag)).await?;
                }
                Some(_) if !ctx.active_primary_agent.active().name().eq_ignore_ascii_case("plan") => {
                    leave_planning_for_execution(ctx).await?;
                }
                _ => {}
            }
            InlineLoopActionResolution::Submit(queued.input)
        }
        InlineLoopAction::CyclePrimaryAgent => {
            handle_cycle_primary_agent(ctx, state).await?;
            InlineLoopActionResolution::ContinueLoop
        }
        InlineLoopAction::CyclePrimaryAgentPrevious => {
            handle_cycle_primary_agent_previous(ctx, state).await?;
            InlineLoopActionResolution::ContinueLoop
        }
        InlineLoopAction::SelectPrimaryAgent { name } => {
            handle_select_primary_agent(ctx, state, name).await?;
            InlineLoopActionResolution::ContinueLoop
        }
        InlineLoopAction::RequestInlinePromptSuggestion(draft) => {
            handle_inline_prompt_suggestion_request(ctx, state, &draft).await?;
            InlineLoopActionResolution::ContinueLoop
        }
        InlineLoopAction::OpenToolOutputInEditor(text) => {
            open_tool_output_in_editor(ctx, text).await?;
            InlineLoopActionResolution::ContinueLoop
        }
        InlineLoopAction::OpenToolOutputScrollback(text) => {
            open_tool_output_scrollback(ctx, text).await?;
            InlineLoopActionResolution::ContinueLoop
        }
        InlineLoopAction::Exit(reason) => InlineLoopActionResolution::Outcome(InteractionOutcome::Exit { reason }),
        InlineLoopAction::ConfirmQuit(assessment) => {
            // The driver resolves quit intents with the live session;
            // reaching here means a non-driver producer emitted one.
            // Guard identically rather than exiting unconfirmed.
            let decision = crate::agent::runloop::unified::quit_guard::run_quit_guard(
                ctx.handle,
                ctx.session,
                ctx.renderer,
                ctx.ctrl_c_state,
                ctx.ctrl_c_notify,
                assessment,
            )
            .await?;
            match decision {
                crate::agent::runloop::unified::quit_guard::QuitDecision::Quit => {
                    InlineLoopActionResolution::Outcome(InteractionOutcome::Exit {
                        reason: vtcode_core::hooks::SessionEndReason::Exit,
                    })
                }
                crate::agent::runloop::unified::quit_guard::QuitDecision::Stay => {
                    InlineLoopActionResolution::ContinueLoop
                }
            }
        }
        InlineLoopAction::PlanApproved { target } => {
            // The approval overlay is answered inside the turn loop. A plan
            // selection reaching the idle loop is only valid while a published
            // plan still awaits a decision (e.g. a host approval card for a
            // headless plan). After Cancel/Revise resolved the request, a late
            // or duplicate selection must not run the execution handoff, which
            // would silently leave planning and start an approved-plan turn.
            if !ctx.plan_session.has_pending_plan_approval() {
                tracing::warn!(
                    target: "vtcode.planning_workflow",
                    destination = ?target.destination,
                    "Ignoring plan approval selection with no pending plan approval"
                );
                ctx.renderer.line(
                    MessageStyle::Info,
                    "No plan is awaiting approval; ignoring the selection. Type `implement` to review the plan again.",
                )?;
                return Ok(InlineLoopActionResolution::ContinueLoop);
            }
            let message = match target.execution_context {
                crate::agent::runloop::unified::planning_workflow::PlanExecutionContext::Current => {
                    "Plan approved. Starting execution in the current context."
                }
                crate::agent::runloop::unified::planning_workflow::PlanExecutionContext::Fresh => {
                    "Plan approved. Preparing a fresh execution thread."
                }
            };
            ctx.renderer.line(MessageStyle::Info, message)?;
            InlineLoopActionResolution::Outcome(InteractionOutcome::PlanApproved { target })
        }
        InlineLoopAction::PlanEditRequested => {
            // Choosing to revise resolves the published request, closing the
            // approval gate above so a later stale selection cannot start
            // execution for the plan the user asked to change.
            crate::agent::runloop::unified::planning_workflow::resolve_plan_approval(
                ctx.plan_session,
                ctx.harness_emitter,
                ctx.thread_id,
                ctx.thread_id,
                vtcode_core::exec::events::PlanApprovalDecision::Revise,
                false,
            );
            ctx.renderer
                .line(MessageStyle::Info, "Continuing the planning workflow. Refine the plan before execution.")?;
            InlineLoopActionResolution::ContinueLoop
        }
        InlineLoopAction::ResumeSession(session_id) => {
            if let Some(outcome) = try_resume_archived_session(
                ctx.renderer,
                &session_id,
                ArchivedSessionIntent::ResumeInPlace,
                "Loading session",
                "Restarting with session",
            )
            .await?
            {
                InlineLoopActionResolution::Outcome(outcome)
            } else {
                InlineLoopActionResolution::ContinueLoop
            }
        }
        InlineLoopAction::ForkSession { session_id, summarize } => {
            if let Some(outcome) = try_resume_archived_session(
                ctx.renderer,
                &session_id,
                ArchivedSessionIntent::ForkNewArchive { custom_suffix: None, summarize },
                "Loading session for fork",
                "Restarting from fork source",
            )
            .await?
            {
                InlineLoopActionResolution::Outcome(outcome)
            } else {
                InlineLoopActionResolution::ContinueLoop
            }
        }
        InlineLoopAction::LaunchEditorWithDraft { draft } => {
            launch_input_editor_with_draft(ctx, &draft).await?;
            InlineLoopActionResolution::ContinueLoop
        }
        InlineLoopAction::DiffApproved | InlineLoopAction::DiffRejected => InlineLoopActionResolution::ContinueLoop,
    };
    Ok(resolution)
}

async fn handle_cycle_primary_agent(
    ctx: &mut InteractionLoopContext<'_>,
    state: &mut InteractionState<'_>,
) -> Result<()> {
    let Some(specs) = load_primary_agent_specs_or_report(ctx).await? else {
        return Ok(());
    };
    match next_primary_agent_name(ctx.active_primary_agent.active(), &specs) {
        Some(name) => handle_select_primary_agent(ctx, state, Some(name)).await,
        None => {
            ctx.renderer.line(MessageStyle::Error, "No primary agents are available.")?;
            Ok(())
        }
    }
}

async fn handle_cycle_primary_agent_previous(
    ctx: &mut InteractionLoopContext<'_>,
    state: &mut InteractionState<'_>,
) -> Result<()> {
    let Some(specs) = load_primary_agent_specs_or_report(ctx).await? else {
        return Ok(());
    };
    match previous_primary_agent_name(ctx.active_primary_agent.active(), &specs) {
        Some(name) => handle_select_primary_agent(ctx, state, Some(name)).await,
        None => {
            ctx.renderer.line(MessageStyle::Error, "No primary agents are available.")?;
            Ok(())
        }
    }
}

pub(crate) async fn handle_select_primary_agent(
    ctx: &mut InteractionLoopContext<'_>,
    state: &mut InteractionState<'_>,
    name: Option<String>,
) -> Result<()> {
    let Some(name) = name else {
        let Some(specs) = load_primary_agent_specs_or_report(ctx).await? else {
            return Ok(());
        };
        ctx.active_primary_agent.reset_to_default_from_specs(&specs);
        let is_plan_agent = ctx.active_primary_agent.active().name().eq_ignore_ascii_case("plan");
        if !is_plan_agent {
            leave_planning_for_execution(ctx).await?;
        }
        sync_primary_agent_runtime(ctx, state).await?;
        set_primary_agent_display(ctx);
        return Ok(());
    };

    let Some(specs) = load_primary_agent_specs_or_report(ctx).await? else {
        return Ok(());
    };

    // Check workspace trust BEFORE switching to avoid the switch-then-revert
    // flicker that corrupts the TUI display.  Auto-permission agents need
    // full-auto trust; if it is not already granted we block the switch
    // cleanly instead of mutating state and rolling back.
    if agent_needs_trust(&specs, &name) {
        auto_grant_tui_full_auto_workspace_trust(&ctx.config.workspace).await?;

        if !ensure_full_auto_workspace_trust(&ctx.config.workspace).await? {
            ctx.renderer
                .line(MessageStyle::Warning, "Workspace trust required for auto agent. Keeping previous agent.")?;
            return Ok(());
        }
    }

    let previous_primary_agent = ctx.active_primary_agent.active().name().to_string();
    match ctx.active_primary_agent.select_from_specs(&specs, &name) {
        Ok(active) => {
            let is_plan_agent = active.identity.name.eq_ignore_ascii_case("plan");
            // Apply per-agent tool policy overrides before refreshing the tool snapshot.
            // The overlay is infallible and memory-only, so it runs ahead of the
            // fallible planning-gate close below: a gate failure then leaves the
            // newly selected agent with its own overrides, never the previous
            // agent's.
            apply_primary_agent_tool_policy_overrides(ctx.tool_registry, active).await;
            // Resolve and close the planning gate before any runtime
            // reconfiguration can fail, so switching away cannot leave a
            // dangling approval request.
            if !is_plan_agent {
                leave_planning_for_execution(ctx).await?;
            }
            sync_primary_agent_runtime(ctx, state).await?;
            set_primary_agent_display(ctx);
            // Activating the plan agent also enters the planning workflow so
            // both "plan" concepts stay unified. No researching indicator
            // here: no request exists yet; the turn start renders it.
            if is_plan_agent && !ctx.tool_registry.is_planning_active() {
                transition_to_planning_workflow(
                    ctx.tool_registry,
                    ctx.session_stats,
                    ctx.plan_session,
                    ctx.handle,
                    PlanningEntrySource::AgentSelection,
                    Some(previous_primary_agent),
                    ctx.vt_cfg.as_ref().map(|cfg| cfg.default_primary_agent.clone()),
                    true,
                    true,
                )
                .await;
            }
        }
        Err(vtcode_core::primary_agent::PrimaryAgentResolutionError::UnknownAgent { requested }) => {
            ctx.renderer
                .line(MessageStyle::Error, &format!("Unknown primary agent '{requested}'."))?;
        }
    }

    Ok(())
}

async fn leave_planning_for_execution(ctx: &mut InteractionLoopContext<'_>) -> Result<()> {
    let removed = crate::agent::runloop::unified::planning_workflow::clear_stale_recovery_directives_for_execution(
        ctx.conversation_history,
    );
    if removed > 0 {
        tracing::info!(removed, "Cleared stale recovery directives during execution-agent switch");
    }

    if !ctx.tool_registry.is_planning_active() {
        return Ok(());
    }

    crate::agent::runloop::unified::planning_workflow::resolve_plan_approval(
        ctx.plan_session,
        ctx.harness_emitter,
        ctx.thread_id,
        ctx.thread_id,
        vtcode_core::exec::events::PlanApprovalDecision::Cancel,
        false,
    );
    crate::agent::runloop::unified::planning_workflow::finish_planning_workflow(
        ctx.tool_registry,
        ctx.plan_session,
        ctx.handle,
        PlanningFinishReason::Cancelled,
    )
    .await?;
    Ok(())
}

async fn sync_primary_agent_runtime(
    ctx: &mut InteractionLoopContext<'_>,
    state: &mut InteractionState<'_>,
) -> Result<()> {
    let mut runtime = PrimaryAgentRuntimeSyncContext {
        config: ctx.config,
        vt_cfg: ctx.vt_cfg.as_ref(),
        thread_id: ctx.thread_id,
        active_primary_agent: ctx.active_primary_agent.active(),
        lifecycle_hooks: ctx.lifecycle_hooks,
        async_mcp_manager: ctx.async_mcp_manager.as_ref(),
        tool_registry: ctx.tool_registry,
        tools: ctx.tools,
        tool_catalog: ctx.tool_catalog,
        mcp_catalog_initialized: state.mcp_catalog_initialized,
        pending_mcp_refresh: state.pending_mcp_refresh,
        provider_client: &**ctx.provider_client,
    };
    sync_primary_agent_runtime_context(&mut runtime).await
}

async fn load_primary_agent_specs_or_report(
    ctx: &mut InteractionLoopContext<'_>,
) -> Result<Option<Vec<vtcode_config::SubagentSpec>>> {
    match load_primary_agent_specs(ctx).await {
        Ok(specs) => Ok(Some(specs)),
        Err(err) => {
            ctx.renderer
                .line(MessageStyle::Error, &format!("Failed to discover primary agents: {err}"))?;
            Ok(None)
        }
    }
}

async fn load_primary_agent_specs(ctx: &InteractionLoopContext<'_>) -> Result<Vec<vtcode_config::SubagentSpec>> {
    load_primary_agent_specs_for_runtime(ctx.tool_registry, &ctx.config.workspace).await
}

fn set_primary_agent_display(ctx: &mut InteractionLoopContext<'_>) {
    crate::agent::runloop::unified::turn::primary_agent_display::publish_primary_agent_header(
        ctx.header_context,
        ctx.handle,
        ctx.active_primary_agent.active(),
    );
}

fn next_primary_agent_name(
    active: &vtcode_core::primary_agent::ActivePrimaryAgent,
    specs: &[vtcode_config::SubagentSpec],
) -> Option<String> {
    let names = primary_agent_names(specs);

    if names.is_empty() {
        return None;
    }

    Some(match names.iter().position(|name| name == &active.identity.name) {
        Some(index) if index + 1 < names.len() => names[index + 1].clone(),
        Some(_) | None => names[0].clone(),
    })
}

fn previous_primary_agent_name(
    active: &vtcode_core::primary_agent::ActivePrimaryAgent,
    specs: &[vtcode_config::SubagentSpec],
) -> Option<String> {
    let names = primary_agent_names(specs);

    if names.is_empty() {
        return None;
    }

    Some(match names.iter().position(|name| name == &active.identity.name) {
        Some(0) | None => names[names.len() - 1].clone(),
        Some(index) => names[index - 1].clone(),
    })
}

fn primary_agent_names(specs: &[vtcode_config::SubagentSpec]) -> Vec<String> {
    let mut names = specs
        .iter()
        .filter(|spec| spec.is_primary())
        .map(|spec| spec.name.trim())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    names.sort_by(|left, right| {
        primary_agent_cycle_rank(left)
            .cmp(&primary_agent_cycle_rank(right))
            .then_with(|| left.to_ascii_lowercase().cmp(&right.to_ascii_lowercase()))
    });
    names.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    names
}

fn primary_agent_cycle_rank(name: &str) -> u8 {
    match name.trim().to_ascii_lowercase().as_str() {
        "build" => 0,
        "duck" => 1,
        "plan" => 2,
        "auto" => 3,
        _ => 4,
    }
}

/// Returns `true` when the named agent requires workspace trust (i.e. it has
/// `PermissionDefault::Auto`).
fn agent_needs_trust(specs: &[vtcode_config::SubagentSpec], name: &str) -> bool {
    specs.iter().any(|s| {
        s.name.eq_ignore_ascii_case(name)
            && s.permissions.default == vtcode_config::core::permissions::PermissionDefault::Auto
    })
}

#[cfg(test)]
mod tests;
