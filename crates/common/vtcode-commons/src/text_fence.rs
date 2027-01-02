//! Shared fenced-code-block scanning and tool-name hygiene.
//!
//! Content-derived tool-call extraction must not treat markup inside fences
//! (documentation, test fixtures) or mid-prose tag mentions as executable
//! calls. This module is pure infrastructure used by the runloop `text_tools`
//! parsers and the skill sub-LLM textual fallback.

/// Maximum accepted tool-name length for content-derived calls.
const MAX_CLEAN_TOOL_NAME_LEN: usize = 64;

/// A line of 3+ backticks or tildes, which may open or close a code block.
struct Fence<'a> {
    marker: char,
    len: usize,
    /// Text after the run; a closing fence has none.
    info: &'a str,
}

impl<'a> Fence<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let line = line.trim();
        let marker = line.chars().next().filter(|first| matches!(first, '`' | '~'))?;
        let info = line.trim_start_matches(marker);
        let len = line.len() - info.len();
        (len >= 3).then(|| Self { marker, len, info: info.trim() })
    }

    /// Whether this line closes the block that `open` started. A shorter run is
    /// body text, so a longer fence can quote a shorter one.
    fn closes(&self, open: &Self) -> bool {
        self.marker == open.marker && self.len >= open.len && self.info.is_empty()
    }
}

/// One closed backtick-fenced block: its info-string language and body lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeFenceBlock {
    pub language: Option<String>,
    pub lines: Vec<String>,
}

/// Every closed backtick-fenced block of `text`, in order.
pub fn extract_code_fence_blocks(text: &str) -> Vec<CodeFenceBlock> {
    let mut blocks = Vec::new();
    let mut open: Option<(Fence<'_>, CodeFenceBlock)> = None;
    for line in text.lines() {
        let fence = Fence::parse(line).filter(|fence| fence.marker == '`');
        match (fence, &mut open) {
            (Some(fence), Some((opener, _))) if fence.closes(opener) => {
                blocks.extend(open.take().map(|(_, block)| block));
            }
            (_, Some((_, block))) => block.lines.push(line.trim_end_matches('\r').to_string()),
            (Some(fence), None) => {
                let language = fence.info.split_whitespace().next().unwrap_or_default();
                let language = language.trim_matches(['"', '\'', '`']).to_ascii_lowercase();
                let block = CodeFenceBlock {
                    language: (!language.is_empty()).then_some(language),
                    lines: Vec::new(),
                };
                open = Some((fence, block));
            }
            (None, None) => {}
        }
    }
    blocks
}

/// Byte ranges of `text` outside fenced code blocks.
///
/// Markup inside a fence is quoted documentation, not an executable call.
fn unfenced_byte_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut open: Option<Fence<'_>> = None;
    let mut segment_start = 0usize;
    let mut cursor = 0usize;
    for line in text.split_inclusive('\n') {
        let line_start = cursor;
        cursor += line.len();
        let Some(fence) = Fence::parse(line) else {
            continue;
        };
        match &open {
            Some(opener) if fence.closes(opener) => open = None,
            Some(_) => continue,
            None => {
                ranges.push(segment_start..line_start);
                open = Some(fence);
            }
        }
        segment_start = cursor;
    }
    // Fail-open for truncated streams: an unclosed fence opener must not
    // swallow a real tool call in the tail (existing runloop contract).
    // Closed fences still exclude their bodies via the ranges above.
    ranges.push(segment_start..text.len());
    ranges.retain(|range| range.start < range.end);
    ranges
}

/// First byte offset of `needle` at or after `from`, outside fenced code blocks.
pub fn find_unfenced_from(text: &str, needle: &str, from: usize) -> Option<usize> {
    unfenced_byte_ranges(text).into_iter().find_map(|range| {
        let start = range.start.max(from);
        if start >= range.end {
            return None;
        }
        text.get(start..range.end)
            .and_then(|slice| slice.find(needle))
            .map(|index| start + index)
    })
}

/// Whether `raw` is a clean tool identifier (not prose, not a fixture blob).
pub fn is_clean_tool_name(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_CLEAN_TOOL_NAME_LEN {
        return false;
    }
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// Whether `raw` is safe to dispatch as a native tool name (not a prose blob).
///
/// Allows MCP-visible names (`mcp__github__list`) and names with `:`/`-`/`.`
/// while rejecting whitespace/newlines/backticks and absurd lengths.
pub fn is_dispatchable_tool_name(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_CLEAN_TOOL_NAME_LEN {
        return false;
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_whitespace() || matches!(ch, '`' | '\u{2014}' | '\u{2013}'))
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfenced_ranges_exclude_fence_bodies() {
        let text = "before\n```sh\nINSIDE\n```\nafter\n";
        let ranges = unfenced_byte_ranges(text);
        assert_eq!(ranges.len(), 2);
        let first = ranges.first().expect("first unfenced range");
        let second = ranges.get(1).expect("second unfenced range");
        assert!(text.get(first.clone()).is_some_and(|slice| slice.contains("before")));
        assert!(text.get(second.clone()).is_some_and(|slice| slice.contains("after")));
    }

    #[test]
    fn find_unfenced_skips_matches_inside_fences() {
        let text = "docs\n```\nNEEDLE\n```\nok NEEDLE\n";
        let hit = find_unfenced_from(text, "NEEDLE", 0).expect("unfenced match");
        assert_eq!(text.get(hit..hit + "NEEDLE".len()), Some("NEEDLE"));
    }

    #[test]
    fn longer_fence_quotes_a_shorter_one() {
        let text = "````md\n```sh\nNEEDLE\n```\nNEEDLE\n````\nafter\n";
        assert_eq!(find_unfenced_from(text, "NEEDLE", 0), None);
        assert!(find_unfenced_from(text, "after", 0).is_some());
        let blocks = extract_code_fence_blocks(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].language.as_deref(), Some("md"));
        assert_eq!(blocks[0].lines, ["```sh", "NEEDLE", "```", "NEEDLE"]);
    }

    #[test]
    fn closing_fence_may_be_longer_than_the_opening_one() {
        let text = "```rust\nbody\n````\nNEEDLE\n";
        assert!(find_unfenced_from(text, "NEEDLE", 0).is_some());
        assert_eq!(extract_code_fence_blocks(text)[0].lines, ["body"]);
    }

    #[test]
    fn clean_and_dispatchable_name_rules() {
        assert!(is_clean_tool_name("exec_command"));
        assert!(!is_clean_tool_name("has space"));
        assert!(is_dispatchable_tool_name("mcp::github::list"));
        assert!(!is_dispatchable_tool_name("has space"));
    }
}
