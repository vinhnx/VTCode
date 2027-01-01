use anyhow::Result;
use std::sync::Arc;
use tracing::warn;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use crate::agent::runloop::unified::async_mcp_manager::McpInitStatus;
use crate::agent::runloop::unified::session_setup::{active_deferred_tool_policy, refresh_tool_snapshot};

use super::Session;

pub(super) async fn ensure_skills_context_activated(s: &mut Session<'_>) -> Result<()> {
    let Some(vt_cfg) = s.vt_cfg.as_ref() else {
        return Ok(());
    };

    vtcode_core::context::ensure_skills_dynamic_context(&s.config.workspace, &vt_cfg.context.dynamic).await
}

pub(super) async fn ensure_mcp_activated(s: &mut Session<'_>) -> Result<()> {
    let Some(manager) = s.async_mcp_manager.as_ref() else {
        return Ok(());
    };

    if let Err(err) = manager.start_initialization() {
        warn!("Failed to start MCP initialization: {}", err);
        s.renderer
            .line(MessageStyle::Error, &format!("Failed to start MCP runtime: {err}"))?;
        return Ok(());
    }
    // Non-blocking: start initialization and return. Tool attachment happens in
    // async lifecycle updates, or immediately if already ready.
    let _ = try_attach_ready_mcp(s).await?;
    Ok(())
}

pub(super) async fn try_attach_ready_mcp(s: &mut Session<'_>) -> Result<bool> {
    let Some(manager) = s.async_mcp_manager.as_ref() else {
        return Ok(false);
    };

    match manager.get_status().await {
        McpInitStatus::Ready { client } => {
            // Attaching here (rather than through `handle_mcp_updates`) does not
            // print the readiness line: that notice is session-latched there, so
            // a manual `/mcp` activation never repeats it.
            if s.tool_registry.mcp_client().is_none() {
                s.tool_registry.set_mcp_client(Arc::clone(&client)).await;
                if let Err(err) = s.tool_registry.refresh_mcp_tools().await {
                    warn!("Failed to refresh MCP tools after activation: {}", err);
                } else {
                    let tool_documentation_mode = s
                        .vt_cfg
                        .as_ref()
                        .as_ref()
                        .map(|cfg| cfg.agent.tool_documentation_mode)
                        .unwrap_or_default();
                    let deferred_tool_policy =
                        active_deferred_tool_policy(s.config, s.vt_cfg.as_ref(), &*s.provider_client);
                    refresh_tool_snapshot(
                        &s.tool_registry,
                        &s.tools,
                        &s.tool_catalog,
                        s.config,
                        s.vt_cfg.as_ref(),
                        tool_documentation_mode,
                        &deferred_tool_policy,
                    )
                    .await;
                    s.tool_catalog.mark_pending_refresh("mcp_background_refresh");
                }
                sync_mcp_context_files(s, &client).await?;
            }
            Ok(true)
        }
        McpInitStatus::Error { message } => {
            s.renderer
                .line(MessageStyle::Error, &format!("MCP activation failed: {message}"))?;
            Ok(false)
        }
        McpInitStatus::Disabled | McpInitStatus::Initializing { .. } => Ok(false),
    }
}

pub(super) async fn sync_mcp_context_files(
    s: &mut Session<'_>,
    client: &Arc<vtcode_core::mcp::McpClient>,
) -> Result<()> {
    let Some(vt_cfg) = s.vt_cfg.as_ref() else {
        return Ok(());
    };

    let dynamic_cfg = &vt_cfg.context.dynamic;
    if !dynamic_cfg.enabled || !dynamic_cfg.sync_mcp_tools {
        return Ok(());
    }

    vtcode_core::context::ensure_mcp_dynamic_context(&s.config.workspace, dynamic_cfg).await?;
    if let Err(err) = client.sync_tools_to_files(&s.config.workspace).await {
        warn!("Failed to sync MCP tools to dynamic context files: {}", err);
    }

    Ok(())
}
