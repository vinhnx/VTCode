//! First-run workspace setup progress. Split from `preferences.rs` to hold the
//! 1000-line ceiling and keep the panel's lifecycle contract in one place.

use serde::{Deserialize, Serialize};

use super::Preferences;

/// First-run setup progress for one workspace. The panel stays open until the
/// user is ready or has explicitly confirmed every actionable recommendation;
/// a completed workspace never shows the panel again, while a newly opened
/// folder starts with a fresh, incomplete record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(in crate::desktop) struct WorkspaceOnboardingState {
    /// The permission recommendation was explicitly chosen.
    pub permission_confirmed: bool,
    /// The agent-mode recommendation was explicitly chosen.
    pub agent_mode_confirmed: bool,
    /// The user dismissed the panel or completed every recommendation.
    pub done: bool,
}

impl WorkspaceOnboardingState {
    /// Both actionable recommendations were confirmed.
    fn complete(&self) -> bool {
        self.permission_confirmed && self.agent_mode_confirmed
    }
}

impl Preferences {
    /// Whether the first-run panel is retired for this workspace.
    pub(in crate::desktop) fn onboarding_done(&self, key: &str) -> bool {
        self.workspace_onboarding.get(key).is_some_and(|state| state.done)
    }

    /// How many of the two actionable recommendations this workspace has
    /// confirmed, for visible progress on the panel.
    pub(in crate::desktop) fn onboarding_progress(&self, key: &str) -> (usize, usize) {
        let chosen = self
            .workspace_onboarding
            .get(key)
            .map_or(0, |state| usize::from(state.permission_confirmed) + usize::from(state.agent_mode_confirmed));
        (chosen, 2)
    }

    /// Record an explicit recommendation choice made while the onboarding
    /// panel is visible. Returns whether persistence is needed so callers
    /// only write when the state actually changed.
    pub(in crate::desktop) fn note_onboarding_choice(&mut self, key: &str, permission: bool, agent_mode: bool) -> bool {
        let state = self.workspace_onboarding.entry(key.to_owned()).or_default();
        let before = *state;
        if permission {
            state.permission_confirmed = true;
        }
        if agent_mode {
            state.agent_mode_confirmed = true;
        }
        if state.complete() {
            state.done = true;
        }
        *state != before
    }

    /// Retire the panel for this workspace at the user's explicit request.
    pub(in crate::desktop) fn complete_onboarding(&mut self, key: &str) -> bool {
        let state = self.workspace_onboarding.entry(key.to_owned()).or_default();
        if state.done {
            return false;
        }
        state.done = true;
        true
    }
}
