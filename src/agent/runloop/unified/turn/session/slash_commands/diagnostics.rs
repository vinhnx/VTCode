use crate::agent::runloop::ui_list;
use crate::agent::runloop::ui_list::Tone;
use anyhow::{Context, Result};
use vtcode_config::loader::ConfigManager;
use vtcode_core::config::ToolPolicy;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::InlineListSelection;

use crate::agent::runloop::slash_commands::{SecretCommandAction, TerminalSetupAction};
use crate::agent::runloop::unified::diagnostics::{CheckupOptions, count_configured_hooks, run_checkup_diagnostics};
use crate::agent::runloop::unified::palettes::refresh_runtime_config;
use crate::agent::runloop::unified::setup_repairs as repairs;
use crate::agent::runloop::unified::ui_interaction::display_session_status;

use super::{Session, SlashCommandControl};

#[path = "diagnostics/memory.rs"]
pub(super) mod memory;

const CHECKUP_ACTION_PREFIX: &str = "checkup.action.";
const CHECKUP_ACTION_BACK: &str = "checkup.action.back";
const CHECKUP_ACTION_OPTIMIZE_PREFIX: &str = "checkup.optimize.";
const CHECKUP_ACTION_REPAIR_PREFIX: &str = "checkup.repair.";
const CHECKUP_ACTION_REPAIR_APPLY: &str = "checkup.repair.apply";

/// Identifies an applicable `/doctor` optimization the user can apply.
///
/// These are all reversible config mutations; `/doctor` confirms with the user
/// (via the selection modal) before mutating anything.
#[derive(Debug)]
struct CheckupRemediation {
    id: &'static str,
    title: String,
    subtitle: String,
    search_value: String,
}

/// Compute the optimizations that are currently applicable for the active config.
fn compute_checkup_remediations(vt_cfg: Option<&VTCodeConfig>) -> Vec<CheckupRemediation> {
    let Some(cfg) = vt_cfg else {
        return Vec::new();
    };
    let mut items = Vec::new();

    if !cfg.automation.full_auto.enabled {
        items.push(CheckupRemediation {
            id: "enable_auto_mode",
            title: "Enable auto mode".to_string(),
            subtitle: "Let VT Code run unattended ([automation.full_auto]).".to_string(),
            search_value: "optimize auto mode unattended full_auto".to_string(),
        });
    }

    if count_configured_hooks(&cfg.hooks.lifecycle) > 0 {
        items.push(CheckupRemediation {
            id: "disable_slow_hooks",
            title: "Disable lifecycle hooks".to_string(),
            subtitle: "Turn off configured hooks that can slow down runs.".to_string(),
            search_value: "optimize hooks slow disable".to_string(),
        });
    }

    if cfg.tools.default_policy != ToolPolicy::Allow {
        items.push(CheckupRemediation {
            id: "preapprove_readonly",
            title: "Pre-approve tool use".to_string(),
            subtitle: "Set tool policy to 'allow' so read-only commands stop prompting.".to_string(),
            search_value: "optimize tool policy allow preapprove prompt".to_string(),
        });
    }

    items
}

/// Apply a single optimization to the given config in place.
///
/// Pure and reversible: it only mutates the provided `VTCodeConfig` and returns a
/// human-readable description of what changed. Persistence is the caller's job.
fn apply_checkup_remediation_to_config(id: &str, cfg: &mut VTCodeConfig) -> Result<String> {
    match id {
        "enable_auto_mode" => {
            if cfg.automation.full_auto.enabled {
                return Ok("Auto mode is already enabled.".to_string());
            }
            cfg.automation.full_auto.enabled = true;
            Ok("Enabled auto mode ([automation.full_auto]).".to_string())
        }
        "disable_slow_hooks" => {
            let removed = count_configured_hooks(&cfg.hooks.lifecycle);
            if removed == 0 {
                return Ok("No lifecycle hooks are configured.".to_string());
            }
            let lifecycle = &mut cfg.hooks.lifecycle;
            lifecycle.session_start.clear();
            lifecycle.session_end.clear();
            lifecycle.subagent_start.clear();
            lifecycle.subagent_stop.clear();
            lifecycle.user_prompt_submit.clear();
            lifecycle.pre_tool_use.clear();
            lifecycle.post_tool_use.clear();
            lifecycle.permission_request.clear();
            lifecycle.pre_compact.clear();
            lifecycle.stop.clear();
            lifecycle.task_completion.clear();
            lifecycle.task_completed.clear();
            lifecycle.notification.clear();
            Ok(format!("Disabled {removed} lifecycle hook group(s)."))
        }
        "preapprove_readonly" => {
            if cfg.tools.default_policy == ToolPolicy::Allow {
                return Ok("Tool policy is already 'allow'.".to_string());
            }
            cfg.tools.default_policy = ToolPolicy::Allow;
            Ok("Set tool policy to 'allow' (read-only commands are pre-approved).".to_string())
        }
        other => anyhow::bail!("Unknown checkup optimization: {other}"),
    }
}

pub(crate) async fn handle_show_status(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    let tool_count = s.tools.read().await.len();
    let permission_mode = if s.vt_cfg.as_ref().is_some_and(|config| config.sandbox.is_full_access()) {
        "Full access (session only)"
    } else {
        "Configured"
    };
    s.renderer
        .line(MessageStyle::Info, &format!("Permission mode: {permission_mode}"))?;
    let active_instruction_directory = s
        .context_manager
        .active_instruction_directory_snapshot()
        .unwrap_or_else(|| s.config.workspace.clone());
    let instruction_context_paths = s.context_manager.instruction_context_paths_snapshot();
    display_session_status(
        &mut s.renderer,
        crate::agent::runloop::unified::ui_interaction::SessionStatusContext {
            config: s.config,
            vt_cfg: s.vt_cfg.as_ref(),
            active_instruction_directory: &active_instruction_directory,
            instruction_context_paths: &instruction_context_paths,
            message_count: s.runtime.state.messages.len(),
            stats: &mut s.session_stats,
            available_tools: tool_count,
            async_mcp_manager: s.async_mcp_manager.as_ref().map(|manager| manager.as_ref()),
            loaded_skills: &s.loaded_skills,
        },
    )
    .await?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_show_splash(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    let tool_count = s.tools.read().await.len();
    s.renderer.line(MessageStyle::Info, "VT Code connection wiring")?;
    s.renderer.line(MessageStyle::Info, "CLI runtime: ready")?;
    s.renderer
        .line(MessageStyle::Info, &format!("Workspace: {}", s.config.workspace.display()))?;
    s.renderer
        .line(MessageStyle::Info, &format!("Session: {}", s.active_thread_label))?;
    s.renderer
        .line(MessageStyle::Info, &format!("Registered tools: {tool_count}"))?;
    if let Some(bridge) = s.webmcp_bridge.as_ref() {
        if bridge.is_running() {
            s.renderer.line(
                MessageStyle::Info,
                &format!("WebMCP bridge: listening at {} for {}", bridge.endpoint(), bridge.pairing_origin()),
            )?;
        } else {
            s.renderer.line(MessageStyle::Warning, "WebMCP bridge: listener stopped")?;
        }
    } else {
        s.renderer
            .line(MessageStyle::Info, "WebMCP bridge: not started in this CLI session")?;
    }
    s.renderer.line(
        MessageStyle::Info,
        "Desktop handshake: inspect VT Code Desktop → Settings → Connections; a CLI session cannot observe a separate desktop client.",
    )?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_show_memory_config(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    if !s.renderer.supports_inline_ui() {
        memory::render_memory_config_lines(s).await?;
        s.renderer
            .line(MessageStyle::Info, "Run vtcode in a terminal for memory quick actions.")?;
        return Ok(SlashCommandControl::Continue);
    }

    if !super::ui::ensure_selection_ui_available(s, "opening memory settings")? {
        return Ok(SlashCommandControl::Continue);
    }

    memory::run_memory_modal(s).await
}

pub(crate) async fn handle_run_checkup(s: &mut Session<'_>, quick: bool) -> Result<SlashCommandControl> {
    run_checkup(s, quick).await?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_run_instruction_audit(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    let active_instruction_directory = s
        .context_manager
        .active_instruction_directory_snapshot()
        .unwrap_or_else(|| s.config.workspace.clone());
    let instruction_context_paths = s.context_manager.instruction_context_paths_snapshot();

    crate::agent::runloop::unified::instruction_audit::run_instruction_audit(
        &mut s.renderer,
        s.vt_cfg.as_ref(),
        &active_instruction_directory,
        &instruction_context_paths,
        &s.loaded_skills,
    )
    .await?;
    s.renderer.line_if_not_empty(MessageStyle::Output)?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_start_checkup_interactive(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    if !s.renderer.supports_inline_ui() {
        run_checkup(s, false).await?;
        return Ok(SlashCommandControl::Continue);
    }

    if !super::ui::ensure_selection_ui_available(s, "opening checkup")? {
        return Ok(SlashCommandControl::Continue);
    }

    show_checkup_actions_modal(s);
    let Some(selection) = super::ui::wait_for_list_modal_selection(s).await else {
        return Ok(SlashCommandControl::Continue);
    };

    let InlineListSelection::ConfigAction(action) = selection else {
        return Ok(SlashCommandControl::Continue);
    };

    if action == CHECKUP_ACTION_BACK {
        return Ok(SlashCommandControl::Continue);
    }

    if let Some(opt_id) = action.strip_prefix(CHECKUP_ACTION_OPTIMIZE_PREFIX) {
        return handle_apply_checkup_optimization(s, opt_id.to_string()).await;
    }

    if let Some(repair_id) = action.strip_prefix(CHECKUP_ACTION_REPAIR_PREFIX) {
        return handle_apply_setup_repair(s, repair_id.to_string()).await;
    }

    let Some(action_key) = action.strip_prefix(CHECKUP_ACTION_PREFIX) else {
        return Ok(SlashCommandControl::Continue);
    };
    match action_key {
        "quick" => run_checkup(s, true).await?,
        "full" => run_checkup(s, false).await?,
        _ => {}
    }

    Ok(SlashCommandControl::Continue)
}

async fn handle_apply_checkup_optimization(s: &mut Session<'_>, id: String) -> Result<SlashCommandControl> {
    let mut manager = ConfigManager::load_from_workspace(&s.config.workspace)
        .context("Failed to load the workspace config manager")?;
    let mut cfg = s.vt_cfg.clone().context("No active VT Code configuration to optimize")?;

    let description = apply_checkup_remediation_to_config(&id, &mut cfg)?;
    manager.save_config(&cfg)?;
    *s.vt_cfg = Some(cfg);

    s.renderer
        .line(MessageStyle::Status, &format!("[OK] {description} Configuration saved."))?;
    s.renderer.line_if_not_empty(MessageStyle::Output)?;

    // Re-run the checkup so the updated state is visible immediately.
    run_checkup(s, false).await?;
    Ok(SlashCommandControl::Continue)
}

async fn handle_apply_setup_repair(s: &mut Session<'_>, id: String) -> Result<SlashCommandControl> {
    let repair = repairs::compute_setup_repairs(&s.config.workspace)
        .into_iter()
        .find(|repair| repair.id == id);
    let Some(repair) = repair else {
        s.renderer
            .line(MessageStyle::Info, "That repair no longer applies; the setup changed.")?;
        return Ok(SlashCommandControl::Continue);
    };

    match repair.kind {
        repairs::SetupRepairKind::OpenModelPicker => {
            return super::ui::handle_start_model_selection(s).await;
        }
        repairs::SetupRepairKind::GuidedSecret { provider, .. } => {
            return super::secrets::handle_manage_secrets(s, SecretCommandAction::Add { provider, key_name: None })
                .await;
        }
        repairs::SetupRepairKind::SetConfig { .. }
        | repairs::SetupRepairKind::ScaffoldWorkspaceConfig
        | repairs::SetupRepairKind::ResetWorkspaceConfigWithBackup => {}
    }

    if !confirm_repair_with_preview(s, &repair).await? {
        return Ok(SlashCommandControl::Continue);
    }

    let description = repairs::apply_setup_repair(&s.config.workspace, &repair)?;
    refresh_runtime_config(s).await?;
    s.renderer.line(MessageStyle::Status, &format!("[OK] {description}"))?;
    s.renderer.line_if_not_empty(MessageStyle::Output)?;

    // Re-run the checkup so the updated state is visible immediately.
    run_checkup(s, false).await?;
    Ok(SlashCommandControl::Continue)
}

/// Preview-then-confirm for every direct repair: the modal shows exactly what
/// would change (target file, old → new values, created files, backups) and
/// applies only on an explicit Apply. Destructive repairs render danger
/// styling and preselect Back instead of Apply.
async fn confirm_repair_with_preview(s: &mut Session<'_>, repair: &repairs::SetupRepair) -> Result<bool> {
    let mut lines = Vec::from([format!("{} — {}", repair.title, repair.subtitle)]);
    lines.extend(repairs::preview_lines(repair));
    let (apply_tone, apply_badge) = if repair.destructive {
        (Tone::Danger, Some("Destructive".to_string()))
    } else {
        (Tone::Accent, None)
    };
    let back = || InlineListSelection::ConfigAction(CHECKUP_ACTION_BACK.to_string());
    let apply = || InlineListSelection::ConfigAction(CHECKUP_ACTION_REPAIR_APPLY.to_string());
    s.renderer.show_list_modal(
        "Preview repair",
        lines,
        Vec::from([
            ui_list::action(
                format!("Apply: {}", repair.title),
                "Apply exactly what is previewed above".to_string(),
                apply_badge,
                apply_tone,
                Some(apply()),
            )
            .with_search_value("repair preview apply yes".to_string()),
            ui_list::action("Back", "Close without applying".to_string(), None, Tone::Neutral, Some(back()))
                .with_search_value("back close cancel".to_string()),
        ]),
        Some(if repair.destructive { back() } else { apply() }),
        None,
    );
    let Some(selection) = super::ui::wait_for_list_modal_selection(s).await else {
        return Ok(false);
    };
    Ok(matches!(selection, InlineListSelection::ConfigAction(action) if action == CHECKUP_ACTION_REPAIR_APPLY))
}

async fn run_checkup(s: &mut Session<'_>, quick: bool) -> Result<()> {
    let provider_runtime = s.provider_client.name().to_string();
    run_checkup_diagnostics(
        &mut s.renderer,
        s.config,
        s.vt_cfg.as_ref(),
        &provider_runtime,
        s.async_mcp_manager.as_ref().map(|m| m.as_ref()),
        &s.linked_directories,
        Some(&s.loaded_skills),
        CheckupOptions { quick },
    )
    .await?;
    s.renderer.line_if_not_empty(MessageStyle::Output)?;
    Ok(())
}

pub(crate) async fn handle_terminal_setup(
    s: &mut Session<'_>,
    action: TerminalSetupAction,
) -> Result<SlashCommandControl> {
    use vtcode_tui_runtime::terminal_setup::{self, TerminalIconCommand};

    let renderer = &mut s.renderer;
    match action {
        TerminalSetupAction::Wizard => {
            terminal_setup::run_terminal_setup_wizard(renderer).await?;
            renderer.line_if_not_empty(MessageStyle::Output)?;
        }
        TerminalSetupAction::InstallIcon => terminal_setup::run_profile_icon_install(renderer)?,
        TerminalSetupAction::ResetIcon => terminal_setup::run_profile_icon_reset(renderer)?,
        TerminalSetupAction::Icon(TerminalIconCommand::Show) => terminal_setup::run_terminal_icon_show(renderer)?,
        TerminalSetupAction::Icon(TerminalIconCommand::Switch(icon)) => {
            terminal_setup::run_terminal_icon_switch(renderer, icon)?;
        }
    }
    Ok(SlashCommandControl::Continue)
}

fn show_checkup_actions_modal(s: &mut Session<'_>) {
    let mut items = vec![
        ui_list::action(
            "Run full checkup",
            "Run all checks: config, provider key, dependencies, MCP, links, and skills".to_string(),
            Some("Recommended".to_string()),
            Tone::Accent,
            Some(InlineListSelection::ConfigAction(format!("{CHECKUP_ACTION_PREFIX}full"))),
        )
        .with_search_value("checkup full all checks mcp dependencies".to_string()),
        ui_list::action(
            "Run quick checkup",
            "Run core checks only (skips dependencies, MCP, links, and skills)".to_string(),
            Some("Fast".to_string()),
            Tone::Accent,
            Some(InlineListSelection::ConfigAction(format!("{CHECKUP_ACTION_PREFIX}quick"))),
        )
        .with_search_value("checkup quick fast checks".to_string()),
        ui_list::action(
            "Back",
            "Close without running the checkup".to_string(),
            None,
            Tone::Neutral,
            Some(InlineListSelection::ConfigAction(CHECKUP_ACTION_BACK.to_string())),
        )
        .with_search_value("back close cancel".to_string()),
    ];

    for remediation in compute_checkup_remediations(s.vt_cfg.as_ref()) {
        items.push(
            ui_list::action(
                remediation.title,
                remediation.subtitle,
                Some("Optimization".to_string()),
                Tone::Accent,
                Some(InlineListSelection::ConfigAction(format!("{CHECKUP_ACTION_OPTIMIZE_PREFIX}{}", remediation.id))),
            )
            .with_search_value(remediation.search_value),
        );
    }

    for repair in repairs::compute_setup_repairs(&s.config.workspace) {
        let tone = if repair.destructive { Tone::Danger } else { Tone::Accent };
        items.push(
            ui_list::action(
                repair.title,
                repair.subtitle,
                Some("Repair".to_string()),
                tone,
                Some(InlineListSelection::ConfigAction(format!("{CHECKUP_ACTION_REPAIR_PREFIX}{}", repair.id))),
            )
            .with_search_value(repair.search_value),
        );
    }

    s.renderer.show_list_modal(
        "Checkup",
        vec!["Choose how to run the VT Code checkup.".to_string()],
        items,
        Some(InlineListSelection::ConfigAction(format!("{CHECKUP_ACTION_PREFIX}full"))),
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_with_hooks() -> VTCodeConfig {
        let mut cfg = VTCodeConfig::default();
        cfg.hooks.lifecycle.pre_tool_use.push(Default::default());
        cfg
    }

    #[test]
    fn no_remediations_when_config_is_already_optimized() {
        let mut cfg = VTCodeConfig::default();
        cfg.automation.full_auto.enabled = true;
        cfg.tools.default_policy = ToolPolicy::Allow;
        // lifecycle defaults to empty
        let items = compute_checkup_remediations(Some(&cfg));
        assert!(items.is_empty(), "unexpected: {items:?}");
    }

    #[test]
    fn none_config_yields_no_remediations() {
        assert!(compute_checkup_remediations(None).is_empty());
    }

    #[test]
    fn reports_all_three_when_unoptimized() {
        let cfg = cfg_with_hooks();
        let ids: Vec<&str> = compute_checkup_remediations(Some(&cfg)).iter().map(|r| r.id).collect();
        assert!(ids.contains(&"enable_auto_mode"));
        assert!(ids.contains(&"disable_slow_hooks"));
        assert!(ids.contains(&"preapprove_readonly"));
    }

    #[test]
    fn enable_auto_mode_mutates_config() {
        let mut cfg = VTCodeConfig::default();
        assert!(!cfg.automation.full_auto.enabled);
        let msg = apply_checkup_remediation_to_config("enable_auto_mode", &mut cfg).unwrap();
        assert!(cfg.automation.full_auto.enabled);
        assert!(msg.contains("Enabled"));
    }

    #[test]
    fn disable_slow_hooks_clears_all_vectors() {
        let mut cfg = cfg_with_hooks();
        let msg = apply_checkup_remediation_to_config("disable_slow_hooks", &mut cfg).unwrap();
        assert_eq!(count_configured_hooks(&cfg.hooks.lifecycle), 0);
        assert!(msg.contains("Disabled"));
    }

    #[test]
    fn preapprove_readonly_sets_allow_policy() {
        let mut cfg = VTCodeConfig::default();
        cfg.tools.default_policy = ToolPolicy::Prompt;
        let msg = apply_checkup_remediation_to_config("preapprove_readonly", &mut cfg).unwrap();
        assert_eq!(cfg.tools.default_policy, ToolPolicy::Allow);
        assert!(msg.contains("allow"));
    }

    #[test]
    fn unknown_remediation_id_errors() {
        let mut cfg = VTCodeConfig::default();
        assert!(apply_checkup_remediation_to_config("bogus", &mut cfg).is_err());
    }
}
