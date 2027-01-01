//! Agent Legibility:
//! - Entrypoint: `run_memory_modal` owns the diagnostics memory workflow for settings, cleanup, and lightweight-model routing.
//! - Common changes:
//!   - Persistent-memory modal actions stay in this root, while config persistence and prompt helpers live in `memory/` support modules.
//!   - Shared slash-command UI helpers remain in the surrounding diagnostics and UI modules.
//! - Constraints: This file is still part of active TD-005 debt; keep new modal branches factored into named helpers rather than extending the root flow.
//! - Verify: `cargo check -p vtcode && cargo test -p vtcode slash_commands`

#[path = "memory/config_persistence.rs"]
pub(crate) mod config_persistence;
#[path = "memory/navigation.rs"]
mod navigation;
#[path = "memory/presentation.rs"]
mod presentation;
use crate::agent::runloop::unified::turn::session::ask::TextQuestion;
use anyhow::{Context, Result, bail};
use vtcode_core::persistent_memory::{
    PersistentMemoryStatus, cleanup_persistent_memory, persistent_memory_status, rebuild_persistent_memory_summary,
    scaffold_persistent_memory,
};
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::InlineListSelection;

use crate::agent::runloop::unified::ui_interaction::start_loading_status;

use self::config_persistence::{
    parse_positive_usize, persist_user_directory_override, persist_workspace_config_change,
    set_workspace_instruction_excludes, set_workspace_instruction_import_depth, set_workspace_memory_auto_write,
    set_workspace_memory_byte_limit, set_workspace_memory_enabled, set_workspace_memory_line_limit,
    set_workspace_small_model_for_memory, set_workspace_small_model_model,
};
use self::navigation::handle_memory_navigation_action;
use self::presentation::{memory_lightweight_route_info, render_common_memory_status, show_memory_actions_modal};
use super::super::ui::wait_for_list_modal_selection;
use super::{Session, SlashCommandControl};

const MEMORY_ACTION_PREFIX: &str = "memory.action.";
const MEMORY_ACTION_BACK: &str = "memory.action.back";
const MEMORY_LIGHTWEIGHT_MODEL_PREFIX: &str = "lightweight_model:";

pub(super) async fn run_memory_modal(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    loop {
        let agent_config = s.vt_cfg.as_ref().map(|cfg| cfg.agent.clone()).unwrap_or_default();
        let cfg = agent_config.persistent_memory.clone();
        let ws = s.config.workspace.clone();
        let memory_status = tokio::task::spawn_blocking(move || persistent_memory_status(&cfg, &ws))
            .await
            .context("Persistent memory status task panicked")??;
        show_memory_actions_modal(s, &memory_status);
        let Some(selection) = wait_for_list_modal_selection(s).await else {
            return Ok(SlashCommandControl::Continue);
        };
        let InlineListSelection::ConfigAction(action) = selection else {
            return Ok(SlashCommandControl::Continue);
        };
        if action == MEMORY_ACTION_BACK {
            return Ok(SlashCommandControl::Continue);
        }

        let Some(action_key) = action.strip_prefix(MEMORY_ACTION_PREFIX) else {
            return Ok(SlashCommandControl::Continue);
        };
        if let Some(control) = handle_memory_action(s, action_key, &memory_status).await? {
            return Ok(control);
        }
    }
}

pub(super) async fn render_memory_config_lines(s: &mut Session<'_>) -> Result<()> {
    let agent_config = s.vt_cfg.as_ref().map(|cfg| cfg.agent.clone()).unwrap_or_default();
    let cfg = agent_config.persistent_memory.clone();
    let ws = s.config.workspace.clone();
    let memory_status = tokio::task::spawn_blocking(move || persistent_memory_status(&cfg, &ws))
        .await
        .context("Persistent memory status task panicked")??;
    let lightweight_route = memory_lightweight_route_info(s.config, s.vt_cfg.as_ref());

    s.renderer.line(MessageStyle::Info, "Memory Settings")?;
    render_common_memory_status(s, &memory_status)?;
    s.renderer.line(
        MessageStyle::Info,
        &format!(
            "Startup budgets: {} lines, {} bytes",
            agent_config.persistent_memory.startup_line_limit, agent_config.persistent_memory.startup_byte_limit
        ),
    )?;
    s.renderer.line(
        MessageStyle::Info,
        &format!(
            "Import depth: {} | instruction excludes: {}",
            agent_config.instruction_import_max_depth,
            agent_config.instruction_excludes.len()
        ),
    )?;
    s.renderer
        .line(MessageStyle::Info, &format!("Memory triage model: {}", lightweight_route.configured_label))?;
    s.renderer
        .line(MessageStyle::Info, &format!("Effective route: {}", lightweight_route.effective_label))?;
    if let Some(warning) = lightweight_route.warning {
        s.renderer.line(MessageStyle::Warning, &format!("Route warning: {warning}"))?;
    }

    Ok(())
}
async fn handle_memory_action(
    s: &mut Session<'_>,
    action_key: &str,
    memory_status: &PersistentMemoryStatus,
) -> Result<Option<SlashCommandControl>> {
    if let Some(control) = handle_memory_navigation_action(s, action_key, memory_status).await? {
        return Ok(Some(control));
    }

    if let Some(selection) = action_key.strip_prefix(MEMORY_LIGHTWEIGHT_MODEL_PREFIX) {
        let model = match selection {
            "auto" => String::new(),
            "main" => s.config.model.clone(),
            explicit => explicit.to_string(),
        };
        persist_workspace_config_change(s, move |root| {
            set_workspace_small_model_model(root, model);
            Ok(())
        })
        .await?;
        s.renderer.line(MessageStyle::Info, "Updated the memory triage model.")?;
        return Ok(None);
    }

    match action_key {
        "toggle_enabled" => {
            let enabled = s
                .vt_cfg
                .as_ref()
                .map(vtcode_core::config::loader::VTCodeConfig::persistent_memory_enabled)
                .unwrap_or(true);
            persist_workspace_config_change(s, move |root| {
                set_workspace_memory_enabled(root, !enabled);
                Ok(())
            })
            .await?;
            s.renderer.line(MessageStyle::Info, "Toggled persistent memory.")?;
        }
        "toggle_auto_write" => {
            let auto_write = s
                .vt_cfg
                .as_ref()
                .map(|cfg| cfg.agent.persistent_memory.auto_write)
                .unwrap_or(true);
            persist_workspace_config_change(s, move |root| {
                set_workspace_memory_auto_write(root, !auto_write);
                Ok(())
            })
            .await?;
            s.renderer.line(MessageStyle::Info, "Toggled auto-write.")?;
        }
        "toggle_small_model" => {
            let enabled = s
                .vt_cfg
                .as_ref()
                .map(|cfg| cfg.agent.small_model.use_for_memory)
                .unwrap_or(true);
            persist_workspace_config_change(s, move |root| {
                set_workspace_small_model_for_memory(root, !enabled);
                Ok(())
            })
            .await?;
            s.renderer.line(MessageStyle::Info, "Toggled lightweight memory routing.")?;
        }
        "set_lines" => {
            let current = s
                .vt_cfg
                .as_ref()
                .map(|cfg| cfg.agent.persistent_memory.startup_line_limit)
                .unwrap_or(200);
            let Some(value) = s
                .ask_required_text(TextQuestion {
                    title: "Startup Line Limit",
                    question: "Enter the number of `memory_summary.md` lines to inject at startup.",
                    label: "Lines",
                    placeholder: &current.to_string(),
                    default: Some(current.to_string()),
                })
                .await?
            else {
                return Ok(None);
            };
            let parsed = parse_positive_usize(&value, "startup line limit")?;
            persist_workspace_config_change(s, move |root| set_workspace_memory_line_limit(root, parsed)).await?;
            s.renderer.line(MessageStyle::Info, "Updated startup line limit.")?;
        }
        "set_bytes" => {
            let current = s
                .vt_cfg
                .as_ref()
                .map(|cfg| cfg.agent.persistent_memory.startup_byte_limit)
                .unwrap_or(25_600);
            let Some(value) = s
                .ask_required_text(TextQuestion {
                    title: "Startup Byte Limit",
                    question: "Enter the byte budget loaded from `memory_summary.md` at startup.",
                    label: "Bytes",
                    placeholder: &current.to_string(),
                    default: Some(current.to_string()),
                })
                .await?
            else {
                return Ok(None);
            };
            let parsed = parse_positive_usize(&value, "startup byte limit")?;
            persist_workspace_config_change(s, move |root| set_workspace_memory_byte_limit(root, parsed)).await?;
            s.renderer.line(MessageStyle::Info, "Updated startup byte limit.")?;
        }
        "set_import_depth" => {
            let current = s.vt_cfg.as_ref().map(|cfg| cfg.agent.instruction_import_max_depth).unwrap_or(5);
            let Some(value) = s
                .ask_required_text(TextQuestion {
                    title: "Instruction Import Depth",
                    question: "Enter the maximum recursive `@path` import depth for AGENTS.md and rules.",
                    label: "Depth",
                    placeholder: &current.to_string(),
                    default: Some(current.to_string()),
                })
                .await?
            else {
                return Ok(None);
            };
            let parsed = parse_positive_usize(&value, "instruction import depth")?;
            persist_workspace_config_change(s, move |root| set_workspace_instruction_import_depth(root, parsed))
                .await?;
            s.renderer.line(MessageStyle::Info, "Updated instruction import depth.")?;
        }
        "set_directory_override" => {
            let placeholder = memory_status.directory.display().to_string();
            let Some(value) = s
                .ask_text(TextQuestion {
                    title: "Directory Override",
                    question: "Enter a user-level persistent memory directory override.",
                    label: "Directory",
                    placeholder: &placeholder,
                    default: s
                        .vt_cfg
                        .as_ref()
                        .and_then(|cfg| cfg.agent.persistent_memory.directory_override.clone()),
                })
                .await?
            else {
                return Ok(None);
            };
            persist_user_directory_override(s, Some(value.trim().to_string())).await?;
            s.renderer
                .line(MessageStyle::Info, "Updated the user memory directory override.")?;
        }
        "clear_directory_override" => {
            persist_user_directory_override(s, None).await?;
            s.renderer
                .line(MessageStyle::Info, "Cleared the user memory directory override.")?;
        }
        "add_instruction_exclude" => {
            let Some(value) = s
                .ask_required_text(TextQuestion {
                    title: "Instruction Exclude",
                    question: "Add an exclude glob for AGENTS.md or `.vtcode/rules/` discovery.",
                    label: "Pattern",
                    placeholder: "**/other-team/.vtcode/rules/**",
                    default: None,
                })
                .await?
            else {
                return Ok(None);
            };
            let value = value.trim().to_string();
            let mut excludes = s
                .vt_cfg
                .as_ref()
                .map(|cfg| cfg.agent.instruction_excludes.clone())
                .unwrap_or_default();
            if !excludes.iter().any(|entry| entry == &value) {
                excludes.push(value);
            }
            persist_workspace_config_change(s, move |root| {
                set_workspace_instruction_excludes(root, excludes);
                Ok(())
            })
            .await?;
            s.renderer.line(MessageStyle::Info, "Added instruction exclude.")?;
        }
        "remove_instruction_exclude" => {
            let Some(value) = s
                .ask_required_text(TextQuestion {
                    title: "Remove Instruction Exclude",
                    question: "Enter the exact exclude pattern to remove.",
                    label: "Pattern",
                    placeholder: "**/other-team/.vtcode/rules/**",
                    default: None,
                })
                .await?
            else {
                return Ok(None);
            };
            let value = value.trim().to_string();
            let mut excludes = s
                .vt_cfg
                .as_ref()
                .map(|cfg| cfg.agent.instruction_excludes.clone())
                .unwrap_or_default();
            excludes.retain(|entry| entry != &value);
            persist_workspace_config_change(s, move |root| {
                set_workspace_instruction_excludes(root, excludes);
                Ok(())
            })
            .await?;
            s.renderer.line(MessageStyle::Info, "Removed matching instruction excludes.")?;
        }
        "scaffold" => {
            let persistent_memory_config = s
                .vt_cfg
                .as_ref()
                .map(|cfg| cfg.agent.persistent_memory.clone())
                .unwrap_or_default();
            s.renderer.line(MessageStyle::Info, "Scaffolding persistent memory files...")?;
            let spinner = start_loading_status(&s.handle, &s.input_status_state, "Scaffolding memory files...");
            let status = scaffold_persistent_memory(&persistent_memory_config, &s.config.workspace)
                .await?
                .context("Persistent memory is disabled.")?;
            drop(spinner);
            s.renderer
                .line(MessageStyle::Info, &format!("Scaffolded memory files under {}.", status.directory.display()))?;
        }
        "cleanup" => {
            s.renderer.line(MessageStyle::Info, "Cleaning persistent memory...")?;
            let spinner = start_loading_status(&s.handle, &s.input_status_state, "Cleaning persistent memory...");
            let report = cleanup_persistent_memory(s.config, s.vt_cfg.as_ref())
                .await?
                .context("Persistent memory is disabled.")?;
            drop(spinner);
            s.renderer.line(
                MessageStyle::Info,
                &format!(
                    "Cleaned persistent memory under {}. Rewritten facts: {}. Removed rollout files: {}.",
                    report.directory.display(),
                    report.rewritten_facts,
                    report.removed_rollout_files
                ),
            )?;
        }
        "rebuild" => {
            s.renderer.line(MessageStyle::Info, "Rebuilding persistent memory summary...")?;
            let spinner = start_loading_status(&s.handle, &s.input_status_state, "Rebuilding memory summary...");
            rebuild_persistent_memory_summary(s.config, s.vt_cfg.as_ref())
                .await?
                .context("Persistent memory is disabled.")?;
            drop(spinner);
            s.renderer.line(MessageStyle::Info, "Rebuilt memory summary and registry.")?;
        }
        "rebuild_batch" => {
            let (max_sessions, concurrency) = vtcode_core::persistent_memory::batch_parameters_from_config(
                s.vt_cfg.as_ref().map(|cfg| &cfg.agent.persistent_memory),
            );
            s.renderer.line(
                MessageStyle::Info,
                &format!("Batch-extracting memory from up to {max_sessions} recent sessions..."),
            )?;
            let spinner =
                start_loading_status(&s.handle, &s.input_status_state, "Batch extracting memory from past sessions...");
            let report = vtcode_core::persistent_memory::run_batch_memory_extraction(
                s.config,
                s.vt_cfg.as_ref(),
                s.config.workspace.as_path(),
                max_sessions,
                concurrency,
            )
            .await
            .map_err(|error| anyhow::anyhow!("{error:#}"))?;
            drop(spinner);
            s.renderer.line(
                MessageStyle::Info,
                &format!(
                    "Scanned {} sessions ({} contributed facts, {} active skipped); {} unique candidates.",
                    report.sessions_scanned,
                    report.sessions_with_facts,
                    report.active_sessions_skipped,
                    report.candidate_facts,
                ),
            )?;
            if let Some(write) = report.write_report {
                s.renderer.line(
                    MessageStyle::Info,
                    &format!(
                        "Consolidated memory under {} ({} facts added).",
                        write.directory.display(),
                        write.added_facts
                    ),
                )?;
            } else {
                s.renderer.line(MessageStyle::Info, "No new candidate facts to consolidate.")?;
            }
        }
        _ => bail!("Unknown memory action: {action_key}"),
    }

    Ok(None)
}
