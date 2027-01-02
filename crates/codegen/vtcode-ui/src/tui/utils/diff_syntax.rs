//! Syntax colors for diff rows, shared by the transcript, the review overlay,
//! and markdown diff blocks.
//!
//! Unchanged and added lines carry syntax colors; deleted lines stay neutral so
//! the new code is what stands out. Syntax colors are chosen for the theme
//! background, so [`diff_text_runs`] shades them until they are readable on the
//! row tint or changed-word chip they land on.

use std::collections::HashMap;
use std::ops::Range;

use anstyle::{Color, Effects, Style as AnsiStyle};
use vtcode_commons::diff_paths::{
    is_prose_language_hint, language_hint_from_path, parse_diff_git_path, parse_diff_marker_path,
};
use vtcode_diff::{DiffDisplayKind, DiffDisplayLine};

use crate::theme::{active_styles, get_minimum_contrast, readable_on};
use crate::tui::ui::syntax_highlight;

/// A styled piece of one source line.
pub type SyntaxSegment = (AnsiStyle, String);

const MAX_DIFF_SYNTAX_BYTES: usize = 512 * 1024;
const MAX_DIFF_SYNTAX_LINES: usize = 10_000;

/// Syntax of the unchanged and added lines of a diff, by index into its display
/// lines. Line numbers cannot be the key: they repeat across files.
#[derive(Clone, Debug, Default)]
pub struct DiffSyntax {
    lines: HashMap<usize, Vec<SyntaxSegment>>,
}

impl DiffSyntax {
    /// Highlight `lines`. `file_path` names the file when no header does.
    pub fn highlight(lines: &[DiffDisplayLine], file_path: &str) -> Self {
        Self { lines: new_side_syntax(lines, file_path) }
    }

    /// Syntax of the line at `index`; `None` for deletions, headers, prose,
    /// unknown languages, and lines over the size budget.
    pub fn line(&self, index: usize) -> Option<&[SyntaxSegment]> {
        self.lines.get(&index).map(Vec::as_slice)
    }

    /// Keep only the lines whose index `keep` accepts.
    pub fn retain(&mut self, keep: impl Fn(usize) -> bool) {
        self.lines.retain(|&index, _| keep(index));
    }
}

/// A piece of a diff row painted in one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffTextRun {
    pub range: Range<usize>,
    pub style: AnsiStyle,
    /// Inside a changed-word range.
    pub(crate) changed: bool,
}

/// `foreground`, shaded only as far as readability on `background` requires.
pub fn readable_diff_fg(foreground: Color, background: Color) -> Color {
    readable_on(foreground, background, get_minimum_contrast())
}

/// Split `text` into styled runs.
///
/// `base` is the row style and fills in where `syntax` sets no color. `text`
/// starts `syntax_offset` bytes into the highlighted line. `changed` ranges get
/// `word_bg`. Syntax on a row without a tint is made readable on the theme
/// background, because some syntax themes are too pale for the UI theme.
pub fn diff_text_runs(
    text: &str,
    base: AnsiStyle,
    syntax: Option<&[SyntaxSegment]>,
    syntax_offset: usize,
    changed: &[(usize, usize)],
    word_bg: Option<Color>,
) -> Vec<DiffTextRun> {
    let mut boundaries = vec![0, text.len()];
    let mut intervals = Vec::new();
    let mut end = 0usize;
    for (style, segment) in syntax.unwrap_or_default() {
        let start = end;
        end += segment.len();
        if end > syntax_offset && start < syntax_offset + text.len() {
            let local = start.saturating_sub(syntax_offset)..(end - syntax_offset).min(text.len());
            boundaries.extend([local.start, local.end]);
            intervals.push((local, *style));
        }
    }
    for &(start, end) in changed {
        boundaries.extend([start.min(text.len()), end.min(text.len())]);
    }
    // Ranges into a truncated line can end inside a character.
    boundaries.retain(|&boundary| text.is_char_boundary(boundary));
    boundaries.sort_unstable();
    boundaries.dedup();

    let theme_background = (!intervals.is_empty()).then(|| active_styles().background);
    boundaries
        .windows(2)
        .map(|pair| {
            let (start, end) = (pair[0], pair[1]);
            let changed = changed.iter().any(|&(from, to)| start < to && end > from);
            let syntax = intervals
                .iter()
                .find(|(interval, _)| start < interval.end && end > interval.start)
                .map(|(_, syntax)| syntax);
            let mut style = syntax
                .map_or(base, |syntax| {
                    syntax
                        .fg_color(syntax.get_fg_color().or(base.get_fg_color()))
                        .effects(syntax.get_effects().remove(Effects::DIMMED))
                })
                .bg_color(if changed {
                    word_bg.or(base.get_bg_color())
                } else {
                    base.get_bg_color()
                });
            let surface = style.get_bg_color().or(theme_background.filter(|_| syntax.is_some()));
            if let (Some(foreground), Some(background)) = (style.get_fg_color(), surface) {
                style = style.fg_color(Some(readable_diff_fg(foreground, background)));
            }
            DiffTextRun { range: start..end, style, changed }
        })
        .collect()
}

/// Whether highlighting `language` can add color.
fn has_grammar(language: Option<&str>) -> bool {
    !is_prose_language_hint(language)
        && language.is_some_and(|hint| {
            !std::ptr::eq(syntax_highlight::find_syntax_by_token(hint), syntax_highlight::find_syntax_plain_text())
        })
}

/// Highlights the new side of a diff, one file at a time, in file order.
///
/// Parser state survives hunk boundaries, so multi-line strings and comments
/// split across hunks stay correctly highlighted.
fn new_side_syntax(lines: &[DiffDisplayLine], file_path: &str) -> HashMap<usize, Vec<SyntaxSegment>> {
    let mut syntax_lines = HashMap::new();
    let mut budget = SyntaxBudget {
        bytes: MAX_DIFF_SYNTAX_BYTES,
        lines: MAX_DIFF_SYNTAX_LINES,
    };
    for file in file_ranges(lines) {
        let path = file_header_path(&lines[file.clone()]);
        let language = language_hint_from_path(path.as_deref().unwrap_or(file_path));
        if !has_grammar(language.as_deref())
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
    syntax_lines: &mut HashMap<usize, Vec<SyntaxSegment>>,
) -> bool {
    let included: Vec<usize> = range
        .filter(|&index| matches!(lines[index].kind, DiffDisplayKind::Context | DiffDisplayKind::Addition))
        .collect();
    if included.is_empty() {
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
    let highlighted = syntax_highlight::highlight_code_to_anstyle_line_segments(&source, language, theme);
    syntax_lines.extend(included.into_iter().zip(highlighted));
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
