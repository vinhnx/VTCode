//! Main chat column width preference: comfortable / wide / full extend.
//! Split from `preferences.rs` to keep the 1000-line ceiling.

use super::{Preferences, SavedChoice};

/// How wide the centered chat column stretches inside the conversation area.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ChatWidth {
    /// The standard reading column (768 normal / 680 zen).
    #[default]
    Comfortable,
    /// A roomy ~120-column reading column (1200).
    Wide,
    /// No column cap: fill the whole conversation area, side panels intact.
    FullExtend,
}

impl ChatWidth {
    pub(crate) const ALL: [Self; 3] = [Self::Comfortable, Self::Wide, Self::FullExtend];
}

impl SavedChoice for ChatWidth {
    const CHOICES: &'static [Self] = &Self::ALL;
    const ROW: &'static str = "chat-width-option";

    fn id(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Wide => "wide",
            Self::FullExtend => "full",
        }
    }

    fn label(self) -> String {
        match self {
            Self::Comfortable => rust_i18n::t!("app.settings.appearance.chat_width_comfortable"),
            Self::Wide => rust_i18n::t!("app.settings.appearance.chat_width_wide"),
            Self::FullExtend => rust_i18n::t!("app.settings.appearance.chat_width_full"),
        }
        .to_string()
    }
}

impl Preferences {
    pub(crate) fn chat_width(&self) -> ChatWidth {
        ChatWidth::from_saved(self.chat_width.as_deref())
    }

    pub(crate) fn set_chat_width(&mut self, width: ChatWidth) {
        self.chat_width = Some(width.id().to_owned());
    }
}
