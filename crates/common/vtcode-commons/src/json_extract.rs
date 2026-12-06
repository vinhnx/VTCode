//! Extraction of balanced JSON blocks embedded in free-form text.
//!
//! LLM responses and tool output frequently wrap a JSON payload in prose or
//! code fences. [`first_json_block`] returns the first balanced `{...}` or
//! `[...]` block, honoring string literals and rejecting mismatched nesting,
//! so callers can hand the slice to `serde_json`. [`parse_loose_scalar`] is the
//! shared fallback for argument values that are not valid JSON.

use serde_json::{Number, Value};

/// Return the first balanced JSON object or array embedded in `text`.
///
/// String-aware: braces and brackets inside JSON string literals are ignored.
/// Nesting is validated with a stack, so mismatched delimiters such as
/// `{...]` yield `None` instead of a truncated slice.
#[must_use]
pub fn first_json_block(text: &str) -> Option<&str> {
    let (start, opening) = text.char_indices().find(|(_, ch)| matches!(ch, '{' | '['))?;
    let mut stack = vec![opening];
    let mut in_string = false;
    let mut escaped = false;

    for (offset, ch) in text.get(start + opening.len_utf8()..)?.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        match ch {
            '"' => in_string = true,
            '{' | '[' => stack.push(ch),
            '}' => {
                if stack.pop() != Some('{') {
                    return None;
                }
                if stack.is_empty() {
                    let end = start + opening.len_utf8() + offset + ch.len_utf8();
                    return text.get(start..end);
                }
            }
            ']' => {
                if stack.pop() != Some('[') {
                    return None;
                }
                if stack.is_empty() {
                    let end = start + opening.len_utf8() + offset + ch.len_utf8();
                    return text.get(start..end);
                }
            }
            _ => {}
        }
    }

    None
}

/// Interpret a non-JSON argument value from model-written tool-call text.
///
/// Callers try strict JSON first and use this only as the fallback. A value
/// wrapped in one matching pair of quotes is a string with the quotes removed
/// and no further coercion, so `"007"` stays text. Unquoted `true`, `false`,
/// `null`, and numbers become JSON scalars; anything else is kept verbatim as
/// a string. Quotes are only removed as a matched pair: a lopsided strip would
/// turn `echo "a" && echo "b"` into `echo "a" && echo "b`.
#[must_use]
pub fn parse_loose_scalar(raw: &str) -> Value {
    let trimmed = raw.trim().trim_end_matches([',', ';']).trim();
    if let Some(inner) = strip_matching_quotes(trimmed) {
        return Value::String(inner.to_string());
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        "null" => return Value::Null,
        _ => {}
    }
    if let Ok(int) = trimmed.parse::<i64>() {
        return Value::Number(Number::from(int));
    }
    if let Ok(float) = trimmed.parse::<f64>()
        && let Some(number) = Number::from_f64(float)
    {
        return Value::Number(number);
    }
    Value::String(trimmed.to_string())
}

fn strip_matching_quotes(value: &str) -> Option<&str> {
    ['"', '\'']
        .into_iter()
        .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote))
}

#[cfg(test)]
mod tests {
    use super::first_json_block;

    #[test]
    fn finds_object_after_prose_and_fences() {
        let text = "Here you go:\n```json\n{\"a\": 1}\n```";
        assert_eq!(first_json_block(text), Some("{\"a\": 1}"));
    }

    #[test]
    fn finds_array_block() {
        assert_eq!(first_json_block("prefix [1, 2, 3] suffix"), Some("[1, 2, 3]"));
    }

    #[test]
    fn ignores_braces_inside_strings() {
        assert_eq!(first_json_block(r#"{"a": "not } here"}"#), Some(r#"{"a": "not } here"}"#));
    }

    #[test]
    fn handles_mixed_nesting() {
        assert_eq!(first_json_block(r#"x {"a": [1, {"b": 2}]} y"#), Some(r#"{"a": [1, {"b": 2}]}"#));
    }

    #[test]
    fn rejects_mismatched_delimiters() {
        assert_eq!(first_json_block("{\"a\": 1]"), None);
        assert_eq!(first_json_block("[1, 2}"), None);
    }

    #[test]
    fn returns_none_for_unterminated_or_missing_json() {
        assert_eq!(first_json_block("no json here"), None);
        assert_eq!(first_json_block("{\"a\": 1"), None);
        assert_eq!(first_json_block(""), None);
    }

    #[test]
    fn loose_scalar_strips_only_a_matched_quote_pair() {
        use super::parse_loose_scalar;
        use serde_json::json;

        assert_eq!(parse_loose_scalar(r#"echo "a" && echo "b""#), json!(r#"echo "a" && echo "b""#));
        assert_eq!(parse_loose_scalar("'x'"), json!("x"));
        assert_eq!(parse_loose_scalar(r#""007""#), json!("007"));
        assert_eq!(parse_loose_scalar("'true'"), json!("true"));
        assert_eq!(parse_loose_scalar("\""), json!("\""), "a lone quote is not a pair");
        assert_eq!(parse_loose_scalar("'mixed\""), json!("'mixed\""));
    }

    #[test]
    fn loose_scalar_coerces_only_unquoted_literals() {
        use super::parse_loose_scalar;
        use serde_json::json;

        assert_eq!(parse_loose_scalar("007"), json!(7));
        assert_eq!(parse_loose_scalar(" 42, "), json!(42));
        assert_eq!(parse_loose_scalar("1.5"), json!(1.5));
        assert_eq!(parse_loose_scalar("TRUE"), json!(true));
        assert_eq!(parse_loose_scalar("null;"), json!(null));
        assert_eq!(parse_loose_scalar("ls -la"), json!("ls -la"));
        assert_eq!(parse_loose_scalar(""), json!(""));
    }
}
