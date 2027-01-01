//! Transactional reasoning-effort updates for `/persistent`.
//!
//! Persistent mode is the session's configured reasoning effort
//! (`agent.reasoning_effort = "persistent"`), so toggling it is a config
//! change plus a header refresh — no provider client rebuild is needed
//! because effort is resolved per request. Only native OpenAI models that
//! advertise persistent reasoning may enable it.

use anyhow::{Context, Result, bail};
use vtcode_config::{ConfigManager, models::ProviderModelSupport};
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::{AgentConfig, ReasoningEffortLevel};
use vtcode_core::llm::provider::LLMProvider;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use super::{Session, SlashCommandControl};

pub(crate) async fn handle_toggle_persistent_mode(
    s: &mut Session<'_>,
    enable: Option<bool>,
) -> Result<SlashCommandControl> {
    let result = crate::main_helpers::load_workspace_config(&s.config.workspace)
        .and_then(|mut manager| apply_persistent_mode(s.config, s.vt_cfg, &mut manager, enable));
    match result {
        Ok(effort) => {
            s.header_context.reasoning = persistent_header_label(s.provider_client.as_ref(), effort);
            s.handle.set_header_context(s.header_context.clone());
            let message = if effort.is_persistent() {
                let deadline_note = match s.provider_client.persistent_deadline() {
                    Some(deadline) => {
                        format!(" Current window ends in {}.", deadline.remaining_label(chrono::Utc::now().timestamp()))
                    }
                    None => String::new(),
                };
                format!(
                    "Persistent mode on for {}: the model manages its own time toward a 24h deadline instead of a fixed reasoning effort. \
                     Persistent runs can use substantially more tokens. Saved for subsequent requests and sessions.{deadline_note}",
                    s.config.model
                )
            } else {
                format!(
                    "Persistent mode off: reasoning effort is `{effort}` for {}. Saved for subsequent requests and sessions.",
                    s.config.model
                )
            };
            s.renderer.line(MessageStyle::Info, &message)?;
        }
        Err(err) => s
            .renderer
            .line(MessageStyle::Error, &format!("Could not change persistent mode: {err:#}"))?,
    }
    Ok(SlashCommandControl::Continue)
}

/// Header reasoning label for the active effort after a `/persistent`
/// change: the countdown when the provider has reported a deadline,
/// otherwise the static mode label.
fn persistent_header_label(client: &dyn LLMProvider, effort: ReasoningEffortLevel) -> String {
    if !effort.is_persistent() {
        return effort.as_str().to_string();
    }
    match client.persistent_deadline() {
        Some(deadline) => format!("persistent · {}", deadline.remaining_label(chrono::Utc::now().timestamp())),
        None => "persistent (24h)".to_string(),
    }
}

fn apply_persistent_mode(
    config: &AgentConfig,
    vt_cfg: &mut Option<VTCodeConfig>,
    manager: &mut ConfigManager,
    enable: Option<bool>,
) -> Result<ReasoningEffortLevel> {
    let mut runtime_cfg = vt_cfg.as_ref().unwrap_or_else(|| manager.config()).clone();
    let is_native_openai = vtcode_config::models::Provider::OpenAI.name_matches(&config.provider);
    if runtime_cfg.custom_provider(&config.provider).is_some() || !is_native_openai {
        bail!(
            "/persistent supports native OpenAI only. Select a native GPT-6.3 Astra route with /model; saved preferences are unchanged."
        );
    }
    let enabled = enable.unwrap_or(runtime_cfg.agent.reasoning_effort != ReasoningEffortLevel::Persistent);
    if enabled && !vtcode_config::models::Provider::OpenAI.supports_persistent_reasoning(&config.model) {
        bail!(
            "/persistent on requires a model that supports persistent reasoning ({}). Select one with /model, or use /persistent off to clear this override.",
            vtcode_config::constants::models::openai::PERSISTENT_REASONING_MODELS.join(", ")
        );
    }
    let new_effort = if enabled {
        ReasoningEffortLevel::Persistent
    } else {
        default_effort_for_model(&config.model)
    };
    if runtime_cfg.agent.reasoning_effort == new_effort {
        return Ok(new_effort);
    }
    runtime_cfg.agent.reasoning_effort = new_effort;
    let mut persisted_cfg = manager.config().clone();
    persisted_cfg.agent.reasoning_effort = new_effort;
    manager.save_config(&persisted_cfg).context("Failed to save reasoning effort")?;
    *vt_cfg = Some(runtime_cfg);
    Ok(new_effort)
}

/// The effort an OpenAI model starts with, restored when persistent mode turns off.
fn default_effort_for_model(model: &str) -> ReasoningEffortLevel {
    match model {
        "gpt-5.6" => ReasoningEffortLevel::None,
        "gpt-5.1-mini" | "gpt-6-luna" | "gpt-6-sol" | "gpt-6.1-sol" | "gpt-6.1-terra" | "gpt-6.2-sol"
        | "gpt-oss-120b" | "gpt-oss-20b" => ReasoningEffortLevel::Medium,
        _ => ReasoningEffortLevel::High,
    }
}

#[cfg(test)]
#[path = "persistent/tests.rs"]
mod tests;
