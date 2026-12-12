//! Session-runtime hydration: bootstrap enrichment, MCP reconfiguration,
//! and dynamic-context initialization for a resumed session.

mod stages;

use super::*;

#[allow(
    clippy::too_many_arguments,
    reason = "session hydration mirrors initialize_session_critical inputs"
)]
pub(crate) async fn hydrate_session_runtime(
    session_state: &mut SessionState,
    context_manager: &mut ContextManager,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    full_auto: bool,
    primary_agent_explicitly_configured: bool,
    resume: Option<&ResumeSession>,
    parent_session_id: &str,
    session_primary_agent_override: Option<&str>,
) -> Result<()> {
    let (tool_documentation_mode, resumed_primary_agent) =
        stages::enrich_session_bootstrap(session_state, config, vt_cfg, resume, session_primary_agent_override).await;
    stages::finish_approval_cache_setup(session_state).await;
    let subagent_controller = stages::initialize_registry_tools_and_controller(
        session_state,
        config,
        vt_cfg,
        full_auto,
        resume,
        parent_session_id,
        tool_documentation_mode,
    )
    .await?;
    stages::compose_hydrated_prompt(
        session_state,
        context_manager,
        config,
        vt_cfg,
        full_auto,
        primary_agent_explicitly_configured,
        resumed_primary_agent,
        &subagent_controller,
    )
    .await?;
    stages::apply_final_hydration_wiring(session_state, config, vt_cfg).await
}
