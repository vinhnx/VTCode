//! System prompt generation with modular architecture
//!
//! This module provides flexible system prompt generation with
//! template-based composition and context-aware customization.

pub mod cache_aware;
pub mod context;
pub mod few_shot;
pub mod guidelines;
pub mod harness_limits;
pub mod output_styles;
pub(crate) mod render;
pub(crate) mod resource_cache;
pub mod resources;
pub mod runtime_contract;
pub(crate) mod runtime_guidance;
pub(crate) mod sections;
pub mod static_prompts;
pub mod system;
pub mod system_prompt_cache;
pub(crate) mod temporal;

// Re-export main types for backward compatibility
pub use cache_aware::sort_tool_definitions;
pub use context::PromptContext;
pub use few_shot::{
    DEFAULT_FEW_SHOT_BUDGET_TOKENS, FEW_SHOT_SECTION_HEADER, FewShotExample, FewShotStore, render_few_shot_section,
};
pub use guidelines::{
    append_fresh_deferred_tools_prompt_section, append_fresh_runtime_tool_prompt_sections_for_model,
    append_runtime_tool_prompt_sections_for_model, append_runtime_tool_prompt_sections_for_profile,
};
pub use harness_limits::{
    append_fresh_harness_limits_section, append_tool_wall_clock_remaining, upsert_harness_limits_section,
};
pub use resources::{
    PromptTemplate, discover_prompt_templates, expand_prompt_template, find_prompt_template,
    resolve_system_prompt_layers,
};
pub use runtime_contract::{RuntimePromptContract, append_runtime_mode_sections};
pub use static_prompts::{default_lightweight_prompt, default_system_prompt, specialized_system_prompt};
pub use system::SystemPromptReport;
pub use system::{apply_coordinator_role_guidance, measure_system_prompt_size};
