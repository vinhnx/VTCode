use std::fs;

use anyhow::{Context, Result};
use tempfile::Builder as TempFileBuilder;
use toml::Value as TomlValue;
use vtcode_core::config::loader::ConfigManager;
use vtcode_tui_runtime::terminal_setup::terminal_app::{EditorLaunchConfig, TerminalAppLauncher};
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use crate::agent::runloop::slash_commands::CompactConversationCommand;
use crate::agent::runloop::unified::model_switch_compaction::clear_cross_model_reasoning_items;
use crate::agent::runloop::unified::palettes::refresh_runtime_config;

use super::config_toml::{edit_toml_value, ensure_child_table, preferred_workspace_config_path};
use super::{Session, SlashCommandControl};
use crate::agent::runloop::unified::external_editor::run_blocking_with_event_loop_suspended;

pub(crate) async fn handle_compact_conversation(
    s: &mut Session<'_>,
    command: CompactConversationCommand,
) -> Result<SlashCommandControl> {
    match command {
        CompactConversationCommand::Run { options, native_only } => {
            if native_only && !manual_compaction_available(s)? {
                return Ok(SlashCommandControl::Continue);
            }
            execute_manual_compaction(s, options, native_only).await
        }
        CompactConversationCommand::EditDefaultPrompt => {
            edit_default_prompt(s).await?;
            Ok(SlashCommandControl::Continue)
        }
        CompactConversationCommand::ResetDefaultPrompt => {
            reset_default_prompt(s).await?;
            Ok(SlashCommandControl::Continue)
        }
    }
}

async fn edit_default_prompt(s: &mut Session<'_>) -> Result<()> {
    let editor_config = s.vt_cfg.as_ref().map(|config| config.tools.editor.clone()).unwrap_or_default();
    if !editor_config.enabled {
        s.renderer
            .line(MessageStyle::Warning, "External editor is disabled (`tools.editor.enabled = false`).")?;
        return Ok(());
    }

    let initial_prompt = current_default_prompt(s).unwrap_or_default();
    let temp_file = TempFileBuilder::new()
        .prefix("vtcode-compact-prompt-")
        .suffix(".md")
        .tempfile_in(&s.config.workspace)
        .context("Failed to create temporary prompt file")?;
    fs::write(temp_file.path(), initial_prompt).context("Failed to seed temporary prompt file")?;

    let launcher = TerminalAppLauncher::new(s.config.workspace.clone());
    let launch_config = EditorLaunchConfig {
        preferred_editor: if editor_config.preferred_editor.trim().is_empty() {
            None
        } else {
            Some(editor_config.preferred_editor.clone())
        },
        wait_for_editor: true,
    };
    let temp_path = temp_file.path().to_path_buf();

    run_blocking_with_event_loop_suspended(&s.handle, editor_config.suspend_tui, move || {
        launcher.launch_editor_with_config(Some(temp_path.clone()), launch_config)
    })
    .await
    .context("Failed to launch editor")?;

    let edited = fs::read_to_string(temp_file.path()).context("Failed to read edited compaction prompt")?;
    persist_default_prompt(s, trimmed_optional(edited)).await?;
    s.renderer
        .line(MessageStyle::Info, "Saved workspace default manual compaction prompt.")?;
    Ok(())
}

async fn reset_default_prompt(s: &mut Session<'_>) -> Result<()> {
    persist_default_prompt(s, None).await?;
    s.renderer
        .line(MessageStyle::Info, "Reset workspace default manual compaction prompt.")?;
    Ok(())
}

async fn persist_default_prompt(s: &mut Session<'_>, value: Option<String>) -> Result<()> {
    let manager =
        ConfigManager::load_from_workspace(&s.config.workspace).context("Failed to load VT Code configuration")?;
    let workspace_config_path = preferred_workspace_config_path(&manager, &s.config.workspace);
    edit_toml_value(&workspace_config_path, |root| {
        set_manual_compaction_prompt(root, value);
        Ok(())
    })?;
    refresh_runtime_config(s).await
}

async fn execute_manual_compaction(
    s: &mut Session<'_>,
    options: vtcode_core::compaction::ManualCompactionOptions,
    native_only: bool,
) -> Result<SlashCommandControl> {
    if s.runtime.state.messages.is_empty() {
        s.renderer.line(MessageStyle::Info, "No conversation history to compact.")?;
        return Ok(SlashCommandControl::Continue);
    }

    if s.session_stats.resumed_route_switch.is_some() {
        // The history still carries reasoning items of the route it was saved
        // on, which this one rejects.
        clear_cross_model_reasoning_items(s.runtime.state.messages_mut());
    }
    let resolved_options = resolve_manual_compaction_options(s, options);
    let harness_snapshot = s.tool_registry.harness_context_snapshot();
    // Own the transcript progress row while the compaction engine is running.
    let progress = crate::agent::runloop::unified::turn::compaction::CompactionProgressGuard::start(
        &s.handle,
        crate::agent::runloop::unified::turn::compaction::estimate_history_tokens(s.runtime.state.messages_mut()),
    );
    let outcome = crate::agent::runloop::unified::turn::compaction::compact_history(
        crate::agent::runloop::unified::turn::compaction::CompactionContext::new(
            s.provider_client.as_ref(),
            &s.config.model,
            &harness_snapshot.session_id,
            &s.turn_run_id.0,
            &s.config.workspace,
            s.vt_cfg.as_ref(),
            s.lifecycle_hooks.as_ref(),
            s.harness_emitter.as_ref(),
        ),
        crate::agent::runloop::unified::turn::compaction::CompactionState::new(
            s.runtime.state.messages_mut(),
            &mut s.session_stats,
            &mut s.context_manager,
        ),
        crate::agent::runloop::unified::turn::compaction::CompactionRequest::Manual {
            options: resolved_options,
            native_only,
        },
    )
    .await;
    let elapsed = progress.finish();

    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(err) => {
            tracing::warn!(error = %crate::agent::runloop::unified::turn::compaction::format_compaction_error_details(&err), "Manual context compaction failed");
            let label = crate::agent::runloop::unified::turn::compaction::format_compaction_failed(elapsed, &err);
            s.renderer.line(MessageStyle::Error, &label)?;
            return Ok(SlashCommandControl::Continue);
        }
    };

    let Some(outcome) = outcome else {
        let label = crate::agent::runloop::unified::turn::compaction::format_already_compact(elapsed);
        s.renderer.line(MessageStyle::Info, &label)?;
        return Ok(SlashCommandControl::Continue);
    };

    s.session_stats.auto_compact_suppressed = false;

    let label = crate::agent::runloop::unified::turn::compaction::format_compacted_summary(
        outcome.estimated_tokens_before,
        outcome.estimated_tokens_after,
        outcome.mode.as_str(),
        elapsed,
    );
    s.renderer.line(MessageStyle::Info, &label)?;
    Ok(SlashCommandControl::Continue)
}

fn resolve_manual_compaction_options(
    s: &mut Session<'_>,
    options: vtcode_core::compaction::ManualCompactionOptions,
) -> vtcode_core::compaction::ManualCompactionOptions {
    let default_prompt = current_default_prompt(s);
    vtcode_core::compaction::ManualCompactionOptions {
        instructions: options.instructions.and_then(trimmed_optional).or(default_prompt),
        max_output_tokens: options.max_output_tokens,
        reasoning_effort: options.reasoning_effort,
        allow_reasoning_effort_downgrade: options.allow_reasoning_effort_downgrade,
        verbosity: options.verbosity,
    }
}

fn current_default_prompt(s: &mut Session<'_>) -> Option<String> {
    s.vt_cfg
        .as_ref()
        .and_then(|cfg| cfg.provider.openai.manual_compaction.instructions.clone())
        .and_then(trimmed_optional)
}

fn manual_compaction_available(s: &mut Session<'_>) -> Result<bool> {
    if s.provider_client.supports_manual_openai_compaction(&s.config.model) {
        return Ok(true);
    }

    let message = s.provider_client.manual_openai_compaction_unavailable_message(&s.config.model);
    s.renderer.line(MessageStyle::Error, &message)?;
    Ok(false)
}

fn trimmed_optional(value: String) -> Option<String> {
    let trimmed = value.trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn set_manual_compaction_prompt(root_table: &mut toml::map::Map<String, TomlValue>, value: Option<String>) {
    match value {
        Some(value) => {
            let provider_table = ensure_child_table(root_table, "provider");
            let openai_table = ensure_child_table(provider_table, "openai");
            let manual_table = ensure_child_table(openai_table, "manual_compaction");
            manual_table.insert("instructions".to_string(), TomlValue::String(value));
        }
        None => {
            let remove_openai_table = {
                let provider_table = ensure_child_table(root_table, "provider");
                let openai_table = ensure_child_table(provider_table, "openai");
                let remove_manual_table = {
                    let manual_table = ensure_child_table(openai_table, "manual_compaction");
                    manual_table.remove("instructions");
                    manual_table.is_empty()
                };
                if remove_manual_table {
                    openai_table.remove("manual_compaction");
                }
                openai_table.is_empty()
            };
            if remove_openai_table {
                let remove_provider_table = {
                    let provider_table = ensure_child_table(root_table, "provider");
                    provider_table.remove("openai");
                    provider_table.is_empty()
                };
                if remove_provider_table {
                    root_table.remove("provider");
                }
            }
        }
    }
}
