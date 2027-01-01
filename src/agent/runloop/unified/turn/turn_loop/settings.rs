use anyhow::Result;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use crate::agent::runloop::unified::model_selection::{
    ModelSwitch, ModelSwitchCompactionTargets, finalize_model_selection,
};
use crate::agent::runloop::unified::session_settings::{SessionSettingsControl, sync_tool_display_mode};
use crate::agent::runloop::unified::turn::context::TurnContext;
use crate::agent::runloop::unified::turn::turn_loop_helpers::{PrecomputedTurnConfig, extract_turn_config};

/// Consume completed selections just before the next model request is built.
async fn apply_pending_session_settings(ctx: &mut TurnContext<'_>) -> Result<bool> {
    sync_tool_display_mode(ctx.vt_cfg.as_mut(), ctx.renderer.tool_display_mode());
    let Some(settings) = ctx.settings.as_mut() else {
        return Ok(false);
    };
    let mut controls = Vec::new();
    while let Ok(control) = settings.receiver.try_recv() {
        controls.push(control);
    }
    let applied = !controls.is_empty();

    for control in controls {
        match control {
            SessionSettingsControl::Model { picker, selection } => {
                let snapshot = ctx.tool_registry.harness_context_snapshot();
                let thread_id = settings.thread_handle.thread_id();
                let switch = ModelSwitch {
                    renderer: ctx.renderer,
                    handle: ctx.handle,
                    header_context: settings.header_context,
                    config: ctx.config,
                    vt_cfg: ctx.vt_cfg,
                    provider_client: ctx.provider_client,
                    session_bootstrap: settings.session_bootstrap,
                    compaction: ModelSwitchCompactionTargets {
                        history: ctx.working_history,
                        session_stats: ctx.session_stats,
                        context_manager: ctx.context_manager,
                        session_id: &snapshot.session_id,
                        thread_id: thread_id.as_str(),
                        lifecycle_hooks: ctx.lifecycle_hooks,
                        harness_emitter: ctx.harness_emitter,
                    },
                };
                if let Err(error) = finalize_model_selection(switch, &picker, selection).await {
                    ctx.renderer
                        .line(MessageStyle::Error, &format!("Failed to apply model selection: {error:#}"))?;
                } else if let Some(mut metadata) = settings.thread_handle.metadata() {
                    metadata.provider.clone_from(&ctx.config.provider);
                    metadata.model.clone_from(&ctx.config.model);
                    metadata.reasoning_effort = ctx.config.reasoning_effort.as_str().to_string();
                    settings.thread_handle.replace_metadata(Some(metadata));
                }
            }
        }
    }
    Ok(applied)
}

/// Apply pending mid-turn model/effort switches, then re-derive the cached
/// turn config so the next request uses the effective settings.
///
/// Switches must land before fresh steering input is appended: model-switch
/// compaction summarizes history, so a prompt steered before compaction
/// would be summarized away and never reach the new model verbatim.
/// Returns whether any settings were applied (caller re-verifies prompt
/// delivery after steering when true).
pub(super) async fn apply_mid_turn_settings(
    ctx: &mut TurnContext<'_>,
    turn_config: &mut PrecomputedTurnConfig,
    turn_history_start_len: &mut usize,
) -> Result<bool> {
    // Mid-turn model/effort switches must land BEFORE fresh steering input.
    // Model-switch compaction summarizes history, so a prompt steered
    // before compaction would be summarized away and the new model would
    // never see it verbatim (the TUI "Steered..." echo would then lie).
    // Applying settings first guarantees fresh input is appended after
    // compaction plus the resume note and reaches the next request verbatim.
    let history_len_before_settings = ctx.working_history.len();
    let settings_applied = apply_pending_session_settings(ctx).await?;
    if settings_applied {
        // A model or effort switch changes provider capabilities, context
        // budget, and prompt shaping for the request about to be built.
        // Re-derive the cached turn config so the next request uses the
        // effective settings; the in-flight request already finished with
        // its original settings.
        *turn_config =
            extract_turn_config(ctx.vt_cfg.as_ref(), ctx.is_planning_active(), ctx.renderer.supports_inline_ui());
        // Compaction may have shrunk history and injected a resume note;
        // rebase the turn baseline so later slicing (final response,
        // verification, TUI) cannot index into compacted-away messages.
        *turn_history_start_len = (*turn_history_start_len).min(ctx.working_history.len());
        tracing::info!(
            history_before = history_len_before_settings,
            history_after = ctx.working_history.len(),
            turn_history_start_len = *turn_history_start_len,
            "Rebased turn baseline after mid-turn settings/model switch"
        );
    }
    Ok(settings_applied)
}

/// Re-derive turn config after a Build<->Plan auto-switch mid-turn, so the
/// new phase's tool capability set applies from the next request.
pub(super) fn apply_mid_turn_mode_switch(
    ctx: &mut TurnContext<'_>,
    last_planning_active: &mut bool,
    turn_config: &mut PrecomputedTurnConfig,
) {
    // Build↔Plan auto-switch mid-turn: re-derive turn config so the new
    // phase is not left with the prior phase's capability snapshot.
    let planning_now = ctx.is_planning_active();
    if planning_now != *last_planning_active {
        *last_planning_active = planning_now;
        if planning_now {
            ctx.plan_session.start_turn();
            // Planning just became active inside a running turn: promote to
            // the stage and show the researching row once, since work is live.
            crate::agent::runloop::unified::planning_workflow_state::mark_planning_turn_started(
                ctx.renderer,
                ctx.handle,
            );
        }
        *turn_config = extract_turn_config(ctx.vt_cfg.as_ref(), planning_now, ctx.renderer.supports_inline_ui());
        if ctx.plan_session.is_interview_denied() {
            turn_config.request_user_input_enabled = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::agent::runloop::unified::session_settings::SessionSettingsControl;
    use vtcode_core::config::types::ReasoningEffortLevel;
    use vtcode_core::llm::provider::{self as uni, LLMProvider};

    fn supported_efforts(provider: &dyn LLMProvider, model: &str) -> Vec<ReasoningEffortLevel> {
        provider
            .supported_reasoning_efforts(model)
            .iter()
            .filter_map(|value| ReasoningEffortLevel::parse(value))
            .collect()
    }

    struct StubProvider {
        efforts: &'static [&'static str],
    }

    #[async_trait::async_trait]
    impl LLMProvider for StubProvider {
        fn name(&self) -> &str {
            "stub"
        }

        fn supports_streaming(&self) -> bool {
            false
        }

        async fn generate(&self, _request: uni::LLMRequest) -> Result<uni::LLMResponse, uni::LLMError> {
            panic!("stub provider never generates in settings tests")
        }

        fn supported_models(&self) -> Vec<String> {
            vec!["stub-model".to_string()]
        }

        fn supported_reasoning_efforts(&self, _model: &str) -> &'static [&'static str] {
            self.efforts
        }

        fn validate_request(&self, _request: &uni::LLMRequest) -> Result<(), uni::LLMError> {
            Ok(())
        }
    }

    #[test]
    fn supported_efforts_parses_provider_strings_and_drops_unknown() {
        let provider = StubProvider { efforts: &["low", "medium", "bogus"] };
        let efforts = supported_efforts(&provider, "stub-model");
        assert_eq!(efforts, vec![ReasoningEffortLevel::Low, ReasoningEffortLevel::Medium]);
    }

    #[test]
    fn supported_efforts_empty_when_provider_exposes_none() {
        let provider = StubProvider { efforts: &[] };
        assert!(supported_efforts(&provider, "stub-model").is_empty());
    }

    /// Drain controls through the real request-boundary entry point on a
    /// headless turn context. Returns (applied, live config, header, rendered).
    async fn drain_controls(
        controls: Vec<SessionSettingsControl>,
    ) -> (
        bool,
        Option<vtcode_core::config::loader::VTCodeConfig>,
        vtcode_ui::tui::app::InlineHeaderContext,
        String,
    ) {
        use crate::agent::runloop::unified::turn::turn_processing::test_support::TestTurnProcessingBacking;
        use crate::agent::runloop::welcome::SessionBootstrap;

        let mut backing = TestTurnProcessingBacking::new().await;
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        for control in controls {
            sender.send(control).expect("queue boundary control");
        }
        drop(sender);
        let mut header = vtcode_ui::tui::app::InlineHeaderContext::default();
        let bootstrap = SessionBootstrap::default();
        let manager = vtcode_core::core::threads::ThreadManager::new();
        let thread = manager.start_thread_with_identifier(
            "test-thread".to_string(),
            vtcode_core::core::threads::ThreadBootstrap::new(None),
        );
        let mut live_cfg: Option<vtcode_core::config::loader::VTCodeConfig> = None;
        let mut working_history = Vec::new();
        let applied = {
            let mut ctx = backing.turn_context_with(&mut working_history);
            ctx.vt_cfg = &mut live_cfg;
            ctx.settings = Some(super::super::ActiveSettingsContext {
                receiver: &mut receiver,
                header_context: &mut header,
                session_bootstrap: &bootstrap,
                thread_handle: &thread,
            });
            super::apply_pending_session_settings(&mut ctx)
                .await
                .expect("boundary drain succeeds")
        };
        let rendered = backing.rendered_inline_output();
        (applied, live_cfg, header, rendered)
    }

    #[tokio::test]
    async fn no_pending_controls_leaves_turn_untouched() {
        let (applied, live_cfg, header, rendered) = drain_controls(vec![]).await;

        assert!(!applied, "empty queue must report nothing applied");
        assert!(live_cfg.is_none());
        assert_eq!(header.reasoning, "unavailable");
        assert!(rendered.is_empty(), "nothing may render without a selection: {rendered}");
    }
}
