use std::sync::Arc;

use anyhow::Result;
use vtcode_core::exec::events::{
    HarnessEventItem, HarnessEventKind, ItemCompletedEvent, ThreadEvent, ThreadItem, ThreadItemDetails,
};
use vtcode_core::llm::provider as uni;
use vtcode_core::tools::handlers::ToolModelCapabilities;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use crate::agent::runloop::SkillCommandOutcome;
use crate::agent::runloop::unified::tool_catalog::tool_catalog_change_notifier;
use crate::agent::runloop::unified::turn::utils::{enforce_history_limits, truncate_message_content};
use crate::agent::runloop::unified::ui_interaction::start_loading_status;

use crate::agent::runloop::unified::turn::session::slash_commands::{Session, SlashCommandControl};

pub(super) async fn apply_skill_command_outcome(
    s: &mut Session<'_>,
    outcome: SkillCommandOutcome,
) -> Result<SlashCommandControl> {
    match outcome {
        SkillCommandOutcome::Handled { message } => {
            s.renderer.line(MessageStyle::Info, &message)?;
            Ok(SlashCommandControl::Continue)
        }
        SkillCommandOutcome::LoadSkill { skill, message } => {
            if let Err(e) = skill_runtime(s).activate_skill(&s.loaded_skills, skill).await {
                s.renderer
                    .line(MessageStyle::Error, &format!("Failed to activate skill: {e}"))?;
                return Ok(SlashCommandControl::Continue);
            }

            s.renderer.line(MessageStyle::Info, &message)?;
            Ok(SlashCommandControl::Continue)
        }
        SkillCommandOutcome::UnloadSkill { name } => {
            let removed = skill_runtime(s).deactivate_skill(&s.loaded_skills, &name).await?;
            let message = if removed {
                format!("Unloaded skill: {name}")
            } else {
                format!("Skill was not active: {name}")
            };
            s.renderer.line(MessageStyle::Info, &message)?;
            Ok(SlashCommandControl::Continue)
        }
        SkillCommandOutcome::UseSkill { skill, input } => {
            use vtcode_core::skills::execute_skill_with_sub_llm;

            let skill_name = skill.name().to_string();
            let status_message = skill_invocation_status_message(&skill_name);
            let available_tools = s.tools.read().await.clone();
            let model = s.config.model.clone();
            let loading_spinner = s
                .renderer
                .supports_inline_ui()
                .then(|| start_loading_status(&s.handle, &s.input_status_state, status_message.clone()));

            s.renderer.line(MessageStyle::Info, &status_message)?;

            let started = std::time::Instant::now();
            let run_result = execute_skill_with_sub_llm(
                &skill,
                input,
                s.provider_client.as_ref(),
                &mut s.tool_registry,
                available_tools,
                model,
            )
            .await;
            let usage = s.tool_registry.skill_usage();
            usage.record_activated(&skill_name, skill.variety);
            usage.record_run(&skill_name, started.elapsed(), run_result.is_ok());

            // The side loop runs outside any turn: record its outcome so a
            // `/skills use` run is never missing from the event log (session
            // 20261127T101930Z lost two queued skill runs without a trace).
            if let Some(emitter) = s.harness_emitter.as_ref() {
                let error = run_result.as_ref().err().map(|error| format!("{error:#}"));
                if let Err(emit_error) = emitter.emit(skill_command_completed_event(&skill_name, error.as_deref())) {
                    tracing::warn!(error = %emit_error, skill = %skill_name, "failed to record skill command event");
                }
            }
            match run_result {
                Ok(result) => {
                    drop(loading_spinner);
                    s.renderer.render_markdown_output(MessageStyle::Response, &result)?;
                    s.runtime
                        .state
                        .messages_mut()
                        .push(uni::Message::user(format!("/skills use {skill_name} [executed]")));

                    let limited = truncate_message_content(&result);
                    s.runtime.state.messages_mut().push(uni::Message::assistant(limited));
                    enforce_history_limits(s.runtime.state.messages_mut());
                    Ok(SlashCommandControl::Continue)
                }
                Err(e) => {
                    drop(loading_spinner);
                    s.renderer.line(MessageStyle::Error, &format!("Failed to execute skill: {e}"))?;
                    Ok(SlashCommandControl::Continue)
                }
            }
        }
        SkillCommandOutcome::UseBuiltInCommand { name, slash_name, input } => {
            let status_message = skill_invocation_status_message(&name);
            let loading_spinner = s
                .renderer
                .supports_inline_ui()
                .then(|| start_loading_status(&s.handle, &s.input_status_state, status_message.clone()));

            s.renderer.line(MessageStyle::Info, &status_message)?;
            let outcome =
                crate::agent::runloop::slash_commands::parse_command_skill(&slash_name, &input, &mut s.renderer)?;
            drop(loading_spinner);
            let control =
                crate::agent::runloop::unified::turn::session::slash_commands::handle_outcome(outcome, s).await?;
            if matches!(control, SlashCommandControl::BreakWithReason(_)) {
                s.renderer
                    .line(MessageStyle::Info, &format!("Built-in command skill '{name}' exited the session."))?;
            }
            Ok(control)
        }
        SkillCommandOutcome::Doctor => {
            let report = s.tool_registry.skill_usage().report();
            s.renderer.line(MessageStyle::Info, &report)?;
            Ok(SlashCommandControl::Continue)
        }
        SkillCommandOutcome::Error { message } => {
            s.renderer.line(MessageStyle::Error, &message)?;
            Ok(SlashCommandControl::Continue)
        }
    }
}

/// Longest failure text, in characters, a skill command event carries.
const SKILL_EVENT_ERROR_MAX_CHARS: usize = 500;

/// Durable record of a `/skills use` run, which executes in the skill side
/// loop outside any turn. Failure text is ANSI-stripped, redacted, and
/// bounded; the skill's own output stays in conversation history.
pub(super) fn skill_command_completed_event(skill_name: &str, error: Option<&str>) -> ThreadEvent {
    let mut item = HarnessEventItem::new(HarnessEventKind::SkillCommandCompleted);
    item.status = Some(if error.is_some() { "failed" } else { "completed" }.to_string());
    item.message = Some(match error {
        Some(error) => {
            let plain = vtcode_commons::sanitizer::redact_secrets(vtcode_commons::ansi::strip_ansi(error));
            let bounded = vtcode_commons::formatting::truncate_within(plain.trim(), SKILL_EVENT_ERROR_MAX_CHARS, "…");
            format!("skill '{skill_name}' failed: {bounded}")
        }
        None => format!("skill '{skill_name}' completed"),
    });
    ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem {
            context: None,
            id: format!("harness-{}", uuid::Uuid::new_v4()),
            details: ThreadItemDetails::Harness(Box::new(item)),
        },
    })
}

pub(super) fn skill_invocation_status_message(skill_name: &str) -> String {
    let invocation_target = skill_name
        .strip_prefix("cmd-")
        .map(|slash_name| format!("/{slash_name}"))
        .unwrap_or_else(|| skill_name.to_string());
    format!("Running {invocation_target}...")
}

fn skill_runtime(s: &mut Session<'_>) -> vtcode_core::tools::skills::SkillToolSessionRuntime {
    skill_runtime_for_session(&s.tool_registry, &s.tools, &s.tool_catalog, s.config, s.vt_cfg.as_ref())
}

pub(super) fn skill_runtime_for_session(
    tool_registry: &vtcode_core::tools::ToolRegistry,
    tools: &Arc<tokio::sync::RwLock<Vec<uni::ToolDefinition>>>,
    tool_catalog: &Arc<crate::agent::runloop::unified::tool_catalog::ToolCatalogState>,
    config: &vtcode_core::config::types::AgentConfig,
    vt_cfg: Option<&vtcode_core::config::loader::VTCodeConfig>,
) -> vtcode_core::tools::skills::SkillToolSessionRuntime {
    let tool_documentation_mode = vt_cfg.map(|cfg| cfg.agent.tool_documentation_mode).unwrap_or_default();

    vtcode_core::tools::skills::SkillToolSessionRuntime::new(
        Arc::new(tool_registry.clone()),
        Some(Arc::clone(tools)),
        tool_documentation_mode,
        ToolModelCapabilities::for_model_name(&config.model),
        Some(tool_catalog_change_notifier(tool_catalog)),
    )
    .with_tool_profile(configured_tool_profile(vt_cfg))
    .with_fork_executor(Arc::new(vtcode_core::skills::executor::ChildAgentSkillExecutor::new(
        Arc::new(tool_registry.clone()),
        vtcode_core::skills::executor::ForkSkillRuntimeConfig {
            workspace: config.workspace.clone(),
            model: config.model.clone(),
            api_key: config.api_key.clone(),
            vt_cfg: vt_cfg.cloned(),
        },
    )))
}

pub(super) fn configured_tool_profile(
    config: Option<&vtcode_core::config::loader::VTCodeConfig>,
) -> vtcode_core::config::ToolProfile {
    config.map(|cfg| cfg.tools.profile).unwrap_or_default()
}
