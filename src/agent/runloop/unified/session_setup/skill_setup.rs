use crate::agent::runloop::ResumeSession;
use crate::agent::runloop::unified::session_setup::init::refresh_tool_snapshot;
use crate::agent::runloop::unified::tool_catalog::{ToolCatalogState, tool_catalog_change_notifier};
use anyhow::Result;
use hashbrown::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{info, warn};
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::llm::provider as uni;
use vtcode_core::tools::ToolRegistry;
use vtcode_core::tools::handlers::{DeferredToolPolicy, ToolModelCapabilities};

pub(crate) struct SkillSetupState {
    pub active_skills_map: Arc<RwLock<HashMap<String, vtcode_core::skills::types::Skill>>>,
}

pub(crate) async fn discover_skills(config: &CoreAgentConfig, resume: Option<&ResumeSession>) -> SkillSetupState {
    let active_skills_map = Arc::new(RwLock::new(HashMap::new()));

    info!(
        workspace = %config.workspace.display(),
        "Deferring skill discovery until an explicit /skills command"
    );

    if let Some(resume_session) = resume
        && !resume_session.loaded_skills().is_empty()
    {
        warn!("Skipping loaded skill restore during startup; use /skills load to reactivate session skills");
    }

    SkillSetupState { active_skills_map }
}

pub(crate) async fn register_skill_tools(
    tool_registry: &mut ToolRegistry,
    tools: &Arc<RwLock<Vec<uni::ToolDefinition>>>,
    tool_catalog: &Arc<ToolCatalogState>,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    tool_documentation_mode: vtcode_core::config::ToolDocumentationMode,
    deferred_tool_policy: DeferredToolPolicy,
    anthropic_native_memory_enabled: bool,
    skill_setup: &SkillSetupState,
) -> Result<()> {
    let runtime = vtcode_core::tools::skills::SkillToolSessionRuntime::new(
        Arc::new(tool_registry.clone()),
        Some(Arc::clone(tools)),
        tool_documentation_mode,
        ToolModelCapabilities::for_model_name(&config.model),
        Some(tool_catalog_change_notifier(tool_catalog)),
    )
    .with_tool_profile(vt_cfg.map(|cfg| cfg.tools.profile).unwrap_or_default())
    .with_fork_executor(Arc::new(vtcode_core::skills::executor::ChildAgentSkillExecutor::new(
        Arc::new(tool_registry.clone()),
        vtcode_core::skills::executor::ForkSkillRuntimeConfig {
            workspace: config.workspace.clone(),
            model: config.model.clone(),
            api_key: config.api_key.clone(),
            vt_cfg: vt_cfg.cloned(),
        },
    )))
    .with_deferred_tool_policy(deferred_tool_policy.clone());
    let runtime = runtime.with_anthropic_native_memory_enabled(anthropic_native_memory_enabled);

    // The unified runloop owns its registry; this hydration registration is
    // its only skill-tool registration (bare AgentRunner embedders use the
    // core constructor baseline instead).
    vtcode_core::tools::skills::register_skill_tools_on_registry(
        tool_registry,
        config.workspace.clone(),
        Some(Arc::clone(&skill_setup.active_skills_map)),
        runtime,
    )
    .await?;

    refresh_tool_snapshot(
        tool_registry,
        tools,
        tool_catalog,
        config,
        vt_cfg,
        tool_documentation_mode,
        &deferred_tool_policy,
    )
    .await;
    Ok(())
}
