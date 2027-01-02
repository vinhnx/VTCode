use crate::agent::runloop::unified::status_line;
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::turn::turn_processing::resolve_effective_request_model;

/// Refresh UI-facing runtime state on the interaction loop's cadence.
///
/// This boundary owns only status and title synchronization; turn
/// execution and MCP lifecycle remain in the orchestration loop.
pub(super) async fn refresh_interaction_ui(s: &mut Session<'_>, config_reloaded: bool) {
    refresh_runtime_counters(s).await;
    refresh_status_line(s, config_reloaded).await;
    refresh_balance(s).await;
    sync_terminal_title(s);
}

async fn refresh_runtime_counters(s: &mut Session<'_>) {
    let spooled_count = s.tool_registry.spooled_files_count().await;
    status_line::update_spooled_files_count(&mut s.input_status_state, spooled_count);

    let local_agent_count = if let Some(controller) = s.tool_registry.subagent_controller() {
        let entries = controller.status_entries().await;
        crate::agent::runloop::ui::sync_active_subagent_badges(&mut s.header_context, &s.handle, &entries);
        let live = controller.live_work().await;
        // Live-work count only (status line "Running N background tasks...").
        // Intentionally NOT the same predicate as `visible_background_local_agents`:
        // the expanded window retains finished rows, while the status indicator
        // counts work still in flight. Freshness comes from the background
        // refresh loop (`refresh_local_agents` every ~2s), so read cached
        // entries here to avoid duplicate exec-session snapshots on the status
        // cadence.
        let restarting_count = controller
            .background_status_entries()
            .await
            .into_iter()
            .filter(|entry| {
                entry.desired_enabled
                    && matches!(entry.status, vtcode_core::subagents::BackgroundSubprocessStatus::Error)
            })
            .count();
        // Background commands are not agents. The header badge and the
        // background indicator count them.
        live.delegated_agents + live.managed_exec_sessions.len() + restarting_count
    } else {
        crate::agent::runloop::ui::sync_active_subagent_badges(&mut s.header_context, &s.handle, &[]);
        0
    };
    status_line::update_thread_context(&mut s.input_status_state, &s.active_thread_label, local_agent_count);

    let effective_model = resolve_effective_request_model(&s.config.model, s.active_primary_agent.active());
    let context_limit_tokens = vtcode_core::compaction::effective_context_budget(
        s.vt_cfg.as_ref(),
        s.provider_client.as_ref(),
        &effective_model,
    );
    let context_used_tokens = s.context_manager.current_token_usage();
    if status_line::update_context_budget(&mut s.input_status_state, context_used_tokens, context_limit_tokens) {
        s.handle
            .set_context_usage(context_used_tokens as u64, context_limit_tokens as u64);
    }
}

async fn refresh_status_line(s: &mut Session<'_>, config_reloaded: bool) {
    let status = &mut s.input_status_state;
    if config_reloaded {
        status_line::invalidate_for_config_reload(status);
    }

    let status_config = s.vt_cfg.as_ref().map(|cfg| &cfg.ui.status_line);
    let new_show_costs = status_line::status_line_shows_auto_components(status_config)
        && matches!(s.provider_client.name(), "deepseek" | "openai");
    if status.show_costs != new_show_costs {
        status.show_costs = new_show_costs;
        status.status_dirty = true;
    }
    let new_cost = s.session_stats.total_cost_usd();
    if status.cost_usd != new_cost {
        status.cost_usd = new_cost;
        status.status_dirty = true;
    }
    let usage = s.session_stats.total_usage();
    let total_cache = usage.cached_input_tokens + usage.cache_creation_tokens;
    let new_cache_pct = (total_cache > 0).then(|| (usage.cached_input_tokens as f64 / total_cache as f64) * 100.0);
    if status.cache_hit_pct != new_cache_pct {
        status.cache_hit_pct = new_cache_pct;
        status.status_dirty = true;
    }

    // Only rebuild the status line when something actually changed or the
    // displayed clock second ticked. This keeps idle ticks out of the status
    // command, Git query, and layout paths.
    let clock_ticked = status_line::clock_second_ticked(status);
    if !status.status_dirty && !clock_ticked {
        return;
    }

    match status_line::update_input_status_if_changed(
        &s.handle,
        &s.config.workspace,
        &s.config.model,
        s.config.reasoning_effort.as_str(),
        status_config,
        status,
    )
    .await
    {
        Ok(()) => status.status_dirty = false,
        Err(error) => tracing::warn!("Failed to refresh status line: {}", error),
    }
}

async fn refresh_balance(s: &mut Session<'_>) {
    let status = &mut s.input_status_state;
    let status_config = s.vt_cfg.as_ref().map(|cfg| &cfg.ui.status_line);
    if status.show_costs {
        status_line::refresh_balance_info(
            s.provider_client.as_ref(),
            &s.handle,
            &s.config.workspace,
            &s.config.model,
            s.config.reasoning_effort.as_str(),
            status_config,
            status,
        )
        .await;
    } else {
        if status.balance.take().is_some() {
            status.status_dirty = true;
        }
        status.last_balance_refresh = None;
    }
}

fn sync_terminal_title(s: &mut Session<'_>) {
    let title_items = status_line::configured_title_items(s.vt_cfg.as_ref());
    status_line::sync_terminal_title(
        &s.handle,
        &mut s.input_status_state,
        title_items.as_deref(),
        &s.active_thread_label,
    );
}
