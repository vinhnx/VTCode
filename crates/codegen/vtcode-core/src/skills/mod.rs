//! # Agent Skills Integration
//!
//! Enhanced skills system for VT Code with progressive loading, filesystem discovery,
//! and strict `SKILL.md` validation.
//!
//! The bulk of the skill types, validation, bundling, and template logic lives
//! in the `vtcode-skills` crate. This module re-exports everything from there
//! and keeps the integration-point files that depend on `crate::core`, `crate::llm`,
//! or `crate::tools` as local sub-modules.

// Re-export everything from vtcode-skills for backward compatibility.
pub use vtcode_skills::*;

// Explicit re-exports from vtcode-skills sub-modules (glob doesn't flatten nested items)
pub use vtcode_skills::authoring::{SkillAuthor, SkillFrontmatter, ValidationReport as AuthoringValidationReport};
pub use vtcode_skills::command_skills::{
    BuiltInCommandSkill, CommandSkillBackend, CommandSkillSpec, built_in_command_skill,
    built_in_command_skill_contexts, command_skill_specs, find_command_skill_by_skill_name,
    find_command_skill_by_slash_name,
};
pub use vtcode_skills::container_validation::{
    ContainerSkillsRequirement, ContainerSkillsValidator, ContainerValidationResult, IncompatibleSkillInfo,
};
pub use vtcode_skills::enhanced_validator::ComprehensiveSkillValidator;
pub use vtcode_skills::file_references::FileReferenceValidator;
pub use vtcode_skills::locations::{
    MAX_DISCOVERY_DEPTH, MAX_DISCOVERY_DIRS, SKIPPED_DISCOVERY_DIRS, discovery_dir_skipped,
};
pub use vtcode_skills::manifest::{SkillYaml, generate_skill_template, parse_skill_content, parse_skill_file};
pub use vtcode_skills::model::{SkillErrorInfo, SkillLoadOutcome, SkillMetadata};
pub use vtcode_skills::prompt_integration::SkillsRenderMode;
pub use vtcode_skills::types::{Skill, SkillContext, SkillManifest, SkillNetworkPolicy, SkillScope};
pub use vtcode_skills::validation_report::{SkillValidationReport, ValidationIssue, ValidationLevel};

// ---------------------------------------------------------------------------
// Staying sub-modules (depend on vtcode-core internals)
// ---------------------------------------------------------------------------
pub mod cli_bridge;
pub mod consent;
pub mod discovery;
pub mod executor;
pub mod loader;
pub(crate) mod manager;
mod skill_policy;
pub mod usage;
pub mod validation;

// Re-export stayed-module public API
pub use cli_bridge::{CliToolBridge, CliToolConfig};
pub use consent::bundled_skills_install_permitted_for_workspace;
pub use discovery::{DiscoveryConfig, DiscoveryResult, DiscoveryStats, SkillDiscovery};
pub use executor::execute_skill_with_sub_llm;
pub use loader::{EnhancedSkill, EnhancedSkillLoader};
