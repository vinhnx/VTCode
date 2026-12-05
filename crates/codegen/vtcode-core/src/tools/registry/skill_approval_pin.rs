//! Bind an approved `load_skill` call to the skill content the user reviewed.
//!
//! The approval flow fingerprints the skill before it prompts, and the prompt
//! can stay open while the skill directory is rewritten. The flow pins the
//! reviewed digest here; `load_skill` takes the pin when it runs and refuses
//! to activate a skill whose content no longer matches it.

use super::ToolRegistry;

/// The skill name and content digest of the latest `load_skill` approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SkillApprovalPin {
    skill_name: String,
    digest: String,
}

impl ToolRegistry {
    /// Record the digest the user approved for the next `load_skill` call,
    /// replacing any earlier pin. `load_skill` is not parallel-safe, so one
    /// slot is enough.
    pub fn pin_skill_approval(&self, skill_name: &str, digest: &str) {
        *self.skill_approval_pin.lock() = Some(SkillApprovalPin {
            skill_name: skill_name.to_owned(),
            digest: digest.to_owned(),
        });
    }

    /// Drop any pinned approval, for example after the approval was denied.
    pub fn clear_skill_approval(&self) {
        self.skill_approval_pin.lock().take();
    }

    /// Take the pinned approval. Returns the digest only when it was pinned
    /// for `skill_name`; a pin for another skill is discarded either way.
    pub fn take_skill_approval(&self, skill_name: &str) -> Option<String> {
        self.skill_approval_pin
            .lock()
            .take()
            .filter(|pin| pin.skill_name == skill_name)
            .map(|pin| pin.digest)
    }
}
