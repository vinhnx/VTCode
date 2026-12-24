//! Run and report model-switch compaction for every path that changes the
//! route: the model picker, and a session resumed or restarted on another one.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::llm::provider::LLMProvider;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineHandle;

use super::{
    ModelSwitchCompactionOutcome, ModelSwitchCompactionRequest, ModelSwitchCompactionTargets, compact_on_model_switch,
    is_real_model_switch,
};

pub(crate) struct ModelRouteSwitch {
    pub(crate) prev_provider: String,
    pub(crate) prev_model: String,
    pub(crate) new_provider: String,
    pub(crate) new_model: String,
}

pub(crate) async fn apply_model_switch_compaction(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    route: ModelRouteSwitch,
    client_installed: bool,
    provider: &dyn LLMProvider,
    workspace: &Path,
    vt_cfg: Option<&VTCodeConfig>,
    targets: &mut ModelSwitchCompactionTargets<'_>,
) -> Result<()> {
    let ModelRouteSwitch { prev_provider, prev_model, new_provider, new_model } = route;
    let real_switch = is_real_model_switch(&prev_provider, &prev_model, &new_provider, &new_model);
    let compact_on_model_switch_enabled = vt_cfg.map(|cfg| cfg.agent.harness.compact_on_model_switch).unwrap_or(true);

    let reasoning_dropped = client_installed
        && real_switch
        && targets
            .history
            .iter()
            .any(|message| message.reasoning_details.as_ref().is_some_and(|details| !details.is_empty()));
    let reasoning_note =
        reasoning_dropped.then_some(" Reasoning continuation metadata from the previous model was dropped.");

    let compaction_progress =
        (compact_on_model_switch_enabled && client_installed && real_switch && !targets.history.is_empty()).then(
            || {
                crate::agent::runloop::unified::turn::compaction::CompactionProgressGuard::start(
                    handle,
                    crate::agent::runloop::unified::turn::compaction::estimate_history_tokens(targets.history),
                )
            },
        );
    let outcome = compact_on_model_switch(ModelSwitchCompactionRequest {
        prev_provider,
        prev_model,
        new_provider,
        new_model,
        client_installed,
        enabled: compact_on_model_switch_enabled,
        provider,
        workspace,
        vt_cfg,
        targets: ModelSwitchCompactionTargets {
            history: &mut *targets.history,
            session_stats: &mut *targets.session_stats,
            context_manager: &mut *targets.context_manager,
            session_id: targets.session_id,
            thread_id: targets.thread_id,
            lifecycle_hooks: targets.lifecycle_hooks,
            harness_emitter: targets.harness_emitter,
        },
    })
    .await?;
    let compact_elapsed = compaction_progress.map_or(Duration::ZERO, |progress| progress.finish());

    match outcome {
        ModelSwitchCompactionOutcome::Unchanged => {
            renderer
                .line(MessageStyle::Info, "Model selection unchanged (same model); conversation history preserved.")?;
        }
        ModelSwitchCompactionOutcome::Disabled => {
            renderer.line(
                MessageStyle::Info,
                &format!(
                    "Model switch context compaction is disabled; conversation history preserved.{}",
                    reasoning_note.unwrap_or_default()
                ),
            )?;
        }
        ModelSwitchCompactionOutcome::SkippedNoClient => {
            renderer.line(
                MessageStyle::Info,
                "Model switched, but the provider client is not configured; conversation history preserved.",
            )?;
        }
        ModelSwitchCompactionOutcome::LineageCleared => {
            renderer.line(
                MessageStyle::Info,
                "Model switched; previous response lineage cleared (no conversation history to compact).",
            )?;
        }
        ModelSwitchCompactionOutcome::Compacted(outcome) => {
            let label = crate::agent::runloop::unified::turn::compaction::format_compacted_summary(
                outcome.estimated_tokens_before,
                outcome.estimated_tokens_after,
                outcome.mode.as_str(),
                compact_elapsed,
            );
            renderer.line(MessageStyle::Info, &format!("{label} Resume note added for the selected model."))?;
        }
        ModelSwitchCompactionOutcome::AlreadyCompact => {
            let label = crate::agent::runloop::unified::turn::compaction::format_already_compact(compact_elapsed);
            renderer.line(
                MessageStyle::Info,
                &format!(
                    "Model switched; {label} History preserved and resume note added.{}",
                    reasoning_note.unwrap_or_default()
                ),
            )?;
        }
        ModelSwitchCompactionOutcome::Failed(err) => {
            tracing::warn!(error = %crate::agent::runloop::unified::turn::compaction::format_compaction_error_details(&err), "Model-switch context compaction failed");
            let label =
                crate::agent::runloop::unified::turn::compaction::format_compaction_failed(compact_elapsed, &err);
            renderer.line(
                MessageStyle::Error,
                &format!(
                    "Model switched. {label} Continuing with full history and a resume note.{}",
                    reasoning_note.unwrap_or_default()
                ),
            )?;
        }
    }
    Ok(())
}
