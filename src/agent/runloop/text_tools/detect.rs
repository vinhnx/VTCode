use super::collect_enclosed_regions;
use serde_json::Value;

use crate::agent::runloop::text_tools::canonical::{
    DIRECT_FUNCTION_ALIASES, TEXTUAL_TOOL_PREFIXES, canonicalize_tool_result,
};
use crate::agent::runloop::text_tools::parse_args::{find_matching_delimiter, parse_textual_arguments};
use crate::agent::runloop::text_tools::parse_bracketed::{collect_bracketed_regions, parse_bracketed_tool_call};
use crate::agent::runloop::text_tools::parse_channel::{collect_channel_regions, parse_channel_tool_call};
use crate::agent::runloop::text_tools::parse_dsml::{
    collect_dsml_regions, contains_dsml_markup, parse_dsml_tool_call_raw, strip_dsml_markup,
};
use crate::agent::runloop::text_tools::parse_structured::{
    find_rust_struct_tool_call_spans, parse_rust_struct_tool_call,
};
use crate::agent::runloop::text_tools::parse_tagged::{collect_tagged_regions, parse_tagged_tool_call};
use crate::agent::runloop::text_tools::parse_yaml::parse_yaml_tool_call;

const MAX_TEXTUAL_NESTING_DEPTH: usize = 256;

/// One textual tool-call format.
struct TextualToolParser {
    name: &'static str,
    /// The raw tool name and arguments of the first call in the text.
    parse: fn(&str) -> Option<(String, Value)>,
    /// Appends the byte ranges this format claims, parseable or not.
    regions: fn(&str, &mut Vec<(usize, usize)>),
    /// Whether the name must be on the known-tool allowlist.
    validate_name: bool,
}

/// Every supported format, in the order they are tried.
const PARSERS: [TextualToolParser; 8] = [
    TextualToolParser {
        name: "channel",
        parse: parse_channel_tool_call,
        regions: collect_channel_regions,
        validate_name: true,
    },
    TextualToolParser {
        name: "dsml",
        parse: parse_dsml_tool_call_raw,
        regions: collect_dsml_regions,
        validate_name: true,
    },
    TextualToolParser {
        name: "tagged",
        parse: parse_tagged_tool_call,
        regions: collect_tagged_regions,
        validate_name: true,
    },
    TextualToolParser {
        name: "structured",
        parse: |text| parse_rust_struct_tool_call(text).map(|(name, args, _positional)| (name, args)),
        regions: |text, regions| {
            regions.extend(find_rust_struct_tool_call_spans(text).into_iter().map(|(span, _call)| span));
        },
        validate_name: true,
    },
    TextualToolParser {
        name: "yaml",
        parse: parse_yaml_tool_call,
        regions: |_text, _regions| {},
        validate_name: true,
    },
    TextualToolParser {
        name: "bracketed",
        parse: parse_bracketed_tool_call,
        regions: collect_bracketed_regions,
        validate_name: true,
    },
    // e.g. "default_api.tool_name(...)". The prefix already marks a tool.
    TextualToolParser {
        name: "prefixed",
        parse: parse_prefixed_tool_call,
        regions: |text, regions| {
            for prefix in TEXTUAL_TOOL_PREFIXES {
                collect_prefixed_function_regions(text, prefix, regions);
            }
        },
        validate_name: false,
    },
    // e.g. "run(...)", "terminal_cmd(...)".
    TextualToolParser {
        name: "direct_alias",
        parse: parse_direct_function_alias,
        regions: |text, regions| {
            for alias in DIRECT_FUNCTION_ALIASES {
                collect_direct_function_regions(text, alias, regions);
            }
        },
        validate_name: true,
    },
];

#[cfg_attr(feature = "profiling", hotpath::measure)]
pub(crate) fn detect_textual_tool_call(text: &str) -> Option<(String, Value)> {
    let (parser, (name, args)) = PARSERS.iter().find_map(|parser| Some((parser, (parser.parse)(text)?)))?;
    tracing::debug!(parser = parser.name, tool_name = %name, "Extracted a textual tool call");
    canonicalize_tool_result(name, args, parser.validate_name)
}

/// Check whether `text` contains raw pseudo-tool-call markup markers that
/// indicate tool-call intent without requiring successful parsing.
///
/// `detect_textual_tool_call` only returns `Some` when it can fully parse and
/// canonicalize a call. Malformed or partially-serialized markup (e.g. a bare
/// `<tool_call>` tag whose payload fails to parse) slips past it. This
/// function provides a lightweight pre-scan so the recovery guard can catch
/// those cases too.
pub(crate) fn contains_pseudo_tool_call_markers(text: &str) -> bool {
    const MARKERS: &[&str] = &[
        "<tool_call",
        "</tool_call>",
        "<function=",
        "<parameter=",
        "<invoke name=",
        "<tools:call",
        "<minimax:tool_call>",
    ];
    let lowered = text.to_ascii_lowercase();
    contains_dsml_markup(text) || MARKERS.iter().any(|marker| lowered.contains(marker))
}

pub(crate) fn strip_textual_tool_call_regions(text: &str) -> String {
    let mut regions = Vec::new();
    for parser in &PARSERS {
        (parser.regions)(text, &mut regions);
    }
    // Up to four pseudo-marker scans below may each append one region.
    regions.reserve(4);

    // Pseudo-marker regions are not parseable as tool calls but still indicate
    // tool-call intent, so they are stripped separately. Lowercase the text
    // once and reuse it for all case-insensitive marker scans instead of
    // re-allocating a full copy inside each collector — this runs on every LLM
    // response, so the redundant allocations add up.
    let lowered = text.to_ascii_lowercase();
    collect_enclosed_regions(text, "<minimax:tool_call>", "</minimax:tool_call>", &mut regions);
    collect_pseudo_marker_regions(&lowered, "<tool_call>", "</tool_call", &mut regions);
    // Strip <function=name>...</function> and <parameter=name>...</parameter>
    // blocks that models emit as pseudo-tool-call markup when tools are
    // unavailable. These may appear inside a <tool_call> wrapper (already
    // handled above) or bare when the wrapper is missing.
    // Unlike `collect_enclosed_regions`, these use `collect_pseudo_marker_regions`
    // because `detect_textual_tool_call` cannot parse them (they are intentionally
    // non-parseable), but they are clearly tool-call intent by tag name alone.
    // Use close prefixes (without the trailing ">") so that both
    // `</function>` and `</function=name>` (parameterised close tags) are
    // consumed in full; the scanner advances past any suffix to the next ">".
    collect_pseudo_marker_regions(&lowered, "<function=", "</function", &mut regions);
    collect_pseudo_marker_regions(&lowered, "<parameter=", "</parameter", &mut regions);

    if regions.is_empty() {
        return if contains_dsml_markup(text) {
            strip_dsml_markup(text)
        } else {
            text.to_string()
        };
    }

    regions.sort_unstable_by_key(|(start, end)| (*start, *end));
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(regions.len());
    for (start, end) in regions {
        if start >= end || end > text.len() {
            continue;
        }
        if let Some((_, last_end)) = merged.last_mut()
            && start <= *last_end
        {
            *last_end = (*last_end).max(end);
            continue;
        }
        merged.push((start, end));
    }

    let mut stripped = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for (start, end) in merged {
        stripped.push_str(&text[cursor..start]);
        cursor = end;
    }
    stripped.push_str(&text[cursor..]);
    if contains_dsml_markup(&stripped) {
        strip_dsml_markup(&stripped)
    } else {
        stripped
    }
}

/// Like `collect_enclosed_regions` but accepts regions that contain
/// pseudo-tool-call markers even when `detect_textual_tool_call` cannot
/// parse them. Used for `<function=…>` and `<parameter=…>` blocks whose
/// payload is intentionally not parseable by the full tool-call parser.
///
/// `close_prefix` is matched case-insensitively as a tag prefix (e.g.
/// `"</function"`). After finding the prefix the scanner advances past any
/// suffix bytes (e.g. `"=apply_patch"`) to the next `>`, so both
/// `</function>` and `</function=name>` are handled correctly.
fn collect_pseudo_marker_regions(
    lowered: &str,
    open_marker: &str,
    close_prefix: &str,
    regions: &mut Vec<(usize, usize)>,
) {
    let open_lower = open_marker.to_ascii_lowercase();
    let close_lower = close_prefix.to_ascii_lowercase();
    let mut search_start = 0usize;
    while let Some(relative_start) = lowered[search_start..].find(&open_lower) {
        let start = search_start + relative_start;
        let content_start = start + open_marker.len();
        let end = lowered[content_start..].find(&close_lower).map_or(lowered.len(), |idx| {
            // Advance past the prefix bytes to the next '>' so that both
            // `</function>` and `</function=name>` are consumed in full.
            let prefix_end = content_start + idx + close_prefix.len();
            lowered[prefix_end..]
                .find('>')
                .map_or(lowered.len(), |extra| prefix_end + extra + 1)
        });
        if start < end && end <= lowered.len() {
            regions.push((start, end));
        }
        search_start = end.max(content_start);
    }
}

fn collect_prefixed_function_regions(text: &str, prefix: &str, regions: &mut Vec<(usize, usize)>) {
    let mut search_start = 0usize;
    while let Some(relative_start) = text[search_start..].find(prefix) {
        let start = search_start + relative_start;
        let after_prefix = start + prefix.len();
        let Some(paren_relative) = text[after_prefix..].find('(') else {
            break;
        };
        let paren_index = after_prefix + paren_relative;
        // Use shared delimiter matcher (pass paren index, not args_start)
        let Some(args_end) = find_matching_delimiter(text, paren_index, '(', ')', MAX_TEXTUAL_NESTING_DEPTH) else {
            tracing::debug!(
                prefix = %prefix,
                "Rejected prefixed function call due to unmatched parentheses"
            );
            search_start = after_prefix;
            continue;
        };
        let end = args_end + 1;
        let (region_start, region_end) = expand_wrapping_function_region(text, start, end);
        if region_start < region_end && region_end <= text.len() {
            regions.push((region_start, region_end));
        }
        search_start = end;
    }
}

fn collect_direct_function_regions(text: &str, alias: &str, regions: &mut Vec<(usize, usize)>) {
    let lowered = text.to_ascii_lowercase();
    let alias_lower = alias.to_ascii_lowercase();
    let mut search_start = 0usize;
    while let Some(relative_start) = lowered[search_start..].find(&alias_lower) {
        let start = search_start + relative_start;
        let alias_end = start + alias_lower.len();
        if start > 0
            && let Some(prev) = lowered[..start].chars().next_back()
            && (prev.is_ascii_alphanumeric() || prev == '_')
        {
            search_start = alias_end;
            continue;
        }
        let mut paren_index = None;
        for (relative, ch) in text[alias_end..].char_indices() {
            if ch.is_whitespace() {
                continue;
            }
            if ch == '(' {
                paren_index = Some(alias_end + relative);
            }
            break;
        }
        let Some(paren_pos) = paren_index else {
            search_start = alias_end;
            continue;
        };
        // Use shared delimiter matcher (pass paren index, not args_start)
        let Some(args_end) = find_matching_delimiter(text, paren_pos, '(', ')', MAX_TEXTUAL_NESTING_DEPTH) else {
            tracing::debug!(
                alias = %alias,
                "Rejected direct function call due to unmatched parentheses"
            );
            search_start = alias_end;
            continue;
        };
        let end = args_end + 1;
        let (region_start, region_end) = expand_wrapping_function_region(text, start, end);
        if region_start < region_end && region_end <= text.len() {
            regions.push((region_start, region_end));
        }
        search_start = end;
    }
}

fn expand_wrapping_function_region(text: &str, start: usize, end: usize) -> (usize, usize) {
    let before = text[..start].trim_end();
    if !before.ends_with('(') {
        return (start, end);
    }

    let open_paren = before.len() - 1;
    let mut wrapper_start = open_paren;
    for (index, ch) in text[..open_paren].char_indices().rev() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' {
            wrapper_start = index;
        } else {
            break;
        }
    }
    if wrapper_start == open_paren {
        return (start, end);
    }

    let after_inner_whitespace = text[end..]
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .map(char::len_utf8)
        .sum::<usize>();
    let close_start = end + after_inner_whitespace;
    if text[close_start..].starts_with(')') {
        (wrapper_start, close_start + 1)
    } else {
        (start, end)
    }
}

fn parse_prefixed_tool_call(text: &str) -> Option<(String, Value)> {
    TEXTUAL_TOOL_PREFIXES.iter().find_map(|prefix| {
        text.match_indices(prefix).find_map(|(at, _)| {
            let name_start = at + prefix.len();
            let tail = &text[name_start..];
            let name_len = tail.find(|ch: char| !is_name_char(ch)).unwrap_or(tail.len());
            if name_len == 0 {
                return None;
            }
            let open = name_start + name_len + tail[name_len..].find('(')?;
            Some((tail[..name_len].to_string(), parse_call_arguments(text, open)?))
        })
    })
}

fn parse_direct_function_alias(text: &str) -> Option<(String, Value)> {
    let lowered = text.to_ascii_lowercase();
    DIRECT_FUNCTION_ALIASES.iter().find_map(|alias| {
        let alias_lower = alias.to_ascii_lowercase();
        lowered.match_indices(&alias_lower).find_map(|(start, _)| {
            if lowered[..start].ends_with(is_name_char) {
                return None;
            }
            let rest = text[start + alias_lower.len()..].trim_start();
            if !rest.starts_with('(') {
                return None;
            }
            Some((alias.to_string(), parse_call_arguments(text, text.len() - rest.len())?))
        })
    })
}

fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// The arguments inside the parentheses that open at byte `open`.
fn parse_call_arguments(text: &str, open: usize) -> Option<Value> {
    let close = find_matching_delimiter(text, open, '(', ')', MAX_TEXTUAL_NESTING_DEPTH)?;
    parse_textual_arguments(&text[open + 1..close])
}
