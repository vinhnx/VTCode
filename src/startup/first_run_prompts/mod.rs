mod agent;
mod api_key;
mod common;
mod memory;
mod model;
mod permission;
mod provider;
mod reasoning;
pub(crate) mod secret_input;
mod skills_consent;
mod trust;

pub(super) use agent::prompt_agent_mode;
pub(super) use api_key::prompt_api_key_interactive;
#[cfg(test)]
pub(crate) fn interrupted_error() -> anyhow::Error {
    anyhow::Error::new(common::SetupInterrupted)
}
pub(super) use memory::{prompt_persistent_memory, resolve_initial_persistent_memory_enabled};
pub(super) use model::{default_model_for_provider, prompt_lightweight_model, prompt_model};
pub(super) use permission::prompt_permission_mode;
pub(super) use provider::{prompt_provider, resolve_initial_provider};
pub(super) use reasoning::prompt_reasoning_effort;
pub(super) use skills_consent::{prompt_bundled_skills_consent, resolve_bundled_skills_answer};
pub(super) use trust::prompt_trust;

/// Whether an error came from the user aborting a prompt with Ctrl+C. Callers
/// use this to treat cancellation as a paused setup rather than a startup
/// failure (the workspace is still fresh and the wizard can run again).
pub(super) fn is_setup_interrupted(error: &anyhow::Error) -> bool {
    error.is::<common::SetupInterrupted>()
}
