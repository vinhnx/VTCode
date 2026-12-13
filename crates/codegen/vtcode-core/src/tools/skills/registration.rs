//! Skill-tool registration shared by the core runner constructor and
//! unified runloop hydration.

pub(super) const SKILL_TOOL_PROMPT_PATH: &str = "skills/skill_instructions.md";
pub(super) const SKILL_ACTIVATED_STATUS: &str = "Associated tools activated and added to context.";
pub(super) const SKILL_ALREADY_ACTIVE_STATUS: &str = "Associated tools were already active.";

use super::{ListSkillsTool, LoadSkillResourceTool, LoadSkillTool, SkillMap, SkillToolSessionRuntime};
use crate::config::constants::tools as tool_names;
use crate::config::types::CapabilityLevel;
use crate::tools::registry::{ToolRegistration, ToolRegistry, native_cgp_tool_factory};
use anyhow::Context;
use std::path::PathBuf;
use std::sync::Arc;

/// Register the three skill tools (`list_skills`, `load_skill`,
/// `load_skill_resource`) on a registry. Duplicate canonical names replace
/// the previous registration if a caller re-registers with a richer
/// runtime over the same registry.
///
/// Registration alone does not put the tools on the wire: exposure still
/// goes through profile filtering, permission policy, and the full-auto
/// allowlist like every other tool.
pub async fn register_skill_tools_on_registry(
    tool_registry: &ToolRegistry,
    workspace_root: PathBuf,
    active_skills: Option<SkillMap>,
    runtime: SkillToolSessionRuntime,
) -> anyhow::Result<()> {
    use crate::tools::registry::ToolCatalogSource;

    let active_skills = active_skills.unwrap_or_default();

    let list_skills_tool = ListSkillsTool::new(workspace_root.clone(), Arc::clone(&active_skills));
    tool_registry
        .register_tool(
            ToolRegistration::from_tool_instance(tool_names::LIST_SKILLS, CapabilityLevel::Basic, list_skills_tool)
                .with_catalog_source(ToolCatalogSource::Builtin)
                .with_native_cgp_factory(native_cgp_tool_factory({
                    let workspace_root = workspace_root.clone();
                    let active_skills = Arc::clone(&active_skills);
                    move || ListSkillsTool::new(workspace_root.clone(), Arc::clone(&active_skills))
                })),
        )
        .await
        .context("Failed to register list_skills tool")?;

    let load_resource_tool = LoadSkillResourceTool::new(Arc::clone(&active_skills));
    tool_registry
        .register_tool(
            ToolRegistration::from_tool_instance(
                tool_names::LOAD_SKILL_RESOURCE,
                CapabilityLevel::Basic,
                load_resource_tool,
            )
            .with_catalog_source(ToolCatalogSource::Builtin)
            .with_native_cgp_factory(native_cgp_tool_factory({
                let active_skills = Arc::clone(&active_skills);
                move || LoadSkillResourceTool::new(Arc::clone(&active_skills))
            })),
        )
        .await
        .context("Failed to register load_skill_resource tool")?;

    let load_skill_tool = LoadSkillTool::new(workspace_root.clone(), Arc::clone(&active_skills), runtime.clone());
    tool_registry
        .register_tool(
            ToolRegistration::from_tool_instance(tool_names::LOAD_SKILL, CapabilityLevel::Basic, load_skill_tool)
                .with_catalog_source(ToolCatalogSource::Builtin)
                .with_native_cgp_factory(native_cgp_tool_factory({
                    let workspace_root = workspace_root.clone();
                    let active_skills = Arc::clone(&active_skills);
                    move || LoadSkillTool::new(workspace_root.clone(), Arc::clone(&active_skills), runtime.clone())
                })),
        )
        .await
        .context("Failed to register load_skill tool")?;

    Ok(())
}
