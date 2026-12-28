use crate::tui::ui::syntax_highlight;
use anstyle::Style as AnsiStyle;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ops::Range;
use vtcode_commons::diff_paths::{
    is_prose_language_hint, language_hint_from_path, parse_diff_git_path, parse_diff_marker_path,
};
use vtcode_diff::{
    DiffDisplayKind, DiffDisplayLine, DiffDocument, DiffOptions, display_lines_from_hunks,
    display_lines_from_unified_diff,
};

type DiffSyntaxSegments = Vec<(AnsiStyle, String)>;

const MAX_DIFF_SYNTAX_BYTES: usize = 512 * 1024;
const MAX_DIFF_SYNTAX_LINES: usize = 10_000;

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
    /// Syntax of the unchanged lines, by index into `display_lines`. Line
    /// numbers cannot be the key: they repeat across files.
    syntax_lines: HashMap<usize, DiffSyntaxSegments>,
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
        let syntax_lines = context_syntax(&display_lines, &file_path);
        Self {
            file_path,
            current_hunk: 0,
            trust_mode: TrustMode::Once,
            mode,
            display_lines,
            syntax_lines,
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

    /// Syntax of the unchanged line at `index` in `display_lines`.
    pub(crate) fn syntax_segments(&self, index: usize) -> Option<&[(AnsiStyle, String)]> {
        self.syntax_lines.get(&index).map(Vec::as_slice)
    }
}

/// Highlights the unchanged lines of a diff, one file at a time.
///
/// Changed lines are painted in their marker color, so only context keeps
/// syntax. It is highlighted as part of the new side in file order, so parser
/// state survives hunk boundaries (multi-line strings and comments split across
/// hunks stay correctly highlighted).
fn context_syntax(lines: &[DiffDisplayLine], file_path: &str) -> HashMap<usize, DiffSyntaxSegments> {
    let mut syntax_lines = HashMap::new();
    let mut budget = SyntaxBudget {
        bytes: MAX_DIFF_SYNTAX_BYTES,
        lines: MAX_DIFF_SYNTAX_LINES,
    };
    for file in file_ranges(lines) {
        let path = file_header_path(&lines[file.clone()]);
        let language = language_hint_from_path(path.as_deref().unwrap_or(file_path));
        if is_prose_language_hint(language.as_deref())
            || highlight_new_side(lines, file.clone(), language.as_deref(), &mut budget, &mut syntax_lines)
        {
            continue;
        }
        // Oversized: fall back to per-hunk highlighting under the same budget.
        for hunk in ranges_starting_at(lines, file, |line| line.kind == DiffDisplayKind::HunkHeader) {
            if !highlight_new_side(lines, hunk, language.as_deref(), &mut budget, &mut syntax_lines) {
                return syntax_lines;
            }
        }
    }
    syntax_lines
}

struct SyntaxBudget {
    bytes: usize,
    lines: usize,
}

/// Highlights the new side of `range`; `false` when it does not fit `budget`.
fn highlight_new_side(
    lines: &[DiffDisplayLine],
    range: Range<usize>,
    language: Option<&str>,
    budget: &mut SyntaxBudget,
    syntax_lines: &mut HashMap<usize, DiffSyntaxSegments>,
) -> bool {
    let included: Vec<usize> = range
        .filter(|&index| matches!(lines[index].kind, DiffDisplayKind::Context | DiffDisplayKind::Addition))
        .collect();
    if !included.iter().any(|&index| lines[index].kind == DiffDisplayKind::Context) {
        return true;
    }
    let bytes = included.iter().map(|&index| lines[index].text.len() + 1).sum::<usize>();
    if bytes > budget.bytes || included.len() > budget.lines {
        return false;
    }
    budget.bytes -= bytes;
    budget.lines -= included.len();

    let source = included
        .iter()
        .map(|&index| lines[index].text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let theme = syntax_highlight::get_active_syntax_theme();
    let highlighted = syntax_highlight::highlight_code_to_anstyle_line_segments(&source, language, theme, true);
    syntax_lines.extend(
        included
            .into_iter()
            .zip(highlighted)
            .filter(|(index, _)| lines[*index].kind == DiffDisplayKind::Context),
    );
    true
}

/// Index ranges of the files in a diff. Text before the first file belongs to it.
fn file_ranges(lines: &[DiffDisplayLine]) -> Vec<Range<usize>> {
    let is_metadata =
        |line: &DiffDisplayLine, prefix: &str| line.kind == DiffDisplayKind::Metadata && line.text.starts_with(prefix);
    // Git output repeats each file as `---`/`+++`; plain diffs have only those.
    let prefix = if lines.iter().any(|line| is_metadata(line, "diff --git ")) {
        "diff --git "
    } else {
        "--- "
    };
    ranges_starting_at(lines, 0..lines.len(), |line| is_metadata(line, prefix))
}

/// Splits `range` before every line that `starts`, dropping empty pieces.
fn ranges_starting_at(
    lines: &[DiffDisplayLine],
    range: Range<usize>,
    starts: impl Fn(&DiffDisplayLine) -> bool,
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = range.start;
    for index in range.clone() {
        if index > start && starts(&lines[index]) {
            ranges.push(start..index);
            start = index;
        }
    }
    if start < range.end {
        ranges.push(start..range.end);
    }
    ranges
}

/// New-side path named by the headers of one file.
fn file_header_path(lines: &[DiffDisplayLine]) -> Option<String> {
    lines
        .iter()
        .take_while(|line| line.kind == DiffDisplayKind::Metadata)
        .filter(|line| !line.text.starts_with("--- "))
        .filter_map(|line| parse_diff_git_path(&line.text).or_else(|| parse_diff_marker_path(&line.text)))
        .last()
}
