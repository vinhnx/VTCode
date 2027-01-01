/// External application used to open files outside VT Code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum ExternalEditor {
    System,
    VsCode,
    Sublime,
    Xcode,
    AndroidStudio,
    Finder,
    Terminal,
    ITerm2,
    Ghostty,
    Rex,
}

impl ExternalEditor {
    /// Editors located by scanning the application directories for their
    /// bundle identifiers.
    pub(in crate::desktop) const DETECTABLE: [Self; 7] = [
        Self::VsCode,
        Self::Sublime,
        Self::Xcode,
        Self::AndroidStudio,
        Self::ITerm2,
        Self::Ghostty,
        Self::Rex,
    ];

    #[cfg(test)]
    pub(super) const ALWAYS_AVAILABLE: [Self; 3] = [Self::System, Self::Finder, Self::Terminal];

    /// Identifies the app both when looking for it and when launching it. The
    /// system default and Finder need none.
    pub(in crate::desktop) const fn bundle_id(self) -> Option<&'static str> {
        match self {
            Self::System | Self::Finder => None,
            Self::VsCode => Some("com.microsoft.VSCode"),
            Self::Sublime => Some("com.sublimetext.4"),
            Self::Xcode => Some("com.apple.dt.Xcode"),
            Self::AndroidStudio => Some("com.google.android.studio"),
            Self::Terminal => Some("com.apple.Terminal"),
            Self::ITerm2 => Some("com.googlecode.iterm2"),
            Self::Ghostty => Some("com.mitchellh.ghostty"),
            Self::Rex => Some("com.superlogical.rex"),
        }
    }

    /// Terminals open at a folder instead of a file.
    pub(in crate::desktop) const fn is_terminal(self) -> bool {
        matches!(self, Self::Terminal | Self::ITerm2 | Self::Ghostty | Self::Rex)
    }
}
