//! Stages of `hydrate_session_runtime`, extracted from the hydration
//! orchestrator in `runtime_hydration.rs`.

use super::*;

use std::sync::Arc;

#[allow(clippy::too_many_arguments, reason = "stage joins bootstrap enrichment inputs")]
pub(super) async fn enrich_session_bootstrap(
    session_state: &mut SessionState,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    resume: Option<&ResumeSession>,
    session_primary_agent_override: Option<&str>,
) -> (vtcode_core::config::ToolDocumentationMode, Option<String>) {
    let tool_documentation_mode = vt_cfg.map(|cfg| cfg.agent.tool_documentation_mode).unwrap_or_default();
    let resumed_primary_agent = resume
        .and_then(|r| r.snapshot().metadata.primary_agent.clone())
        .or_else(|| session_primary_agent_override.map(str::to_owned));

    // Enrich bootstrap metadata that required workspace scans.
    let full_bootstrap = prepare_session_bootstrap_with_mode(config, vt_cfg, None, SessionBootstrapMode::Full).await;
    session_state.session_bootstrap.prompt_addendum = full_bootstrap.prompt_addendum;
    if session_state.session_bootstrap.placeholder.is_none() {
        session_state.session_bootstrap.placeholder = full_bootstrap.placeholder;
    }

    // Deferred post-paint maintenance reads: update-cache and release-notes
    // file I/O moved off the first-paint path. Merge here so hydrated UI
    // (header highlights, update prompt, release notes) matches the prior
    // pre-paint behavior before the first model turn.
    // Join with nothing else here yet; both are local cache reads and cheap
    // relative to tool-registry init below, but keeping them out of
    // `initialize_session_critical` saves ~10-50ms on cold caches.
    if session_state.startup_update_check.cached_notice.is_none() {
        let deferred_check = load_startup_update_check();
        if let Some(notice) = deferred_check.cached_notice.as_ref() {
            append_notice_highlight(&mut session_state.session_bootstrap.header_highlights, notice);
        }
        // Preserve a background refresh request from the deferred check.
        if deferred_check.should_refresh {
            session_state.startup_update_check.should_refresh = true;
        }
        if session_state.startup_update_check.cached_notice.is_none() {
            session_state.startup_update_check.cached_notice = deferred_check.cached_notice;
        }
    }
    if session_state.session_bootstrap.release_highlights.is_none() {
        session_state.session_bootstrap.release_highlights = load_release_highlights_for_startup().await;
    }
    // Consent hint for entry points that bypass both wizards. Runs here
    // (post-paint hydration, where config reads are allowed) rather than on
    // the critical path; answered and grandfathered setups stay silent.
    crate::agent::runloop::welcome::append_bundled_skills_consent_highlight(
        &mut session_state.session_bootstrap.header_highlights,
        &config.workspace,
    );
    (tool_documentation_mode, resumed_primary_agent)
}

pub(super) async fn finish_approval_cache_setup(session_state: &mut SessionState) {
    // Finish deferred approval-cache setup off the paint path: create the
    // directory and load persisted patterns before the first model turn so
    // auto-approval history matches the prior pre-paint behavior. Fail-open:
    // an empty in-memory map is safe, writes self-ensure later.
    if let Ok(paths) = VtCodePaths::resolve() {
        if let Err(err) = paths.ensure_cache_child_dir("approval") {
            warn!("Failed to create approval cache directory during hydration: {err:#}");
        }
    } else {
        warn!("Failed to resolve approval cache paths during hydration");
    }
    session_state.execution.approval_recorder.reload().await;
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins registry, controller, and tool-catalog inputs"
)]
pub(super) async fn initialize_registry_tools_and_controller(
    session_state: &mut SessionState,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    full_auto: bool,
    resume: Option<&ResumeSession>,
    parent_session_id: &str,
    tool_documentation_mode: vtcode_core::config::ToolDocumentationMode,
) -> Result<Option<Arc<SubagentController>>> {
    let deferred_tool_policy = active_deferred_tool_policy(config, vt_cfg, &*session_state.provider_client);

    let Some(tool_registry) = session_state.tool_registry.as_mut() else {
        anyhow::bail!("session hydration requires the post-paint tool registry (complete_session_registry)");
    };
    // Attach the workspace policy manager skipped on the paint path before any
    // tool runs; evaluation fails open to metadata defaults until then.
    tool_registry.ensure_workspace_policy_manager(&config.workspace).await;
    tool_registry.initialize_async().await?;
    if let Some(cfg) = vt_cfg {
        tool_registry.set_computer_use_enabled(cfg.computer_use.enabled);
        if let Err(err) = tool_registry
            .apply_session_runtime_config(&cfg.commands, &cfg.permissions, &cfg.sandbox, &cfg.timeouts, &cfg.tools)
            .await
        {
            warn!("Failed to apply tool policies from config: {}", err);
        }
        maybe_attach_mcp_client(tool_registry, cfg, session_state.async_mcp_manager.as_ref()).await;
    }

    let workspace_trust_level = match session_state.session_bootstrap.acp_workspace_trust {
        Some(level) => Some(level.to_workspace_trust_level()),
        None => load_workspace_trust_level(&config.workspace)
            .await
            .context("Failed to determine workspace trust level for tool policy")?,
    };
    apply_workspace_trust_prompt_policy(tool_registry, full_auto, workspace_trust_level).await;

    let subagent_controller = if resume.is_none_or(ResumeSession::is_root_thread)
        && let Some(cfg) = vt_cfg
        && cfg.subagents.enabled
    {
        let workspace_gated = cfg.workspace_lifecycle_hooks.as_ref().is_some_and(|hooks| !hooks.is_empty())
            || session_state
                .active_primary_agent
                .active()
                .contributes_workspace_controlled_hooks();
        let controller_config = SubagentControllerConfig {
            workspace_root: config.workspace.clone(),
            parent_session_id: parent_session_id.to_string(),
            parent_model: config.model.clone(),
            parent_provider: config.provider.clone(),
            parent_reasoning_effort: config.reasoning_effort,
            api_key: config.api_key.clone(),
            vt_cfg: cfg.clone(),
            depth: 0,
            workspace_gated,
            exec_sessions: tool_registry.exec_session_manager(),
            pty_manager: tool_registry.pty_manager().clone(),
            managed_background_runtime: false,
        };
        // Reuse the critical-path discovery result when available so hydration
        // skips a second workspace/plugin scan; fall back to full discovery
        // for embedded callers without critical-path state.
        let controller_result = if let Some(discovered) = session_state.discovered_subagents.clone() {
            SubagentController::new_with_discovered(controller_config, discovered).await
        } else {
            SubagentController::new(controller_config).await
        };
        match controller_result {
            Ok(controller) => {
                controller.set_parent_messages(&session_state.conversation_history).await;
                let controller = Arc::new(controller);
                tool_registry.set_subagent_controller(controller.clone());
                if cfg.subagents.background.auto_restore
                    && let Err(err) = controller.restore_background_subagents().await
                {
                    warn!("Failed to restore background subagents: {}", err);
                }
                Some(controller)
            }
            Err(err) => {
                warn!("Failed to initialize subagent controller: {}", err);
                None
            }
        }
    } else {
        None
    };

    let cgp_mode = if full_auto {
        vtcode_core::tools::CgpRuntimeMode::Ci
    } else {
        vtcode_core::tools::CgpRuntimeMode::Interactive
    };
    tool_registry.enable_cgp_pipeline(cgp_mode).await;

    let tool_catalog = session_state.tool_catalog.clone();
    let anthropic_native_memory_enabled =
        active_anthropic_native_memory(config, vt_cfg, &*session_state.provider_client);
    let tools = session_state.tools.clone();
    {
        let next_tools = interactive_session_base_tools(
            tool_registry,
            &config.model,
            vt_cfg,
            tool_documentation_mode,
            deferred_tool_policy.clone(),
            anthropic_native_memory_enabled,
        )
        .await;
        *tools.write().await = next_tools;
    }
    tool_registry.attach_session_model_tools(tools.clone());
    let skill_setup = SkillSetupState {
        active_skills_map: session_state.loaded_skills.clone(),
    };
    register_skill_tools(
        tool_registry,
        &tools,
        &tool_catalog,
        config,
        vt_cfg,
        tool_documentation_mode,
        deferred_tool_policy.clone(),
        anthropic_native_memory_enabled,
        &skill_setup,
    )
    .await?;
    refresh_tool_snapshot(
        tool_registry,
        &tools,
        &tool_catalog,
        config,
        vt_cfg,
        tool_documentation_mode,
        &deferred_tool_policy,
    )
    .await;

    if full_auto && let Some(cfg) = vt_cfg {
        let session_tools_config = interactive_session_tools_config(
            &config.model,
            vt_cfg,
            tool_documentation_mode,
            deferred_tool_policy.clone(),
            anthropic_native_memory_enabled,
            tool_registry.is_planning_active(),
        );
        tool_registry
            .enable_full_auto_permission_for_session(&cfg.automation.full_auto.allowed_tools, session_tools_config)
            .await;
        session_state.full_auto_allowlist = Some(tool_registry.current_full_auto_allowlist().await.unwrap_or_default());
    }
    Ok(subagent_controller)
}

#[allow(
    clippy::too_many_arguments,
    reason = "stage joins prompt composition and primary-agent resolution inputs"
)]
pub(super) async fn compose_hydrated_prompt(
    session_state: &mut SessionState,
    context_manager: &mut ContextManager,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    full_auto: bool,
    primary_agent_explicitly_configured: bool,
    resumed_primary_agent: Option<String>,
    subagent_controller: &Option<Arc<SubagentController>>,
) -> Result<()> {
    session_state.metadata.trajectory = build_trajectory_logger(&config.workspace, vt_cfg).await;

    // The controller exists only when `vt_cfg` enabled subagents, and it was
    // built from that same config, so its limits are the ones advertised.
    let subagent_roster = match (subagent_controller.as_ref(), vt_cfg) {
        (Some(controller), Some(cfg)) => {
            let entries = controller
                .effective_specs()
                .await
                .into_iter()
                .filter(|spec| spec.is_subagent())
                .map(|spec| SubagentRosterEntry {
                    read_only: spec.is_read_only(),
                    name: spec.name,
                    description: spec.description,
                })
                .collect();
            SubagentRoster::for_root(entries, &cfg.subagents)
        }
        _ => None,
    };

    let composed = read_system_prompt(
        &config.workspace,
        session_state.session_bootstrap.prompt_addendum.as_deref(),
        subagent_roster.as_ref(),
    )
    .await;
    session_state.session_bootstrap.system_prompt_report = composed.report;
    session_state.base_system_prompt = composed.prompt.clone();
    context_manager.set_base_system_prompt(composed.prompt);
    context_manager.set_subagent_prompt_section(composed.subagent_section);

    if let Some(controller) = subagent_controller.as_ref() {
        // Controller specs are authoritative once constructed.
        session_state.active_primary_agent = active_primary_agent_from_specs_for_mode(
            &controller.effective_specs().await,
            vt_cfg,
            full_auto,
            primary_agent_explicitly_configured,
            resumed_primary_agent.clone(),
        )?;
    }
    Ok(())
}

pub(super) async fn apply_final_hydration_wiring(
    session_state: &mut SessionState,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
) -> Result<()> {
    if let Some(registry) = session_state.tool_registry.as_ref() {
        registry.set_matrix_coordinator(
            session_state.active_primary_agent.active().name()
                == vtcode_core::constants::defaults::COORDINATOR_PRIMARY_AGENT_NAME,
        );
        // Controller specs can re-resolve the active agent above; re-apply so
        // the overlay always matches the final selection (clear-first, so a
        // previous selection's Allow cannot survive).
        apply_primary_agent_tool_policy_overrides(registry, session_state.active_primary_agent.active()).await;
    }
    if let (Some(manager), Some(cfg)) = (session_state.async_mcp_manager.as_ref(), vt_cfg) {
        let mcp_config =
            session_mcp_config(Some(cfg), Some(session_state.active_primary_agent.active()), &config.workspace);
        manager.reconfigure(mcp_config).await?;
        if let Err(err) = manager.start_initialization() {
            warn!("MCP background initialization did not restart after session config merge: {err:#}");
        }
    }

    if let Some(cfg) = vt_cfg
        && cfg.context.dynamic.enabled
        && let Err(err) =
            vtcode_core::context::initialize_dynamic_context(&config.workspace, &cfg.context.dynamic).await
    {
        warn!("Failed to initialize dynamic context directories: {}", err);
    }
    Ok(())
}
