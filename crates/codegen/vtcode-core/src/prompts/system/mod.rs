//! System instructions and prompt management.
//!
//! Prompt variants share one canonical base contract plus thin mode deltas and
//! compact runtime addenda. Project-specific behavior comes from dynamically
//! loaded instruction maps (`AGENTS.md`/`CLAUDE.md`), dynamic tool guidance,
//! skill metadata, and runtime notices.

mod cache;
mod compose;
mod constants;
mod tokens;
mod types;

#[cfg(test)]
pub(crate) use compose::compose_system_instruction_with_report;
pub use compose::{
    apply_coordinator_role_guidance, compose_runtime_base_instruction_with_report, compose_system_instruction_text,
    generate_system_instruction_with_config, measure_system_prompt_size,
};
pub use constants::*;
pub use tokens::estimate_token_count;
pub use types::{SystemPromptConfig, SystemPromptReport};

pub(crate) use crate::prompts::static_prompts::lightweight_instruction_text;
pub use crate::prompts::static_prompts::{
    default_lightweight_prompt, default_system_prompt, minimal_system_prompt, specialized_system_prompt,
};

#[cfg(test)]
mod tests;
