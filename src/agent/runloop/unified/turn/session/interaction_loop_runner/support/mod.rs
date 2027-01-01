use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use vtcode_config::models::{ModelId, Provider};
use vtcode_core::config::constants::tools as tool_names;
use vtcode_core::llm::ModelResolver;
use vtcode_core::llm::provider as uni;
use vtcode_core::scheduler::{DurableTaskStore, SchedulerDaemon};
use vtcode_core::tools::continuation::{PtyContinuationArgs, ReadChunkContinuationArgs};
use vtcode_core::tools::tool_intent::{VERIFIER_SHELL_FORM_NOTE, verifier_reference};
use vtcode_ui::tui::app::{ContentPart as UiContentPart, SubmittedInput};

use crate::agent::runloop::prompt::refine_user_prompt_if_enabled;
use crate::agent::runloop::unified::approval_prompts::ApprovalPrompts;
use crate::agent::runloop::unified::turn::Session;

const FALLBACK_ARGS_PREVIEW_LIMIT: usize = 240;

#[derive(Debug, Deserialize)]
struct ToolErrorPayloadHint {
    #[serde(default)]
    fallback_tool: Option<String>,
    #[serde(default)]
    fallback_tool_args: Option<Value>,
    #[serde(default)]
    is_recoverable: Option<bool>,
}

mod image_input;
mod recovery;

pub(in crate::agent::runloop::unified::turn) use image_input::selected_model_supports_image_input;
pub(super) use image_input::submitted_images_are_unsupported;
pub(super) use recovery::{
    fallback_args_preview, stalled_follow_up_recovery_prompt, stalled_verification_resume_directive,
};
mod message_content;
pub(super) use message_content::build_user_message_content;
#[cfg(test)]
use message_content::{
    append_agent_reference_metadata, append_file_reference_metadata, append_submitted_attachments,
    build_file_reference_metadata, supports_native_openai_file_inputs,
};

/// Publish non-draining progress snapshots for detached/background commands
/// so their transcript card follows the child as output arrives.
pub(super) fn emit_detached_exec_progress(s: &Session<'_>) {
    let Some(emitter) = s.harness_emitter.as_ref() else {
        return;
    };
    for update in s.tool_registry.exec_session_manager().drain_detached_progress_updates() {
        let _ = emitter.emit_detached_exec_progress(update.session_id.as_str(), update.preview);
    }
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

pub(super) fn sync_mcp_approval_prompts(s: &Session<'_>) {
    if let (Some(manager), Some(cfg)) = (s.async_mcp_manager.as_ref(), s.vt_cfg.as_ref()) {
        manager.set_approval_prompts(ApprovalPrompts::from_config(Some(cfg)));
    }
}

pub(super) fn scheduler_enabled(s: &Session<'_>) -> bool {
    let enabled = s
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

#[cfg(test)]
mod tests;
