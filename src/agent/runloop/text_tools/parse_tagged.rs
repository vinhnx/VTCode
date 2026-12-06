use super::collect_enclosed_regions;
use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::agent::runloop::text_tools::parse_args::{
    find_matching_delimiter, normalize_command_string, parse_key_value_arguments, parse_scalar_value, split_indexed_key,
};
use crate::agent::runloop::text_tools::parser::{ParseResult, ParsedToolCall, TextualToolParser};

const MAX_TAGGED_NESTING_DEPTH: usize = 256;
const TOOL_TAG: &str = "<tool_call>";
const TOOL_TAG_CLOSE: &str = "</tool_call>";
const ARG_KEY_TAG: &str = "<arg_key>";
const ARG_VALUE_TAG: &str = "<arg_value>";
const ARG_KEY_CLOSE: &str = "</arg_key>";
const ARG_VALUE_CLOSE: &str = "</arg_value>";

#[cfg_attr(feature = "profiling", hotpath::measure)]
pub(super) fn parse_tagged_tool_call(text: &str) -> Option<(String, Value)> {
    parse_standard_tagged_tool_call(text)
        .or_else(|| parse_minimax_tool_call(text))
        .or_else(|| parse_function_equals_tool_call(text))
}

fn parse_standard_tagged_tool_call(text: &str) -> Option<(String, Value)> {
    // Scan unfenced candidates: a mid-prose mention of the tag (or a fenced
    // documentation example) must not bind. Keep trying later occurrences when
    // the name after a match is not a clean tool identifier.
    let mut search_from = 0usize;
    loop {
        let start = super::code_fence::find_unfenced_from(text, TOOL_TAG, search_from)?;
        let rest_initial = &text[start + TOOL_TAG.len()..];

        // Find the end of the tool name. It ends at:
        // 1. The first '<' (start of next tag)
        // 2. The first '{' (start of JSON arguments)
        // 3. The first whitespace (separator for key=value arguments)
        // 4. The end of the string
        let name_end = rest_initial
            .find(|c: char| c == '<' || c == '{' || c.is_whitespace())
            .unwrap_or(rest_initial.len());

        let name = rest_initial[..name_end].trim().to_string();
        if name.is_empty() || !super::canonical::is_clean_tool_name(&name) {
            // Documentation mention or prose fragment — try the next tag.
            search_from = start + TOOL_TAG.len();
            continue;
        }

        if let Some(parsed) = finish_parse_standard_tagged_tool_call(rest_initial, name_end, name) {
            return Some(parsed);
        }
        // Clean name but payload failed to parse — try the next tag.
        search_from = start + TOOL_TAG.len();
    }
}

fn finish_parse_standard_tagged_tool_call(
    rest_initial: &str,
    name_end: usize,
    name: String,
) -> Option<(String, Value)> {
    let mut rest = &rest_initial[name_end..];
    let mut object = Map::new();
    let mut indexed_values: BTreeMap<String, BTreeMap<usize, Value>> = BTreeMap::new();

    // First, try standard <arg_key>/<arg_value> parsing
    let mut found_arg_tags = false;
    while let Some(key_index) = rest.find(ARG_KEY_TAG) {
        found_arg_tags = true;
        rest = &rest[key_index + ARG_KEY_TAG.len()..];
        let (raw_key, after_key) = read_tag_text_until_close(rest, ARG_KEY_CLOSE);
        if raw_key.is_empty() {
            rest = after_key;
            continue;
        }

        rest = after_key;
        let Some(value_index) = rest.find(ARG_VALUE_TAG) else {
            break;
        };
        rest = &rest[value_index + ARG_VALUE_TAG.len()..];
        let (raw_value, after_value) = read_tag_text_until_close(rest, ARG_VALUE_CLOSE);
        rest = after_value;

        let key = raw_key.trim();
        let value = parse_scalar_value(raw_value.trim());
        if let Some((base, index)) = split_indexed_key(key) {
            indexed_values.entry(base.to_string()).or_default().insert(index, value);
        } else {
            object.insert(key.to_string(), value);
        }
    }

    // If no arg tags found, try fallback parsing for malformed output
    // e.g., <tool_call>list_files<tool_call>{"path": "/tmp"} or <tool_call>read_file path="/tmp"
    if !found_arg_tags && object.is_empty() {
        let after_name = &rest_initial[name_end..];
        // Determine the content boundary (next <tool_call>, </tool_call>, or end)
        let content_end = after_name
            .find(TOOL_TAG)
            .or_else(|| after_name.find(TOOL_TAG_CLOSE))
            .unwrap_or(after_name.len());
        let content = after_name[..content_end].trim();

        if !content.is_empty() {
            // Try parsing as JSON first
            if let Some(json_start) = content.find('{') {
                let json_content = &content[json_start..];
                // Use shared delimiter matcher to find matching closing brace
                if let Some(json_end) = find_matching_delimiter(json_content, 0, '{', '}', MAX_TAGGED_NESTING_DEPTH) {
                    if let Ok(parsed) = serde_json::from_str::<Value>(&json_content[..json_end + 1])
                        && let Some(obj) = parsed.as_object()
                    {
                        for (k, v) in obj {
                            object.insert(k.clone(), v.clone());
                        }
                    }
                }
            }

            // If JSON parsing didn't work, try key=value or key:value pairs
            if object.is_empty()
                && let Some(parsed) = parse_key_value_arguments(content)
                && let Some(obj) = parsed.as_object()
            {
                for (k, v) in obj {
                    object.insert(k.clone(), v.clone());
                }
            }
        }
    }

    for (base, entries) in indexed_values {
        let offset = if entries.contains_key(&0) {
            0usize
        } else {
            entries.keys().next().cloned().unwrap_or(0)
        };

        let mut ordered: Vec<Value> = Vec::new();
        for (index, value) in entries {
            let normalized = index.saturating_sub(offset);
            if normalized >= ordered.len() {
                ordered.resize(normalized + 1, Value::Null);
            }
            ordered[normalized] = value;
        }

        while matches!(ordered.last(), Some(Value::Null)) {
            ordered.pop();
        }

        object.insert(base, Value::Array(ordered));
    }

    if let Some(Value::String(command)) = object.get("command").cloned()
        && let Some(array) = normalize_command_string(&command)
    {
        object.insert("command".to_string(), Value::Array(array));
    }

    Some((name.to_string(), Value::Object(object)))
}

/// Open/close tag pair for the `<tools:call name="NAME">` dialect.
///
/// Some checkpoints (e.g. minimax-m3 served through OpenAI-compatible
/// providers with no tool schemas on the wire) wrap `<tools:call>` blocks in
/// a `<tool_call>` envelope instead of using `<invoke>`; without a parser for
/// this variant the raw XML leaked into the transcript as a final answer in
/// plan mode (turn_887/turn_888).
const TOOLS_CALL_TAG: &str = "<tools:call name=\"";
const TOOLS_CALL_CLOSE: &str = "</tools:call>";

fn parse_minimax_tool_call(text: &str) -> Option<(String, Value)> {
    // Strip provider noise (e.g. MiniMax `]<]minimax[>[`) so tag boundaries
    // parse cleanly. Delegates to the centralized provider-noise module so the
    // noise vocabulary stays in one place.
    let cleaned_text = crate::agent::runloop::unified::turn::provider_noise::strip_provider_noise(text);
    let working_text = cleaned_text.as_str();

    parse_invoke_style_tool_call(working_text, "<invoke name=\"", "</invoke>")
        .or_else(|| parse_invoke_style_tool_call(working_text, TOOLS_CALL_TAG, TOOLS_CALL_CLOSE))
}

fn parse_invoke_style_tool_call(working_text: &str, invoke_tag: &str, invoke_close: &str) -> Option<(String, Value)> {
    const PARAMETER_TAG: &str = "<parameter name=\"";
    const PARAMETER_CLOSE: &str = "</parameter>";

    let invoke_start = working_text.find(invoke_tag)?;
    let invoke_rest = &working_text[invoke_start + invoke_tag.len()..];
    let name_end = invoke_rest.find('"')?;
    let name = invoke_rest[..name_end].trim().to_string();
    if name.is_empty() {
        return None;
    }

    let after_name = &invoke_rest[name_end + 1..];
    let body_start = after_name.find('>')?;
    let after_invoke_tag = &after_name[body_start + 1..];
    let invoke_body_end = after_invoke_tag.find(invoke_close).unwrap_or(after_invoke_tag.len());
    let mut rest = &after_invoke_tag[..invoke_body_end];

    let mut object = Map::new();
    let mut indexed_values: BTreeMap<String, BTreeMap<usize, Value>> = BTreeMap::new();

    // First, try parsing <parameter name="..."> tags (old format)
    let mut found_parameter_tags = false;
    let original_rest = rest;
    while let Some(parameter_start) = rest.find(PARAMETER_TAG) {
        found_parameter_tags = true;
        rest = &rest[parameter_start + PARAMETER_TAG.len()..];

        let parameter_name_end = match rest.find('"') {
            Some(index) => index,
            None => break,
        };
        let parameter_name = rest[..parameter_name_end].trim();
        if parameter_name.is_empty() {
            break;
        }

        let after_parameter_name = &rest[parameter_name_end + 1..];
        let value_start = match after_parameter_name.find('>') {
            Some(index) => index,
            None => break,
        };
        rest = &after_parameter_name[value_start + 1..];

        let value_end = rest.find(PARAMETER_CLOSE).unwrap_or(rest.len());
        let value = parse_scalar_value(rest[..value_end].trim());

        if let Some((base, index)) = split_indexed_key(parameter_name) {
            indexed_values.entry(base.to_string()).or_default().insert(index, value);
        } else {
            object.insert(parameter_name.to_string(), value);
        }

        if value_end >= rest.len() {
            break;
        }
        rest = &rest[value_end + PARAMETER_CLOSE.len()..];
    }

    // If no <parameter name="..."> tags were found, try parsing child elements (new format)
    if !found_parameter_tags {
        rest = original_rest.trim();
        // Parse direct child elements as parameters
        while !rest.is_empty() {
            // Skip whitespace
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }

            // Check if this starts with '<'
            if !rest.starts_with('<') {
                break;
            }

            // Check if this is a closing tag - if so, we're done
            if rest.starts_with("</") {
                break;
            }

            // Extract the tag name
            rest = &rest[1..]; // Skip the '<'
            let tag_name_end = rest.find(['>', ' ', '\t', '\n']).unwrap_or(rest.len());
            let tag_name = &rest[..tag_name_end].trim();

            // Skip attributes if any and find the '>'
            let content_start = match rest.find('>') {
                Some(pos) => pos,
                None => break,
            };
            rest = &rest[content_start + 1..];

            // Find the matching closing tag
            let close_tag = format!("</{tag_name}>");
            let content_end = match rest.find(&close_tag) {
                Some(pos) => pos,
                None => break,
            };
            let content = rest[..content_end].trim();

            // Parse the value - special handling for "command" to preserve quotes
            let value = if *tag_name == "command" {
                // For command, normalize it to an array but don't strip quotes via parse_scalar_value
                if let Some(array) = normalize_command_string(content) {
                    Value::Array(array)
                } else {
                    Value::String(content.to_string())
                }
            } else {
                parse_scalar_value(content)
            };

            // Add to object or indexed_values
            if let Some((base, index)) = split_indexed_key(tag_name) {
                indexed_values.entry(base.to_string()).or_default().insert(index, value);
            } else {
                object.insert(tag_name.to_string(), value);
            }

            // Move past the closing tag
            rest = &rest[content_end + close_tag.len()..];
        }
    }

    for (base, entries) in indexed_values {
        let offset = if entries.contains_key(&0) {
            0usize
        } else {
            entries.keys().next().cloned().unwrap_or(0)
        };

        let mut ordered: Vec<Value> = Vec::new();
        for (index, value) in entries {
            let normalized = index.saturating_sub(offset);
            if normalized >= ordered.len() {
                ordered.resize(normalized + 1, Value::Null);
            }
            ordered[normalized] = value;
        }

        while matches!(ordered.last(), Some(Value::Null)) {
            ordered.pop();
        }

        object.insert(base, Value::Array(ordered));
    }

    if let Some(Value::String(command)) = object.get("command").cloned()
        && let Some(array) = normalize_command_string(&command)
    {
        object.insert("command".to_string(), Value::Array(array));
    }

    Some((name, Value::Object(object)))
}

/// Read a tag body up to its explicit `close` tag, so values may contain `<`
/// (`Vec<String>`, `cat < file`, HTML). The close tag only counts when it comes
/// before the next argument or the end of the call; otherwise the tag is
/// unclosed and the body ends at the next `<`, as before.
fn read_tag_text_until_close<'a>(input: &'a str, close: &str) -> (String, &'a str) {
    let Some(close_index) = input.find(close) else {
        return read_tag_text(input);
    };
    let boundary = [ARG_KEY_TAG, ARG_VALUE_TAG, TOOL_TAG_CLOSE]
        .iter()
        .filter_map(|tag| input.find(tag))
        .min()
        .unwrap_or(input.len());
    if close_index > boundary {
        return read_tag_text(input);
    }
    (input[..close_index].trim().to_string(), &input[close_index + close.len()..])
}

fn read_tag_text(input: &str) -> (String, &str) {
    let trimmed = input.trim_start();
    if trimmed.is_empty() {
        return (String::new(), "");
    }

    if let Some(idx) = trimmed.find('<') {
        let (value, rest) = trimmed.split_at(idx);
        (value.trim().to_string(), rest.trim_start_matches(['\n', '\r']))
    } else {
        (trimmed.trim().to_string(), "")
    }
}

/// Parse the `<function=NAME><parameter=KEY>VALUE</parameter>...` dialect.
///
/// Some models (e.g. certain checkpoints) emit tool calls in this alternative
/// XML-ish format instead of the standard `<tool_call>` or `<invoke name="">`
/// dialects. Without a parser for it, the call is silently dropped and the
/// task is never executed (checkpoint turn_856).
fn parse_function_equals_tool_call(text: &str) -> Option<(String, Value)> {
    const FUNCTION_TAG: &str = "<function=";
    const FUNCTION_CLOSE: &str = "</function>";
    const PARAMETER_TAG: &str = "<parameter=";
    const PARAMETER_CLOSE: &str = "</parameter>";

    let fn_start = text.find(FUNCTION_TAG)?;
    let after_tag = &text[fn_start + FUNCTION_TAG.len()..];

    // The function name runs from after `<function=` to the next `>` or
    // whitespace. Strip surrounding quotes if present.
    let name_end = after_tag.find(|c: char| c == '>' || c.is_whitespace())?;
    let raw_name = after_tag[..name_end].trim();
    let name = raw_name.trim_matches(|c| c == '"' || c == '\'').to_string();
    if name.is_empty() {
        return None;
    }

    // Skip to the `>` that closes the `<function=NAME>` tag.
    let after_name = &after_tag[name_end..];
    let body_start = after_name.find('>')?;
    let body = &after_name[body_start + 1..];

    // Find the closing `</function>` (or end of string as fallback).
    let body_end = body.find(FUNCTION_CLOSE).unwrap_or(body.len());
    let mut rest = body[..body_end].trim();

    let mut object = Map::new();
    let mut indexed_values: BTreeMap<String, BTreeMap<usize, Value>> = BTreeMap::new();

    while let Some(param_start) = rest.find(PARAMETER_TAG) {
        rest = &rest[param_start + PARAMETER_TAG.len()..];

        // The parameter key runs from after `<parameter=` to the next `>`.
        let key_end = rest.find('>')?;
        let raw_key = rest[..key_end].trim();
        let key = raw_key.trim_matches(|c| c == '"' || c == '\'');
        if key.is_empty() {
            // Skip to after '>' and continue
            rest = &rest[key_end + 1..];
            continue;
        }

        rest = &rest[key_end + 1..];

        // The value runs to the next `</parameter>` (or end of string).
        let value_end = rest.find(PARAMETER_CLOSE).unwrap_or(rest.len());
        let raw_value = rest[..value_end].trim();
        let value = parse_scalar_value(raw_value);

        if let Some((base, index)) = split_indexed_key(key) {
            indexed_values.entry(base.to_string()).or_default().insert(index, value);
        } else {
            object.insert(key.to_string(), value);
        }

        if value_end >= rest.len() {
            break;
        }
        rest = &rest[value_end + PARAMETER_CLOSE.len()..];
        rest = rest.trim_start();
    }

    finalize_indexed_and_command(&mut object, indexed_values);

    Some((name, Value::Object(object)))
}

/// Shared post-processing: normalize indexed-array parameters and the
/// `command` field into the canonical shape expected by downstream tool
/// execution. Extracted from `parse_standard_tagged_tool_call` and
/// `parse_minimax_tool_call` to avoid duplication.
fn finalize_indexed_and_command(
    object: &mut Map<String, Value>,
    indexed_values: BTreeMap<String, BTreeMap<usize, Value>>,
) {
    for (base, entries) in indexed_values {
        let offset = if entries.contains_key(&0) {
            0usize
        } else {
            entries.keys().next().cloned().unwrap_or(0)
        };

        let mut ordered: Vec<Value> = Vec::new();
        for (index, value) in entries {
            let normalized = index.saturating_sub(offset);
            if normalized >= ordered.len() {
                ordered.resize(normalized + 1, Value::Null);
            }
            ordered[normalized] = value;
        }

        while matches!(ordered.last(), Some(Value::Null)) {
            ordered.pop();
        }

        object.insert(base, Value::Array(ordered));
    }

    if let Some(Value::String(command)) = object.get("command").cloned()
        && let Some(array) = normalize_command_string(&command)
    {
        object.insert("command".to_string(), Value::Array(array));
    }
}

/// Collects XML-style tagged tool-call regions for stripping.
pub(super) fn collect_tagged_regions(text: &str, regions: &mut Vec<(usize, usize)>) {
    collect_enclosed_regions(text, "<tool_call>", "</tool_call>", regions);
    collect_enclosed_regions(text, "<invoke name=\"", "</invoke>", regions);
    collect_enclosed_regions(text, TOOLS_CALL_TAG, TOOLS_CALL_CLOSE, regions);
    // <function=...> blocks may use either </function> or </function=NAME>
    // as the close tag. Match the </function prefix and extend to the next >.
    collect_function_equals_regions(text, regions);
}

/// Collect regions for the `<function=NAME>` dialect. The close tag can be
/// either `</function>` (standard) or `</function=NAME>` (parameterised),
/// so we match the `</function` prefix and extend to the next `>`.
fn collect_function_equals_regions(text: &str, regions: &mut Vec<(usize, usize)>) {
    const FUNCTION_OPEN: &str = "<function=";
    const FUNCTION_CLOSE_PREFIX: &str = "</function";

    let mut search_start = 0usize;
    while let Some(relative_start) = text[search_start..].find(FUNCTION_OPEN) {
        let start = search_start + relative_start;
        let content_start = start + FUNCTION_OPEN.len();
        // Find the close tag prefix, then extend to the next > after it.
        let end = text[content_start..]
            .find(FUNCTION_CLOSE_PREFIX)
            .map(|idx| {
                let prefix_end = content_start + idx + FUNCTION_CLOSE_PREFIX.len();
                text[prefix_end..]
                    .find(char::from(62))
                    .map(|gt_idx| prefix_end + gt_idx + 1)
                    .unwrap_or(text.len())
            })
            .unwrap_or(text.len());
        if start < end && end <= text.len() {
            regions.push((start, end));
        }
        search_start = end.max(content_start);
    }
}

/// Parser for XML-style tagged tool calls.
pub(crate) struct TaggedToolParser;

impl TextualToolParser for TaggedToolParser {
    fn name(&self) -> &'static str {
        "tagged"
    }

    fn try_parse(&self, text: &str) -> ParseResult {
        match parse_tagged_tool_call(text) {
            Some((name, args)) => ParseResult::Success(ParsedToolCall { name, args }),
            None => {
                tracing::debug!(
                    parser = "tagged",
                    reason = "no matching <tool_call> or <invoke> pattern",
                    "Rejected textual tool call"
                );
                ParseResult::Reject("no matching <tool_call> or <invoke> pattern")
            }
        }
    }

    fn find_consumed_spans(&self, text: &str) -> Vec<(usize, usize)> {
        let mut regions = Vec::new();
        collect_tagged_regions(text, &mut regions);
        regions
    }
}
