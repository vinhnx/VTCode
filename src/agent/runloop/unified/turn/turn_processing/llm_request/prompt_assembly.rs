//! System-prompt / message assembly.
//!
//! Builds the per-turn system prompt (base prompt, primary-agent skills,
//! harness limits, runtime tool catalog section, deferred-tools summary,
//! Copilot out-of-band guidance, few-shot examples, and active
//! primary-agent runtime-state block) and the tool-catalog snapshot that
//! goes with it, then validates that the two stay in alignment before
//! handing them to the request-builder orchestrator. Invariant: the
//! returned [`PromptAssemblyOutput`] is always alignment-checked against
//! its `tool_snapshot` (see `validate_prompt_output_with_rebuild`) before
//! this module's output is used to build a wire request.

use std::fmt::Write as _;
use std::sync::Arc;

use anyhow::Result;

use vtcode_core::config::constants::tools as tool_names;
use vtcode_core::core::agent::harness_kernel::SessionToolCatalogSnapshot;
use vtcode_core::core::agent::runner::prompt_alignment;
use vtcode_core::prompts::{
    PromptContext, append_fresh_deferred_tools_prompt_section, append_fresh_harness_limits_section,
    append_fresh_runtime_tool_prompt_sections_for_model, append_tool_wall_clock_remaining,
};

use crate::agent::runloop::unified::turn::context::TurnProcessingContext;

use super::snapshot::TurnRequestSnapshot;
use super::tool_shaping::{
    apply_primary_agent_policy_to_tool_snapshot, auto_agent_full_auto_allowlist, uses_out_of_band_copilot_tools,
};
use super::{prompt_runtime, prompt_sections};

pub(super) use prompt_runtime::render_primary_agent_runtime_context;

/// Await a future, attaching a `vtcode.prompt` debug span when the
/// `profiling` feature is enabled and awaiting plainly otherwise.
/// Callers add `?` themselves when the future is fallible.
macro_rules! profiled_await {
    ($future:expr, $span_name:literal) => {{
        #[cfg(feature = "profiling")]
        {
            use tracing::Instrument as _;
            $future
                .instrument(tracing::debug_span!(target: "vtcode.prompt", $span_name))
                .await
        }
        #[cfg(not(feature = "profiling"))]
        {
            $future.await
        }
    }};
}

pub(super) struct PromptAssemblyInput<'a> {
    pub(super) turn: &'a TurnRequestSnapshot,
}

pub(super) struct PromptAssemblyOutput {
    pub(super) system_prompt: String,
    pub(super) tool_snapshot: SessionToolCatalogSnapshot,
    pub(super) agent_prompt_context: Option<PromptContext>,
    pub(super) few_shot_context: Option<String>,
    /// Byte offset where the runtime-owned tool sections begin. Fresh
    /// assembly only appends after this offset, so the alignment guard parses
    /// catalog metadata solely from the runtime-owned suffix.
    pub(super) runtime_sections_boundary: usize,
}

/// Builds the tool-free recovery contract as a standalone tail-position
/// system message. Keeping this text out of the system prompt preserves the
/// prompt-cache prefix: a recovery dispatch's system prompt stays
/// byte-identical to the tool-enabled turns that gathered the evidence being
/// summarized. `build_turn_request` pushes the directive request-side and
/// never persists it, so it cannot outlive the recovery episode.
pub(super) fn recovery_mode_directive(planning_active: bool, recovery_reason: Option<&str>) -> String {
    let mut directive = String::from("[Recovery Mode]\n");
    directive.push_str("- tools_disabled: true\n");
    directive.push_str("- tool_definitions_remain_for_cache_stability_only: true\n");
    directive.push_str("- do_not_request_more_tools: true\n");
    directive.push_str("- do_not_emit_tool_calls: true\n");

    if planning_active {
        directive.push_str(
            "- answer_mode: emit one complete approval-ready plan from evidence already collected in this turn\n",
        );
        directive.push_str("- required_output: exactly one `<proposed_plan>` block\n");
        directive.push_str(
            "- required_headings: `## Summary`, `## Implementation Steps`, `## Test Cases and Validation`, `## Assumptions and Defaults`\n",
        );
        directive.push_str(
            "- step_format: `1. Action -> files: [concrete/path.rs] -> verify: [cargo check --locked]`; replace the examples with evidence-backed targets and one concrete command or observable check (build/test gates such as `cargo nextest run`, inspection commands such as `rg -n`/`sed -n`/`grep -n`, or an observable check); every step must name a concrete file, symbol, or behavior target and generic targets or vague checks are rejected\n",
        );
        directive.push_str(
            "- if evidence is incomplete: state a concrete assumption inside the plan; do not omit a required heading\n",
        );
        directive.push_str("- do_not_emit_prose_outside_plan: true\n");
    } else {
        directive.push_str("- answer_mode: summarize only from evidence already collected in this turn\n");
        directive.push_str("- if evidence is incomplete, say so explicitly\n");
        directive.push_str("- keep_response_brief: true\n");
    }

    if recovery_reason == Some("preflight validation circuit breaker") {
        directive.push_str("- summarize the rejected operation and validation errors; automatic recovery permits at most one fresh corrective turn under current policy, so do not ask the user to restate the request merely to refresh tools\n");
    }

    if let Some(reason) = recovery_reason {
        let _ = writeln!(directive, "- recovery_reason: {reason}");
    }

    directive
}

#[cfg_attr(feature = "profiling", hotpath::measure)]
pub(super) async fn assemble_prompt(
    ctx: &mut TurnProcessingContext<'_>,
    input: PromptAssemblyInput<'_>,
) -> Result<PromptAssemblyOutput> {
    let prompt_output = build_prompt_output(ctx, PromptAssemblyInput { turn: input.turn }).await?;

    validate_prompt_output_with_rebuild(ctx, input.turn, prompt_output).await
}

/// Whether the turn's shaped tool snapshot lets the model call `tool_name`.
fn snapshot_offers_tool(snapshot: &SessionToolCatalogSnapshot, tool_name: &str) -> bool {
    snapshot
        .snapshot
        .as_deref()
        .is_some_and(|tool_defs| tool_defs.iter().any(|tool| tool.function_name() == tool_name))
}

async fn build_prompt_output(
    ctx: &mut TurnProcessingContext<'_>,
    input: PromptAssemblyInput<'_>,
) -> Result<PromptAssemblyOutput> {
    let system_prompt_future = ctx.context_manager.build_system_prompt();
    let mut system_prompt = profiled_await!(system_prompt_future, "prompt_assembly.base_prompt")?;

    let agent = &input.turn.active_primary_agent;
    let coordinator_active = agent.name() == vtcode_core::constants::defaults::COORDINATOR_PRIMARY_AGENT_NAME;
    vtcode_core::prompts::apply_coordinator_role_guidance(&mut system_prompt, coordinator_active);
    ctx.context_manager.apply_subagent_role(&mut system_prompt, coordinator_active);
    let agent_prompt_context = if agent.skills.is_empty() {
        None
    } else {
        Some(prompt_sections::active_primary_agent_prompt_context(ctx, agent))
    };

    {
        #[cfg(feature = "profiling")]
        let _phase_span = tracing::debug_span!(target: "vtcode.prompt", "prompt_assembly.agent_context").entered();

        prompt_sections::append_active_primary_agent_skills(&mut system_prompt, agent, agent_prompt_context.as_ref());

        // Mode notices toggle with planning/full-auto, so they are dynamic:
        // append them only after every session-stable section above (base,
        // project instructions, agent skills). Earlier placement would push
        // those stable sections behind the first dynamic header, outside
        // the provider-cached prefix.
        vtcode_core::prompts::append_runtime_mode_sections(
            &mut system_prompt,
            vtcode_core::prompts::RuntimePromptContract {
                full_auto: input.turn.full_auto,
                planning_active: input.turn.planning_active,
                request_user_input_enabled: input.turn.request_user_input_enabled,
            },
        );

        append_fresh_harness_limits_section(
            &mut system_prompt,
            input.turn.execution.max_tool_wall_clock_secs,
            input.turn.execution.max_tool_retries,
        );
    }

    // Cap delegated children to the allow-list this agent shapes the parent
    // catalog with. Synced on every request, before the model can call
    // `agent`, so a primary-agent switch takes effect on the next request.
    if let Some(controller) = ctx.tool_registry.subagent_controller() {
        let allowlist = auto_agent_full_auto_allowlist(agent, ctx.vt_cfg).map(<[String]>::to_vec);
        controller.set_primary_agent_tool_ceiling(allowlist).await;
    }

    let tool_snapshot = {
        // Keep the real tool catalog during tool-free recovery so the wire
        // tools array and the [Runtime Tool Catalog] section stay byte-stable
        // with tool-enabled turns (prompt-cache prefix reuse). The recovery
        // directive (a request-only tail message, see `build_turn_request`)
        // plus `tool_choice: none` (or Merge's omitted choice) prevent calls.
        if !input.turn.capabilities.tools {
            SessionToolCatalogSnapshot::new(
                ctx.tool_catalog.current_version(),
                ctx.tool_catalog.current_epoch(),
                input.turn.planning_active,
                input.turn.request_user_input_enabled,
                None,
                false,
            )
        } else {
            let stable_catalog = ctx
                .vt_cfg
                .map(|cfg| cfg.prompt_cache.stable_tool_catalog_across_modes)
                .unwrap_or(true);
            let base_snapshot_future = ctx.tool_catalog.filtered_snapshot_with_stats_ex(
                ctx.tools,
                input.turn.planning_active,
                input.turn.request_user_input_enabled,
                stable_catalog,
            );
            let base_snapshot = profiled_await!(base_snapshot_future, "prompt_assembly.tool_catalog");
            apply_primary_agent_policy_to_tool_snapshot(
                base_snapshot,
                &input.turn.active_primary_agent,
                &ctx.config.workspace,
                ctx.vt_cfg,
            )
        }
    };

    // The Subagents section is only true when this turn can call `agent`:
    // a permission deny or the primary agent's tool policy can still remove
    // it after shaping. Advertising delegation without the tool made models
    // report it as unavailable and work inline. Tool-free recovery turns
    // keep the base prompt intact instead: they call no tool at all, and
    // cutting the section would break the cached prompt prefix twice.
    if input.turn.capabilities.tools && !snapshot_offers_tool(&tool_snapshot, tool_names::AGENT) {
        ctx.context_manager.remove_subagent_section(&mut system_prompt);
    }

    // Fresh assembly appends only; this offset equals the writer's internal
    // boundary, so the alignment guard below parses only runtime-owned blocks.
    let runtime_sections_boundary = system_prompt.len();
    {
        #[cfg(feature = "profiling")]
        let _phase_span = tracing::debug_span!(target: "vtcode.prompt", "prompt_assembly.tool_sections").entered();

        append_fresh_runtime_tool_prompt_sections_for_model(
            &mut system_prompt,
            &tool_snapshot,
            !input.turn.prompt_cache_shaping_mode.is_enabled(),
            ctx.vt_cfg
                .map(|cfg| cfg.agent.shell_prompt_profile)
                .unwrap_or_default()
                .resolve_for_current_platform(),
            &**ctx.provider_client,
            &input.turn.active_model,
            ctx.vt_cfg,
        );

        if input.turn.client_local_tool_deferral {
            // Client-local deferral omits deferred tools from the wire payload
            // (see `build_turn_request`); tell the model what it can still
            // reach through the relevant discovery tool. `tool_snapshot` still
            // carries the full, un-filtered tool list at this point, so
            // `deferred_count`/namespace metadata reflect what is actually
            // being withheld this turn. Recovery keeps the same wire filter
            // for cache stability; tools are present but not callable
            // (`tool_choice: none` / Merge omits the choice).
            append_fresh_deferred_tools_prompt_section(
                &mut system_prompt,
                tool_snapshot.snapshot.as_deref().map_or(&[], |tools| tools.as_slice()),
            );
        }

        if tool_snapshot.has_tools() && uses_out_of_band_copilot_tools(&input.turn.provider_name) {
            prompt_sections::append_copilot_runtime_guidance(&mut system_prompt);
        }
    }

    // Section 18.3.3 of the agentic-AI guide: inject at most
    // DEFAULT_FEW_SHOT_BUDGET_TOKENS of relevant few-shot examples selected
    // from `.vtcode/prompts/examples/`. Skip in recovery mode: that path has
    // a dedicated output contract, and extra examples would distract from it.
    let few_shot_context = {
        if input.turn.tool_free_recovery {
            None
        } else {
            profiled_await!(prompt_sections::build_few_shot_section(ctx), "prompt_assembly.few_shot")
        }
    };

    // Remaining wall-clock rides last: measured per request iteration from
    // the same elapsed accounting that enforces the cap, so the value
    // changes within a turn and must not rewrite the cached prefix.
    let remaining_wall_clock_secs = ctx
        .harness_state
        .tool_wall_clock_remaining()
        .map(|remaining| remaining.as_secs());
    append_tool_wall_clock_remaining(&mut system_prompt, remaining_wall_clock_secs);

    Ok(PromptAssemblyOutput {
        system_prompt,
        tool_snapshot,
        agent_prompt_context,
        few_shot_context,
        runtime_sections_boundary,
    })
}

fn validate_prompt_output_alignment(
    prompt_output: &PromptAssemblyOutput,
    turn: &TurnRequestSnapshot,
) -> Result<(), prompt_alignment::AlignmentError> {
    prompt_alignment::validate_prompt_catalog_alignment(
        &prompt_output.system_prompt,
        &prompt_output.tool_snapshot,
        turn.planning_active,
        turn.request_user_input_enabled,
        prompt_output.runtime_sections_boundary,
    )
}

async fn validate_prompt_output_with_rebuild(
    ctx: &mut TurnProcessingContext<'_>,
    turn: &TurnRequestSnapshot,
    prompt_output: PromptAssemblyOutput,
) -> Result<PromptAssemblyOutput> {
    let rebuild_turn = Arc::new(turn.clone());
    prompt_alignment::rebuild_once_on_alignment_mismatch(
        ctx,
        prompt_output,
        move |ctx| {
            let arc_for_call = rebuild_turn.clone();
            Box::pin(async move { build_prompt_output(ctx, PromptAssemblyInput { turn: &arc_for_call }).await })
        },
        |_, prompt_output| validate_prompt_output_alignment(prompt_output, turn),
        "prompt/catalog alignment mismatch during unified request assembly; rebuilding prompt",
        "prompt/catalog alignment mismatch persisted after unified prompt rebuild",
    )
    .await
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use vtcode_core::config::types::ShellPromptProfile;
    use vtcode_core::core::agent::harness_kernel::SessionToolCatalogSnapshot;
    use vtcode_core::prompts::append_runtime_tool_prompt_sections_for_profile;

    use super::{PromptAssemblyInput, PromptAssemblyOutput, assemble_prompt, validate_prompt_output_alignment};
    use crate::agent::runloop::unified::incremental_system_prompt::PromptCacheShapingMode;
    use crate::agent::runloop::unified::turn::turn_processing::llm_request::snapshot::capture_turn_request_snapshot;
    use crate::agent::runloop::unified::turn::turn_processing::test_support::TestTurnProcessingBacking;

    #[tokio::test]
    async fn prompt_alignment_detects_stale_runtime_tool_catalog_metadata() {
        let mut backing = TestTurnProcessingBacking::new().await;
        let mut ctx = backing.turn_processing_context();
        let turn = capture_turn_request_snapshot(&mut ctx, "noop-model", false);

        let make_snapshot = || {
            SessionToolCatalogSnapshot::new(
                7,
                11,
                turn.planning_active,
                turn.request_user_input_enabled,
                Some(Arc::new(Vec::new())),
                false,
            )
        };

        let misaligned_prompt = format!(
            "Base prompt\n[Runtime Tool Catalog]\n- version: 1\n- epoch: 11\n- available_tools: 0\n- request_user_input_enabled: {}\n",
            turn.request_user_input_enabled
        );
        let misaligned_output = PromptAssemblyOutput {
            system_prompt: misaligned_prompt,
            tool_snapshot: make_snapshot(),
            agent_prompt_context: None,
            few_shot_context: None,
            runtime_sections_boundary: 0,
        };

        let aligned_snapshot = make_snapshot();
        let mut aligned_prompt = "Base prompt".to_string();
        append_runtime_tool_prompt_sections_for_profile(
            &mut aligned_prompt,
            &aligned_snapshot,
            true,
            ShellPromptProfile::Auto.resolve_for_current_platform(),
        );
        let aligned_output = PromptAssemblyOutput {
            system_prompt: aligned_prompt,
            tool_snapshot: aligned_snapshot,
            agent_prompt_context: None,
            few_shot_context: None,
            runtime_sections_boundary: 0,
        };

        let err = validate_prompt_output_alignment(&misaligned_output, &turn)
            .expect_err("stale runtime metadata should be rejected");
        assert!(err.should_rebuild_runtime_prompt());
        validate_prompt_output_alignment(&aligned_output, &turn).expect("aligned runtime metadata should pass");
    }

    async fn assemble_with_subagent_section(offer_agent_tool: bool, tool_turn: bool) -> (String, String) {
        use crate::agent::runloop::unified::prompts::{SubagentRoster, SubagentRosterEntry};
        use vtcode_core::config::constants::tools;
        use vtcode_core::llm::provider::ToolDefinition;

        let backing = TestTurnProcessingBacking::new().await;
        let tool = |name: &str| ToolDefinition::function(name.to_string(), name.to_string(), serde_json::json!({}));
        backing.add_tool_definition(tool(tools::EXEC_COMMAND)).await;
        if offer_agent_tool {
            backing.add_tool_definition(tool(tools::AGENT)).await;
        }
        let mut backing = backing;
        let mut ctx = backing.turn_processing_context();
        let roster = SubagentRoster::for_root(
            vec![SubagentRosterEntry {
                name: "explorer".to_string(),
                description: "Read-only exploration".to_string(),
                read_only: true,
            }],
            &vtcode_config::subagents::SubagentRuntimeLimits::default(),
        )
        .expect("roster");
        let section = roster.render(usize::MAX);
        let ordinary = section.ordinary().to_string();
        ctx.context_manager
            .set_base_system_prompt(format!("Base prompt\n\n{ordinary}\n\nTrailing base text"));
        ctx.context_manager.set_subagent_prompt_section(Some(section));
        let mut turn = capture_turn_request_snapshot(&mut ctx, "noop-model", false);
        turn.capabilities.tools = tool_turn;
        let output = assemble_prompt(&mut ctx, PromptAssemblyInput { turn: &turn })
            .await
            .expect("assemble");
        (output.system_prompt, ordinary)
    }

    #[tokio::test]
    async fn subagent_section_follows_whether_the_turn_offers_agent() {
        // Regression (2026-12-08 sessions): the roster advertised delegation
        // while the shaped tools lacked `agent`, so the model reported
        // delegation as unavailable and worked inline.
        let (with_agent, section) = assemble_with_subagent_section(true, true).await;
        assert!(with_agent.contains(&section), "section must stay when `agent` is offered");

        let (without_agent, section) = assemble_with_subagent_section(false, true).await;
        assert!(!without_agent.contains(&section), "section must be dropped without `agent`");
        assert!(without_agent.contains("Base prompt\n\nTrailing base text"), "surrounding text intact");

        // Tool-free recovery turns call no tool, so they keep the base
        // prompt byte-stable for the prompt cache instead of cutting it.
        let (tool_free, section) = assemble_with_subagent_section(true, false).await;
        assert!(tool_free.contains(&section), "tool-free turn must keep the cached base prompt");
    }

    async fn assemble_with_user_catalog_block(shaping: PromptCacheShapingMode) -> anyhow::Result<PromptAssemblyOutput> {
        let mut backing = TestTurnProcessingBacking::new().await;
        let mut ctx = backing.turn_processing_context();
        // User-authored block with values that cannot match the live snapshot.
        ctx.context_manager.set_base_system_prompt(
            "Workspace notes\n[Runtime Tool Catalog]\n- version: 424242\n- epoch: 424242\n- available_tools: 424242\n- request_user_input_enabled: true\n"
                .to_string(),
        );
        let mut turn = capture_turn_request_snapshot(&mut ctx, "noop-model", false);
        turn.prompt_cache_shaping_mode = shaping;
        assemble_prompt(&mut ctx, PromptAssemblyInput { turn: &turn }).await
    }

    #[tokio::test]
    async fn assembly_ignores_user_authored_catalog_block_when_runtime_appends_none() {
        use vtcode_core::core::agent::runner::prompt_alignment::validate_prompt_catalog_alignment;

        // Shaping mode omits the runtime metadata block; the user-authored
        // block must not be validated as runtime attestation.
        let output = assemble_with_user_catalog_block(PromptCacheShapingMode::TrailingRuntimeContext)
            .await
            .expect("user-authored catalog block must not fail alignment");
        assert_eq!(output.system_prompt.matches("[Runtime Tool Catalog]").count(), 1);
        let user_block = output
            .system_prompt
            .find("[Runtime Tool Catalog]")
            .expect("user block preserved");
        assert!(
            user_block < output.runtime_sections_boundary,
            "recorded boundary must exclude the user-authored block"
        );

        // The recorded boundary — and only the recorded boundary — clears the guard.
        let snapshot = &output.tool_snapshot;
        let planning = snapshot.planning_active;
        let request_user_input = snapshot.request_user_input_enabled;
        validate_prompt_catalog_alignment(
            &output.system_prompt,
            snapshot,
            planning,
            request_user_input,
            output.runtime_sections_boundary,
        )
        .expect("recorded boundary must exclude the user block");
        validate_prompt_catalog_alignment(&output.system_prompt, snapshot, planning, request_user_input, 0)
            .expect_err("whole-string aperture still sees the user block");
    }

    #[test]
    fn planning_recovery_directive_requires_complete_plan_artifact() {
        let directive = super::recovery_mode_directive(true, Some("per-file read cap"));

        assert!(directive.contains("[Recovery Mode]"));
        assert!(directive.contains("tools_disabled: true"));
        assert!(directive.contains("exactly one `<proposed_plan>` block"));
        assert!(directive.contains("`## Summary`"));
        assert!(directive.contains("`## Implementation Steps`"));
        assert!(directive.contains("`## Test Cases and Validation`"));
        assert!(directive.contains("`## Assumptions and Defaults`"));
        assert!(directive.contains("Action -> files: [concrete/path.rs] -> verify: [cargo check --locked]"));
        assert!(directive.contains("recovery_reason: per-file read cap"));
        assert!(!directive.contains("keep_response_brief"));
    }

    #[test]
    fn execution_recovery_directive_keeps_brief_summary_contract() {
        let directive = super::recovery_mode_directive(false, Some("follow-up failure"));

        assert!(directive.contains("summarize only from evidence"));
        assert!(directive.contains("keep_response_brief: true"));
        assert!(!directive.contains("exactly one `<proposed_plan>` block"));
    }

    #[tokio::test]
    async fn mode_notices_append_after_stable_sections_before_harness_limits() {
        // Cache-ordering contract: planning/full-auto notices are dynamic,
        // so they must trail every session-stable section (base prompt,
        // project instructions, agent skills) and precede the harness
        // limits block. Placing them earlier would push stable sections
        // behind the first dynamic header, outside the cached prefix.
        let mut backing = TestTurnProcessingBacking::new().await;
        let mut ctx = backing.turn_processing_context();
        ctx.context_manager.set_base_system_prompt("Base prompt".to_string());
        let mut turn = capture_turn_request_snapshot(&mut ctx, "noop-model", false);
        turn.planning_active = true;
        turn.active_primary_agent.skills = vec!["rust-skills".to_string()];

        let output = assemble_prompt(&mut ctx, PromptAssemblyInput { turn: &turn })
            .await
            .expect("assemble");

        let base_at = output.system_prompt.find("Base prompt").expect("base prompt present");
        let skills_at = output
            .system_prompt
            .find("## Active Primary Agent Skills")
            .expect("agent skills section present");
        let planning_at = output
            .system_prompt
            .find("# PLANNING WORKFLOW (READ-ONLY)")
            .expect("planning notice present");
        let limits_at = output.system_prompt.find("[Harness Limits]").expect("harness limits present");
        assert!(base_at < skills_at, "agent skills must follow the base prompt");
        assert!(skills_at < planning_at, "planning notice must follow agent skills");
        assert!(planning_at < limits_at, "planning notice must precede harness limits");

        // Full-auto variant: same ordering contract through assembly.
        let mut turn = capture_turn_request_snapshot(&mut ctx, "noop-model", false);
        turn.full_auto = true;
        let output = assemble_prompt(&mut ctx, PromptAssemblyInput { turn: &turn })
            .await
            .expect("assemble full-auto");
        let base_at = output.system_prompt.find("Base prompt").expect("base prompt present");
        let full_auto_at = output
            .system_prompt
            .find("# FULL-AUTO: Complete task autonomously until done or blocked.")
            .expect("full-auto notice present");
        let limits_at = output.system_prompt.find("[Harness Limits]").expect("harness limits present");
        assert!(base_at < full_auto_at, "full-auto notice must follow the base prompt");
        assert!(full_auto_at < limits_at, "full-auto notice must precede harness limits");
    }
}
