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
    #[cfg(test)]
    pub(super) const DETECTABLE: [Self; 7] = [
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
}
