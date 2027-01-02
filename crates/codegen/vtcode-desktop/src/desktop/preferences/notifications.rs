//! Client-local notification delivery preferences. Split from `preferences.rs`
//! to keep the 1000-line ceiling and to own the delivery toggles in one place.

use serde::{Deserialize, Serialize};

use super::{SavedChoice, TurnCompletionMode};

/// Client-local notification delivery preferences. Every toggle is optional
/// so a missing value keeps existing installs on the default behavior.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(in crate::desktop) struct NotificationPreferences {
    /// Master toggle for desktop and in-app notifications.
    pub enabled: Option<bool>,
    /// When turn-terminal notifications post (`always`/`unfocused`/`never`).
    pub turn_completion: Option<String>,
    /// Notify on approval and permission prompts.
    pub permission_prompts: Option<bool>,
    /// Notify on questions needing input to continue.
    pub questions: Option<bool>,
    /// Notify when a newer VT Code release is available.
    pub updates: Option<bool>,
    /// Latest release version already announced; suppresses repeat banners.
    pub last_notified_update: Option<String>,
    /// Legacy client-local marker for the post-update "what's new" moment.
    /// The shared update cache owns the real seen marker now (so the CLI and
    /// desktop never repeat one release); this field is kept only so older
    /// preference files deserialize without loss.
    pub last_seen_changelog_version: Option<String>,
}

impl NotificationPreferences {
    pub(in crate::desktop) fn enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    pub(in crate::desktop) fn turn_completion(&self) -> TurnCompletionMode {
        TurnCompletionMode::from_saved(self.turn_completion.as_deref())
    }

    pub(in crate::desktop) fn set_turn_completion(&mut self, mode: TurnCompletionMode) {
        self.turn_completion = Some(mode.id().to_owned());
    }

    pub(in crate::desktop) fn permission_prompts(&self) -> bool {
        self.permission_prompts.unwrap_or(true)
    }

    pub(in crate::desktop) fn questions(&self) -> bool {
        self.questions.unwrap_or(true)
    }

    pub(in crate::desktop) fn updates(&self) -> bool {
        self.updates.unwrap_or(true)
    }
}
