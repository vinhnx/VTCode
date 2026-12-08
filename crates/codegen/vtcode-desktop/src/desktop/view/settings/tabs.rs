//! Settings tab metadata: labels, icons, ordering, and deeplink names.

use super::*;

impl SettingsTab {
    /// Tab-only order for the search palette, canonical deeplink names, and
    /// the icon-coverage test. Navigation ordering lives in [`SettingsPage`].
    pub(in crate::desktop::view) const ALL: [Self; 10] = [
        Self::VtCode,
        Self::Appearance,
        Self::Accessibility,
        Self::Shortcuts,
        Self::Connections,
        Self::Notifications,
        Self::Storage,
        Self::ComputerUse,
        Self::LocalModels,
        Self::About,
    ];

    /// Index of the CLI configuration entry in the unified settings
    /// navigation: it sits just before About, which closes the list.
    pub(in crate::desktop::view) const CONFIG_INDEX: usize = SettingsPage::CONFIG_INDEX;

    /// Index of the About page: the last entry in the unified navigation.
    #[cfg(test)]
    pub(in crate::desktop::view) const ABOUT_INDEX: usize = Self::ALL.len();

    /// Tabs plus the configuration entry.
    pub(in crate::desktop::view) const PAGE_COUNT: usize = SettingsPage::ALL.len();

    /// Canonical deeplink segment for the tab. Shared by every `settings/<tab>`
    /// writer and parser so the two directions cannot drift.
    pub(in crate::desktop::view) const fn as_str(self) -> &'static str {
        match self {
            Self::VtCode => "vtcode",
            Self::Appearance => "appearance",
            Self::Accessibility => "accessibility",
            Self::Shortcuts => "shortcuts",
            Self::Connections => "connections",
            Self::LocalModels => "local-models",
            Self::Notifications => "notifications",
            Self::Storage => "storage",
            Self::ComputerUse => "computer-use",
            Self::About => "about",
        }
    }

    /// Parse a deeplink tab segment or `/config`/`/settings` keyword. Every
    /// alias maps back to the canonical [`Self::as_str`] spelling.
    pub(in crate::desktop::view) fn from_name(name: &str) -> Option<Self> {
        match name {
            "appearance" | "theme" => Some(Self::Appearance),
            "accessibility" | "a11y" => Some(Self::Accessibility),
            "shortcuts" | "keybindings" => Some(Self::Shortcuts),
            "vtcode" | "general" => Some(Self::VtCode),
            "connections" | "mcp" | "webmcp" => Some(Self::Connections),
            // Local routing aliases: the CLI's `/local guide` and the backend
            // names all land on one settings surface.
            "local-models" | "localmodels" | "local" | "ollama" | "lmstudio" | "lm-studio" | "lm_studio"
            | "llamacpp" | "llama.cpp" | "llama-cpp" | "llama_cpp" | "llama.app" | "llama-app" => {
                Some(Self::LocalModels)
            }
            "notifications" | "notification" | "alerts" | "updates" => Some(Self::Notifications),
            "storage" | "disk" | "cleanup" => Some(Self::Storage),
            "computer-use" | "computer_use" | "computeruse" | "cua" => Some(Self::ComputerUse),
            "about" | "info" => Some(Self::About),
            _ => None,
        }
    }

    /// i18n key for the tab label, resolved once in [`SettingsTab::label`].
    const fn label_key(self) -> &'static str {
        match self {
            Self::VtCode => "app.settings.tab.vtcode",
            Self::Appearance => "app.settings.tab.appearance",
            Self::Accessibility => "app.settings.tab.accessibility",
            Self::Shortcuts => "app.settings.tab.shortcuts",
            Self::Connections => "app.settings.tab.connections",
            // LocalModels resolves to an English literal in `label()` until
            // every locale has a translation; this key is documentation only.
            Self::LocalModels => "app.settings.tab.local_models",
            Self::Notifications => "app.settings.tab.notifications",
            Self::Storage => "app.settings.tab.storage",
            Self::ComputerUse => "app.settings.tab.computer_use",
            Self::About => "app.settings.tab.about",
        }
    }

    pub(in crate::desktop::view) fn label(self) -> String {
        // New strings stay English literals until every locale has a native
        // translation; see the desktop crate guidance.
        if self == Self::LocalModels {
            return "Local Models".to_string();
        }
        rust_i18n::t!(self.label_key()).to_string()
    }

    /// Lucide glyph for the tab, or `None` when the tab uses the brand V
    /// mark ([`vtcode_nav_mark`]) instead of a catalog icon.
    pub(in crate::desktop::view) fn icon(self) -> Option<IconName> {
        match self {
            Self::VtCode => None,
            Self::Appearance => Some(IconName::SunMoon),
            Self::Accessibility => Some(IconName::PersonStanding),
            Self::Shortcuts => Some(IconName::Keyboard),
            Self::Connections => Some(IconName::Plug),
            Self::LocalModels => Some(IconName::Wrench),
            Self::Notifications => Some(IconName::Bell),
            Self::Storage => Some(IconName::HardDrive),
            Self::ComputerUse => Some(IconName::Computer),
            Self::About => Some(IconName::Info),
        }
    }

    pub(in crate::desktop::view) fn search_keywords(self) -> &'static [&'static str] {
        match self {
            Self::VtCode => &[
                "vt code menu bar",
                "startup",
                "login",
                "launch at login",
                "khởi động",
                "config",
                "configuration",
                "provider",
                "model",
                "agent",
                "cli",
                "permissions",
            ],
            Self::Appearance => &[
                "appearance",
                "chat width",
                "column width",
                "width",
                "themes",
                "color",
                "font",
                "font size",
                "font family",
                "terminal",
                "smoothing",
                "typography",
                "visual style",
                "language",
                "navigation",
                "sidebar",
                "layout",
                "files",
                "editor",
                "destination",
                "viewer",
                "open",
                "diff",
                "diffs",
                "wrap",
                "syntax",
                "highlight",
                "context",
                "hunk",
                "hover",
                "numbers",
                "headers",
                "markers",
                "separators",
                "tint",
                "emphasis",
            ],
            Self::Accessibility => &[
                "accessibility",
                "contrast",
                "reduce motion",
                "motion",
                "display",
                "status bar",
                "trợ năng",
            ],
            Self::Shortcuts => &[
                "shortcuts",
                "shortcut",
                "keyboard",
                "keybinding",
                "bindings",
                "phím tắt",
            ],
            Self::Connections => &["connections", "mcp", "webmcp", "server", "bridge"],
            Self::LocalModels => &[
                "local",
                "local models",
                "ollama",
                "lm studio",
                "lmstudio",
                "lm-studio",
                "llama.cpp",
                "llama-cpp",
                "llama.app",
                "gguf",
                "inference",
                "offline",
            ],
            Self::Notifications => &[
                "notifications",
                "notification",
                "alerts",
                "alert",
                "updates",
                "update",
                "banner",
                "toast",
                "completion",
                "permission",
                "question",
                "thông báo",
            ],
            Self::Storage => &[
                "storage",
                "disk",
                "space",
                "cleanup",
                "clean up",
                "worktree",
                "worktrees",
                "archive",
                "delete",
            ],
            Self::ComputerUse => &[
                "computer use",
                "computer-use",
                "cua",
                "browser",
                "automation",
                "control",
            ],
            Self::About => &[
                "about",
                "version",
                "build",
                "updates",
                "update",
                "check for updates",
                "new version",
                "release notes",
                "acknowledgments",
                "acknowledgements",
                "credits",
                "thanks",
                "third-party notices",
                "licenses",
                "license",
                "open source",
                "open source licenses",
                "attribution",
                "legal",
                "copyright",
                "apache",
                "mit",
                "website",
                "repository",
                "giới thiệu",
            ],
        }
    }
}
