//! Projection of detected link ranges onto wrapped display rows.

use super::*;

/// A wrapped display row anchored in the original unwrapped text.
///
/// Dimension key: `start`/`end` are byte offsets into the original text,
/// `indent` counts leading wrapped-row bytes (hanging indent) that are
/// absent from the original.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LocatedRow {
    /// Byte offset where the row body starts in the original text.
    start: usize,
    /// Byte offset where the row body ends in the original text.
    pub(super) end: usize,
    /// Leading row bytes (hanging indent) absent from the original text.
    indent: usize,
}

/// Locate a wrapped display row inside the original unwrapped text.
///
/// Word-boundary wrapping is not lossless: the break whitespace is dropped
/// and bullet-aware wrapping prepends a hanging indent (e.g. `  ` under
/// `• `) that never existed in the source. Accumulating row byte lengths
/// therefore drifts a little further with every wrap, projecting link ranges
/// onto the wrong columns so underlines spill into neighboring words.
/// Instead, anchor each row by searching for its body text from the current
/// cursor, which transparently skips dropped break whitespace and added
/// indents.
///
/// Returns `None` when the row body cannot be found (defensive only: the
/// wrappers preserve mid-row text, so this means the row carries no
/// mappable content and callers should leave it undecorated).
pub(super) fn locate_wrapped_row(original_text: &str, cursor: usize, wrapped_text: &str) -> Option<LocatedRow> {
    if wrapped_text.is_empty() {
        return Some(LocatedRow { start: cursor, end: cursor, indent: 0 });
    }
    let rest = original_text.get(cursor..)?;
    // Fast path: the row continues exactly where the cursor is (no wrapping
    // transformation at this boundary).
    if rest.starts_with(wrapped_text) {
        return Some(LocatedRow {
            start: cursor,
            end: cursor + wrapped_text.len(),
            indent: 0,
        });
    }
    // General path: strip the wrapper-added hanging indent, then locate the
    // body text. Leading content indent that genuinely exists in the source
    // is harmless here: link matches never start inside whitespace, and the
    // indent offset is added back when translating to row space.
    let body = wrapped_text.trim_start_matches([' ', '\t']);
    let indent = wrapped_text.len() - body.len();
    if body.is_empty() {
        return Some(LocatedRow { start: cursor, end: cursor, indent });
    }
    let offset = rest.find(body)?;
    let row_start = cursor + offset;
    Some(LocatedRow {
        start: row_start,
        end: row_start + body.len(),
        indent,
    })
}

/// Translate an original-space link range onto a located wrapped row.
///
/// Returns row-space byte bounds (char-boundary fixed), or `None` when the
/// match does not overlap the row.
fn project_match_onto_located_row(
    link_start: usize,
    link_end: usize,
    located: &LocatedRow,
    wrapped_text: &str,
) -> Option<(usize, usize)> {
    let overlap_start = link_start.max(located.start);
    let overlap_end = link_end.min(located.end);
    if overlap_start >= overlap_end {
        return None;
    }

    let mut relative_start = overlap_start - located.start + located.indent;
    let mut relative_end = overlap_end - located.start + located.indent;
    if !wrapped_text.is_char_boundary(relative_start) {
        relative_start = wrapped_text.floor_char_boundary(relative_start);
    }
    if !wrapped_text.is_char_boundary(relative_end) {
        relative_end = wrapped_text.ceil_char_boundary(relative_end);
    }

    (relative_start < relative_end && relative_end <= wrapped_text.len()).then_some((relative_start, relative_end))
}

/// Emit one callback per detected link overlapping a located row, with
/// row-space byte bounds. Centralizes the overlap/width filtering so both
/// decoration sites stay consistent.
pub(super) fn each_projected_row_link(
    matches: &[DetectedLinkMatch],
    located: &LocatedRow,
    wrapped_text: &str,
    mut emit: impl FnMut(usize, usize, &DetectedLinkMatch),
) {
    for link_match in matches {
        let Some((relative_start, relative_end)) =
            project_match_onto_located_row(link_match.start, link_match.end, located, wrapped_text)
        else {
            continue;
        };
        if display_width(&wrapped_text[relative_start..relative_end]) == 0 {
            continue;
        }
        emit(relative_start, relative_end, link_match);
    }
}

pub(crate) fn project_detected_links_onto_wrapped_lines(
    wrapped_lines: &[Line<'static>],
    original_text: &str,
    workspace_root: Option<&Path>,
) -> Vec<Vec<RenderedTranscriptLink>> {
    // Fast reject: plain prose never needs link projection. Skipping this was
    // a per-row String + regex cost on every reflow (hotpath).
    if !may_contain_link_candidate_text(original_text) {
        return vec![Vec::new(); wrapped_lines.len()];
    }
    let matches = detect_transcript_link_matches(original_text, workspace_root);
    let mut projected = Vec::with_capacity(wrapped_lines.len());
    // Rows are anchored by searching for their body text (see
    // `locate_wrapped_row`): wrapping drops break whitespace and may prepend
    // a hanging indent, so byte lengths do not accumulate.
    let mut cursor = 0usize;

    for wrapped_line in wrapped_lines {
        let wrapped_text = transcript_line_text(wrapped_line);
        let mut line_links = Vec::new();
        if let Some(located) = locate_wrapped_row(original_text, cursor, &wrapped_text) {
            cursor = located.end;
            each_projected_row_link(&matches, &located, &wrapped_text, |relative_start, relative_end, link_match| {
                let start_col = display_width(&wrapped_text[..relative_start]);
                let width = display_width(&wrapped_text[relative_start..relative_end]);

                line_links.push(RenderedTranscriptLink {
                    start: relative_start,
                    end: relative_end,
                    start_col,
                    width,
                    target: InlineLinkTarget::Url(transcript_link_target_string(&link_match.target)),
                });
            });
        }

        projected.push(line_links);
    }

    projected
}
