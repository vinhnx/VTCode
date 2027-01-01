//! Desktop-local UI state for the Restricted Mode wizard.
//!
//! Trust itself is owned by the shared CLI store. These flags only remember
//! which local notices the user dismissed, keyed by workspace like the setup
//! panel and permission overrides.

use serde::{Deserialize, Serialize};

use super::Preferences;

/// Dismissal state for one workspace's trust UI.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(in crate::desktop) struct WorkspaceTrustUiState {
    /// The wizard was dismissed with "Stay restricted".
    pub wizard_dismissed: bool,
    /// The workspace banner was dismissed; Manage still reopens the wizard.
    pub banner_dismissed: bool,
}

impl Preferences {
    /// Local trust UI state for a workspace key, defaulting to both visible.
    pub(in crate::desktop) fn trust_ui(&self, key: &str) -> WorkspaceTrustUiState {
        self.workspace_trust_ui.get(key).copied().unwrap_or_default()
    }

    /// Retire the wizard for this workspace. Returns whether a write is needed.
    pub(in crate::desktop) fn dismiss_trust_wizard(&mut self, key: &str) -> bool {
        let state = self.workspace_trust_ui.entry(key.to_owned()).or_default();
        if state.wizard_dismissed {
            return false;
        }
        state.wizard_dismissed = true;
        true
    }

    /// Hide the banner for this workspace. Returns whether a write is needed.
    pub(in crate::desktop) fn dismiss_trust_banner(&mut self, key: &str) -> bool {
        let state = self.workspace_trust_ui.entry(key.to_owned()).or_default();
        if state.banner_dismissed {
            return false;
        }
        state.banner_dismissed = true;
        true
    }

    /// Clear both flags on a grant so the wizard can return if trust is revoked later.
    pub(in crate::desktop) fn reset_trust_ui(&mut self, key: &str) -> bool {
        self.workspace_trust_ui.remove(key).is_some()
    }
}
