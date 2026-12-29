use crate::tui::utils::diff_syntax::{DiffSyntax, SyntaxSegment};
use serde::{Deserialize, Serialize};
use vtcode_diff::{
    DiffDisplayKind, DiffDisplayLine, DiffDocument, DiffOptions, display_lines_from_hunks,
    display_lines_from_unified_diff,
};

/// A diff hunk representing a contiguous block of changes
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffHunk {
    pub(crate) old_start: usize,
    pub(crate) new_start: usize,
    pub(crate) old_lines: usize,
    pub(crate) new_lines: usize,
    pub(crate) display: String,
}

/// Trust mode for diff preview - how to handle file edit approval
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrustMode {
    Once,
    Session,
    Always,
    AutoTrust,
}

/// Behavior mode for diff preview overlays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffPreviewMode {
    #[default]
    EditApproval,
    FileConflict,
    ReadonlyReview,
}

/// State for diff preview modal
#[derive(Debug, Clone)]
pub struct DiffPreviewState {
    pub(crate) file_path: String,
    pub(crate) current_hunk: usize,
    pub(crate) trust_mode: TrustMode,
    pub(crate) mode: DiffPreviewMode,
    pub(crate) display_lines: Vec<DiffDisplayLine>,
    syntax: DiffSyntax,
    pub(crate) scroll_offset: usize,
}

impl DiffPreviewState {
    #[cfg(test)]
    pub(crate) fn new(file_path: String, before: String, after: String, hunks: Vec<DiffHunk>) -> Self {
        Self::new_with_mode(file_path, before, after, hunks, DiffPreviewMode::EditApproval)
    }

    pub(crate) fn new_with_mode(
        file_path: String,
        before: String,
        after: String,
        _hunks: Vec<DiffHunk>,
        mode: DiffPreviewMode,
    ) -> Self {
        let document = DiffDocument::between(&before, &after, DiffOptions::default());
        Self::from_display_lines(file_path, display_lines_from_hunks(&document.hunks), mode)
    }

    /// Build review state from a retained unified preview (completed edits,
    /// `git diff` or `git show` output).
    ///
    /// The transcript already showed this text, so the review keeps every line
    /// of it, file headers and commit preamble included, and never rejects it.
    pub(crate) fn from_unified(file_path: String, unified: &str, mode: DiffPreviewMode) -> Self {
        Self::from_display_lines(file_path, display_lines_from_unified_diff(unified), mode)
    }

    fn from_display_lines(file_path: String, display_lines: Vec<DiffDisplayLine>, mode: DiffPreviewMode) -> Self {
        let syntax = DiffSyntax::highlight(&display_lines, &file_path);
        Self {
            file_path,
            current_hunk: 0,
            trust_mode: TrustMode::Once,
            mode,
            display_lines,
            syntax,
            scroll_offset: 0,
        }
    }

    /// Lines of `kind` in the whole diff.
    pub(crate) fn count(&self, kind: DiffDisplayKind) -> usize {
        self.display_lines.iter().filter(|line| line.kind == kind).count()
    }

    pub(crate) fn hunk_count(&self) -> usize {
        self.count(DiffDisplayKind::HunkHeader)
    }

    pub(crate) fn focus_hunk(&mut self, index: usize) {
        if index >= self.hunk_count() {
            return;
        }
        self.current_hunk = index;
        self.scroll_offset = self
            .display_lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.kind == DiffDisplayKind::HunkHeader)
            .nth(index)
            .map_or(0, |(row, _)| row);
    }

    pub(crate) fn scroll_by(&mut self, rows: isize) {
        self.scroll_offset = self.scroll_offset.saturating_add_signed(rows);
        self.scroll_offset = self.scroll_offset.min(self.display_lines.len().saturating_sub(1));
    }

    /// Syntax of the unchanged or added line at `index` in `display_lines`.
    pub(crate) fn syntax_segments(&self, index: usize) -> Option<&[SyntaxSegment]> {
        self.syntax.line(index)
    }
}
