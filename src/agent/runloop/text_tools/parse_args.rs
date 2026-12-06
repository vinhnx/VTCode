use serde_json::{Map, Value};
use shell_words::split as shell_split;

/// Shared delimiter matcher for all parsers.
/// Returns the index of the matching close delimiter in `text`.
/// `start` is the index of the open delimiter.
/// Tracks both the specific delimiter pair AND total nesting depth across all delimiter types
/// to detect excessively deep mixed nesting.
pub(super) fn find_matching_delimiter(
    text: &str,
    start: usize,
    open: char,
    close: char,
    max_depth: usize,
) -> Option<usize> {
    let mut target_depth = 0usize;
    let mut total_depth = 0usize;
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    let mut previous: Option<char> = None;

    for (relative, ch) in text[start..].char_indices() {
        let preceding = previous.replace(ch);
        if let Some(delimiter) = in_string {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == delimiter {
                in_string = None;
            }
            continue;
        }

        if opens_string(ch, preceding) {
            in_string = Some(ch);
            continue;
        }

        // Track all opening delimiters for total depth
        if matches!(ch, '(' | '{' | '[') {
            total_depth += 1;
            if total_depth > max_depth {
                tracing::warn!(
                    total_nesting_depth = total_depth,
                    max_nesting_depth = max_depth,
                    open = %open,
                    close = %close,
                    "Rejected delimiter matching due to excessive mixed nesting"
                );
                return None;
            }
            if ch == open {
                target_depth += 1;
            }
        } else if matches!(ch, ')' | '}' | ']') {
            total_depth = total_depth.saturating_sub(1);
            if ch == close {
                if target_depth == 0 {
                    tracing::debug!(
                        close = %close,
                        "Rejected delimiter matching due to unmatched closing delimiter"
                    );
                    return None;
                }
                target_depth -= 1;
                if target_depth == 0 {
                    return Some(start + relative);
                }
            }
        }
    }

    None
}

pub(super) fn parse_textual_arguments(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some(Value::Object(Map::new()));
    }

    if let Some(val) = try_parse_json_value(trimmed) {
        return Some(val);
    }

    parse_key_value_arguments(trimmed)
}

pub(super) fn try_parse_json_value(input: &str) -> Option<Value> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Some(Value::Object(Map::new()));
    }

    // Try standard JSON parsing first
    if let Ok(val) = serde_json::from_str(trimmed) {
        return Some(val);
    }

    // If input contains single quotes and no double quotes inside strings,
    // attempt single-quoted JSON parsing (minimal tokenizer)
    if trimmed.contains('\'') && !has_double_quotes_in_strings(trimmed) {
        let normalized = convert_single_quoted_json(trimmed);
        if let Ok(val) = serde_json::from_str(&normalized) {
            return Some(val);
        }
    }

    None
}

fn has_double_quotes_in_strings(input: &str) -> bool {
    let mut in_single = false;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '\'' {
            in_single.toggle();
        } else if ch == '"' && in_single {
            return true;
        }
    }
    false
}

fn convert_single_quoted_json(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut in_single = false;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            result.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            result.push(ch);
            escaped = true;
            continue;
        }
        if ch == '\'' {
            result.push('"');
            in_single.toggle();
        } else {
            result.push(ch);
        }
    }
    result
}

pub(super) fn parse_key_value_arguments(input: &str) -> Option<Value> {
    let mut map = Map::new();

    // Use quote-aware splitting instead of naive split(',') to handle values like "a,b"
    for segment in split_function_arguments(input) {
        let pair = segment.trim().trim_end_matches(';').trim();
        if pair.is_empty() {
            continue;
        }

        let (key_raw, value_raw) = pair.split_once('=').or_else(|| pair.split_once(':'))?;

        let key = key_raw.trim().trim_matches('"').trim_matches('\'').to_string();

        let value = parse_scalar_value(value_raw.trim());
        map.insert(key, value);
    }

    if map.is_empty() {
        return None;
    }

    if let Some(Value::String(command)) = map.get("command").cloned()
        && let Some(array) = normalize_command_string(&command)
    {
        map.insert("command".to_string(), Value::Array(array));
    }

    Some(Value::Object(map))
}

pub(super) fn normalize_command_string(command: &str) -> Option<Vec<Value>> {
    if command.trim().is_empty() {
        return None;
    }

    if let Ok(parts) = shell_split(command)
        && !parts.is_empty()
    {
        return Some(parts.into_iter().map(Value::String).collect());
    }

    let fallback: Vec<Value> = command
        .split_whitespace()
        .filter(|segment| !segment.is_empty())
        .map(|segment| Value::String(segment.to_string()))
        .collect();
    if fallback.is_empty() { None } else { Some(fallback) }
}

pub(super) fn parse_scalar_value(input: &str) -> Value {
    try_parse_json_value(input).unwrap_or_else(|| vtcode_commons::json_extract::parse_loose_scalar(input))
}

/// Split a struct-style body (`key: value` entries) on top-level commas and
/// line breaks.
pub(super) fn split_top_level_entries(body: &str) -> Vec<String> {
    split_top_level(body, true)
}

/// Split a call-style argument list on top-level commas.
pub(super) fn split_function_arguments(body: &str) -> Vec<String> {
    split_top_level(body, false)
}

/// Whether `ch` starts a quoted string. A `'` right after a letter or digit is
/// an apostrophe in unquoted text (`don't`), not a string opener; treating it
/// as one would swallow the rest of the body.
fn opens_string(ch: char, preceding: Option<char>) -> bool {
    match ch {
        '"' => true,
        '\'' => !preceding.is_some_and(char::is_alphanumeric),
        _ => false,
    }
}

/// Split `body` on separators outside quoted strings and nested
/// `()`/`{}`/`[]`, so `command: "echo a, b"` stays one entry. Backslash
/// escapes are honored inside strings only. Each entry is trimmed and
/// loses one trailing `,`/`;` run.
fn split_top_level(body: &str, newline_separates: bool) -> Vec<String> {
    fn push_entry(entries: &mut Vec<String>, current: &mut String) {
        let trimmed = current.trim().trim_end_matches([',', ';']).trim();
        if !trimmed.is_empty() {
            entries.push(trimmed.to_string());
        }
        current.clear();
    }

    let mut entries = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut string_delim: Option<char> = None;
    let mut chars = body.chars();

    while let Some(ch) = chars.next() {
        match ch {
            // Escapes only matter inside strings; outside, a trailing `\` (as in
            // `path: C:\tmp\`) must not swallow the following separator.
            '\\' if string_delim.is_some() => {
                current.push(ch);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            '"' | '\'' => {
                let preceding = current.chars().next_back();
                current.push(ch);
                match string_delim {
                    Some(delim) if delim == ch => string_delim = None,
                    Some(_) => {}
                    None if opens_string(ch, preceding) => string_delim = Some(ch),
                    None => {}
                }
            }
            '(' | '{' | '[' if string_delim.is_none() => {
                depth += 1;
                current.push(ch);
            }
            ')' | '}' | ']' if string_delim.is_none() => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ',' if string_delim.is_none() && depth == 0 => push_entry(&mut entries, &mut current),
            '\n' | '\r' if newline_separates && string_delim.is_none() && depth == 0 => {
                push_entry(&mut entries, &mut current);
            }
            _ => current.push(ch),
        }
    }

    push_entry(&mut entries, &mut current);
    entries
}

pub(super) fn split_indexed_key(key: &str) -> Option<(&str, usize)> {
    let (base, index_str) = key.rsplit_once('.')?;
    let index = index_str.parse().ok()?;
    Some((base, index))
}
