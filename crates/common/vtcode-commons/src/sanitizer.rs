//! Secret sanitization utilities for redacting sensitive information.
//!
//! Provides regex-based secret redaction for:
//! - OpenAI API keys (`sk-...`)
//! - AWS Access Key IDs (`AKIA...`)
//! - Google API keys (`AIza...`, Gemini/Maps/Firebase)
//! - GitHub App installation tokens (`ghs_...`, including ~520-char stateless JWTs)
//! - Other GitHub token prefixes (`ghp_`/`gho_`/`ghu_`/`ghr_`/`github_pat_...`)
//! - Bearer tokens (`Bearer ...`)
//! - Generic secret assignments (`api_key=...`, `password:...`, etc.)
//!
//! Use this module to sanitize text before logging, displaying in UI,
//! or storing in session archives.
//!
//! GitHub App installation tokens are treated as opaque strings per
//! <https://github.blog/changelog/2026-05-15-github-app-installation-tokens-per-request-override-header/>
//! and <https://github.blog/changelog/2026-10-02-stateless-github-app-installation-tokens-rolled-out>:
//! `ghs_`-prefixed JWTs (~520 chars, two dots) must not be subject to length
//! assumptions and must be redacted even without a `Bearer` prefix.

mod streaming;

use streaming::STREAMING_REDACTION_CARRY_BYTES;
pub use streaming::StreamingSecretRedactor;

use crate::ansi::strip_ansi_codes;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// Replacement text for a redacted secret. Patch tooling rejects bare
/// occurrences of this marker in added lines, so a marker copied from
/// redacted output can never be written to disk as if it were source.
pub const REDACTED_SECRET_MARKER: &str = "[REDACTED_SECRET]";

/// OpenAI API key pattern: sk- followed by alphanumeric characters
static OPENAI_KEY_REGEX: LazyLock<Regex> = LazyLock::new(|| compile_regex(r"sk-[A-Za-z0-9_-]{16,}"));

/// AWS Access Key ID pattern: AKIA followed by 16 alphanumeric characters
static AWS_ACCESS_KEY_ID_REGEX: LazyLock<Regex> = LazyLock::new(|| compile_regex(r"\bAKIA[0-9A-Z]{16}\b"));

/// Google API key pattern (Gemini, Maps, Firebase): `AIza` + 35 URL-safe chars.
static GOOGLE_API_KEY_REGEX: LazyLock<Regex> = LazyLock::new(|| compile_regex(r"\bAIza[0-9A-Za-z_-]{35}"));

/// GitHub App installation token pattern (recommended by GitHub):
/// `ghs_[A-Za-z0-9\.\-_]{36,}` matches both legacy opaque tokens (~40 chars)
/// and stateless JWT-format tokens (~520 chars, two dots).
static GITHUB_APP_TOKEN_REGEX: LazyLock<Regex> = LazyLock::new(|| compile_regex(r"ghs_[A-Za-z0-9.\-_]{36,}"));

/// Remaining GitHub token family: personal (`ghp_`), OAuth (`gho_`),
/// user-to-server (`ghu_`), and refresh (`ghr_`) tokens share the classic
/// 36+ char suffix shape; fine-grained PATs use the distinctive
/// `github_pat_` prefix with a 22+ char suffix. Same opaque-string
/// treatment as `ghs_`: redact on prefix alone, without length oracles.
static GITHUB_TOKEN_REGEX: LazyLock<Regex> =
    LazyLock::new(|| compile_regex(r"(?:gh[pour]_[A-Za-z0-9.\-_]{36,}|github_pat_[A-Za-z0-9.\-_]{22,})"));

/// Bearer token pattern: "Bearer " followed by token characters
static BEARER_TOKEN_REGEX: LazyLock<Regex> = LazyLock::new(|| compile_regex(r"(?i)\bBearer\s+[A-Za-z0-9.\-_]{16,}\b"));

/// Generic secret assignment pattern: key=value or key: value format
/// Matches common secret key names like api_key, token, secret, password.
/// Group 4 captures the value so [`redact_secrets`] can spare code-shaped
/// values (see [`is_code_expression_value`]); quoted values always redact.
static SECRET_ASSIGNMENT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    compile_regex(
        r#"(?i)\b((?:[a-z0-9][a-z0-9_-]*?)?(?:api[\-_]?key|access[\-_]?key|client[\-_]?secret|credential|private[\-_]?key|token|secret|password|auth)[a-z0-9_-]*)\b(\s*[:=]\s*)(["']?)([^\s"']{8,})"#,
    )
});

/// Strip one `Ident` (`[A-Za-z_][A-Za-z0-9_]*`) prefix, returning the rest.
fn strip_ident_prefix(rest: &str) -> Option<&str> {
    let first = rest.chars().next()?;
    if !(first == '_' || first.is_ascii_alphabetic()) {
        return None;
    }
    rest.strip_prefix(first)
        .map(|tail| tail.trim_start_matches(|c: char| c == '_' || c.is_ascii_alphanumeric()))
}

/// Skip one balanced `<...>` group (turbofish / generic args), returning the
/// rest. Returns `None` when the angles never balance (unbalanced input fails
/// closed). Depth counting handles nesting (`Vec<HashMap<String, u8>>`).
fn strip_balanced_angles(rest: &str) -> Option<&str> {
    let mut depth = 0u32;
    for (byte_index, c) in rest.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return rest.get(byte_index + 1..);
                }
            }
            _ => {}
        }
    }
    None
}

/// Strip one path segment — `Ident` plus optional balanced generic args
/// (`Vec<u8>`, `f<T>`) — returning the rest.
fn strip_path_segment(rest: &str) -> Option<&str> {
    strip_path_segment_with_generics(rest).map(|(rest, _had_generics)| rest)
}

/// [`strip_path_segment`] that also reports whether the segment carried
/// balanced generic args (`Option<u64>` vs a bare ident).
fn strip_path_segment_with_generics(rest: &str) -> Option<(&str, bool)> {
    let rest = strip_ident_prefix(rest)?.trim_start();
    if rest.starts_with('<') {
        return strip_balanced_angles(rest).map(|rest| (rest.trim_start(), true));
    }
    Some((rest, false))
}

/// Whether a dotted value positively validates as a JWT/JWE: the first
/// dot-segment base64url-decodes (standard alphabet accepted too, fail
/// closed) to a JSON object carrying an `alg` string, per RFC 7519/7516.
/// Truncated prefixes (`eyJhbGciOi...`.`eyJzdWIiOi...`) validate the same
/// way, so chunked secrets still redact. Anything undecodable, non-JSON,
/// or missing `alg` is not a JWT.
fn looks_like_jwt(value: &str) -> bool {
    use base64::Engine as _;
    let Some(first) = value.split('.').next().filter(|segment| !segment.is_empty()) else {
        return false;
    };
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(first)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(first));
    let Ok(bytes) = bytes else {
        return false;
    };
    let Ok(json) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    json.get("alg").and_then(Value::as_str).is_some()
}

/// Whether an unquoted assignment value is a code expression rather than an
/// opaque credential: `[&*]* Segment ((:: | .) Segment | ::<Args> Segment?)*`
/// (`!`? `(`/`[` | bare-path tail), where `Segment` is `Ident` plus optional
/// balanced `<...>` generic args.
///
/// A trailing call/macro/index operation proves code outright. A bare
/// multi-segment path (`config.auth_token,`, `Option::None`) with only
/// struct/statement punctuation (one trailing `,`/`;`, then `?`* for the
/// try-operator) also proves code — except dotted paths must positively fail
/// JWT validation first, since bare JWTs share the `Ident(.Ident)*` shape.
/// A single segment carrying balanced generic args (`Option<u64>,` in a
/// field declaration) likewise proves a type expression. Single-segment,
/// generic-free values without a call (`mysecretvalue`, `hunter2?,`) always
/// fail closed and still redact, as do quoted values.
///
/// Accepted recall trade-off: non-JWT dotted secrets (an unquoted dotted
/// lowercase passphrase like `correct.horse.battery`) now pass through.
/// Real dotted-secret formats keep their protection — JWT/JWE via the
/// positive check above, GitHub stateless tokens and Bearer tokens via the
/// earlier dedicated patterns — and quoted values always redact.
fn is_code_expression_value(value: &str) -> bool {
    let Some((mut rest, first_segment_had_generics)) =
        strip_path_segment_with_generics(value.trim_start_matches(['&', '*']))
    else {
        return false;
    };
    let mut had_join = false;
    loop {
        rest = rest.trim_start();
        if let Some(after_scopes) = rest.strip_prefix("::").map(str::trim_start) {
            // Optional turbofish: `::<Args>` carries generic args with no
            // ident, and the segment after it is optional (`parse::<u32>()`).
            let (after_scopes, had_turbofish) = if after_scopes.starts_with('<') {
                match strip_balanced_angles(after_scopes).map(str::trim_start) {
                    Some(after_args) => (after_args, true),
                    None => return false,
                }
            } else {
                (after_scopes, false)
            };
            match strip_path_segment(after_scopes) {
                Some(after_segment) => rest = after_segment,
                None if had_turbofish => rest = after_scopes,
                None => return false,
            }
            had_join = true;
        } else if let Some(after_dot) = rest.strip_prefix('.').map(str::trim_start) {
            let Some(after_segment) = strip_path_segment(after_dot) else {
                return false;
            };
            rest = after_segment;
            had_join = true;
        } else {
            break;
        }
    }
    let rest = rest.trim_start();
    let after_bang = rest.strip_prefix('!').map(str::trim_start).unwrap_or(rest);
    if after_bang.starts_with('(') || after_bang.starts_with('[') {
        return true;
    }
    // Bare tail: tolerate struct/statement punctuation and try-operators,
    // then require end of value. Anything else fails closed.
    let bare = rest.strip_suffix([',', ';']).unwrap_or(rest).trim_end_matches('?');
    if !had_join {
        // Single-segment generic type (`Option<u64>,`): the balanced `<...>`
        // proves a type expression even with nothing after it. Accepted
        // recall trade-off mirrors the dotted-path one below: an opaque
        // secret shaped exactly like `Ident<...>` now passes through.
        return first_segment_had_generics && bare.is_empty();
    }
    if !bare.is_empty() {
        return false;
    }
    // A `::` path cannot be a JWT; a dotted path must positively fail JWT
    // validation (fail closed: truncated/chunked JWT prefixes still redact).
    if !value.contains('.') {
        return true;
    }
    !looks_like_jwt(value)
}

/// Extend a captured assignment value across spaces inside balanced `<...>`.
///
/// The assignment regex captures `[^\s"']{8,}`, so `Option<HashMap<String,
/// u8>>` truncates at the inner space and the code-shape check sees
/// unbalanced angles for a value that is code. When the capture ends inside
/// an open `<`, peek ahead in the haystack (bounded to 512 chars) for the
/// balancing `>` and return the extended slice for the shape decision only;
/// sparing the match leaves the rest of the line untouched by the regex
/// anyway. Accepted recall trade-off mirrors [`is_code_expression_value`]:
/// an opaque value shaped exactly like a balanced generic type passes.
///
/// The peek stops at a token an earlier pass replaced. A generic that only
/// closes beyond a credential is not code, and the look-ahead runs on text
/// the earlier passes have shrunk: measured past a replaced token, its reach
/// would no longer be the 512 characters of input that
/// [`StreamingSecretRedactor`] holds back.
/// Characters the look-ahead that balances a generic type walks from a value.
/// [`StreamingSecretRedactor`] holds a value this long while its generic is open.
const GENERIC_LOOK_AHEAD_CHARS: usize = 512;

/// How the look-ahead that balances the `<...>` a value opens ends.
#[derive(Debug, PartialEq, Eq)]
enum GenericWalk {
    /// A `>` closed it, at this byte offset in the walked text.
    Closed(usize),
    /// Still open where the walked text ends.
    Open,
    /// Stopped first: a line break outside the generic, a replaced token, a
    /// stray `>`, or the end of the look-ahead.
    Stopped,
}

/// Walk from the start of a value as far as the generic it opens is balanced.
fn walk_generic(tail: &str) -> GenericWalk {
    let mut depth = 0i32;
    let mut remaining = GENERIC_LOOK_AHEAD_CHARS;
    for (index, character) in tail.char_indices() {
        if tail.get(index..).is_some_and(|rest| rest.starts_with(REDACTED_SECRET_MARKER)) {
            return GenericWalk::Stopped;
        }
        match character {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return GenericWalk::Closed(index + character.len_utf8());
                }
                if depth < 0 {
                    return GenericWalk::Stopped;
                }
            }
            '\n' if depth == 0 => return GenericWalk::Stopped,
            _ => {}
        }
        remaining -= 1;
        if remaining == 0 {
            return GenericWalk::Stopped;
        }
    }
    GenericWalk::Open
}

fn spaced_generic_value<'haystack>(
    haystack: &'haystack str,
    value: &regex::Match<'haystack>,
) -> Option<&'haystack str> {
    if !value.as_str().contains('<') {
        return None;
    }
    let tail = haystack.get(value.start()..)?;
    let GenericWalk::Closed(close_end) = walk_generic(tail) else {
        return None;
    };
    let mut end = close_end;
    for character in tail.get(close_end..)?.chars() {
        if matches!(character, ',' | ';' | '?') {
            end += character.len_utf8();
        } else {
            break;
        }
    }
    let extended = tail.get(..end)?;
    (extended.len() > value.as_str().len()).then_some(extended)
}

/// Maximum serialized size of a provider diagnostic after redaction.
pub const PROVIDER_DIAGNOSTIC_MAX_BYTES: usize = 8 * 1024;
const PROVIDER_DIAGNOSTIC_TRUNCATION_MARKER: &str = "… [diagnostic truncated]";

/// Replacement marker for control characters in terminal-bound text.
const TERMINAL_CONTROL_REPLACEMENT: char = '\u{FFFD}';

/// Bidi controls that reorder terminal output while occupying no visible space.
///
/// A crafted override (U+202E) in a displayed URI or domain can visually spoof a
/// trusted value, so these are neutralized like control characters. Joiners and
/// other format characters stay intact: legitimate names may contain emoji.
fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

fn is_neutralized_terminal_char(character: char) -> bool {
    character.is_control() || is_bidi_control(character)
}

/// Neutralize control and bidi-reordering characters and bound length for terminal display.
///
/// Server-originated strings (resource URIs, domains, names) must pass through
/// here before reaching terminal output: raw newlines split rows, BEL/CR/ESC
/// enable terminal mangling, bidi controls visually reorder text, and unbounded
/// values blow up layouts. Shell metacharacters (`$`, backticks) are inert in
/// terminal output and preserved.
pub fn sanitize_terminal_text(input: &str, max_chars: usize) -> String {
    if input.chars().all(|character| !is_neutralized_terminal_char(character)) {
        return crate::formatting::truncate_text(input, max_chars, "…");
    }
    let neutralized: String = input
        .chars()
        .map(|character| {
            if is_neutralized_terminal_char(character) {
                TERMINAL_CONTROL_REPLACEMENT
            } else {
                character
            }
        })
        .collect();
    crate::formatting::truncate_text(&neutralized, max_chars, "…")
}

/// Neutralize control and bidi-reordering characters in multi-line text for
/// terminal display, keeping line feeds and tabs.
///
/// For untrusted prose rendered as a block (an external agent's streamed
/// reply, tool output): unlike [`sanitize_terminal_text`] it keeps the layout
/// characters and does not truncate, so it can run on each streamed delta.
/// Carriage returns are neutralized because they let text overwrite a line.
pub fn sanitize_terminal_block(input: &str) -> String {
    input
        .chars()
        .map(|character| {
            if matches!(character, '\n' | '\t') || !is_neutralized_terminal_char(character) {
                character
            } else {
                TERMINAL_CONTROL_REPLACEMENT
            }
        })
        .collect()
}

/// Join disclosed entries with per-item sanitizing and a count-capped tail.
///
/// Each item is neutralized via [`sanitize_terminal_text`] with `max_item_chars`;
/// at most `max_items` are shown before the remainder folds into a count.
pub fn join_sanitized_truncated(items: &[String], max_items: usize, max_item_chars: usize) -> String {
    let sanitized: Vec<String> = items.iter().map(|item| sanitize_terminal_text(item, max_item_chars)).collect();
    if sanitized.len() <= max_items {
        return sanitized.join(", ");
    }
    let shown: Vec<&str> = sanitized.iter().take(max_items).map(String::as_str).collect();
    format!("{} … +{} more", shown.join(", "), sanitized.len() - max_items)
}

/// Redact secrets and sensitive keys from a string.
///
/// This is a best-effort operation using well-known regex patterns.
/// Redacted values are replaced with `[REDACTED_SECRET]`.
///
/// # Examples
///
/// ```
/// use vtcode_commons::sanitizer::redact_secrets;
///
/// let input = format!("Found key: {}", concat!("sk-", "test1234567890abcdef"));
/// let output = redact_secrets(input);
/// assert_eq!(output, "Found key: [REDACTED_SECRET]");
/// ```
pub fn redact_secrets(input: String) -> String {
    redact_assignments(&redact_tokens(input))
}

/// Replace every token shaped like a known credential. Runs before
/// [`redact_assignments`], which must see the tokens it replaced.
fn redact_tokens(input: String) -> String {
    let mut redacted: std::borrow::Cow<'_, str> = std::borrow::Cow::Borrowed(&input);
    let bearer_replacement = format!("Bearer {REDACTED_SECRET_MARKER}");
    let passes: [(&Regex, &str); 6] = [
        (&OPENAI_KEY_REGEX, REDACTED_SECRET_MARKER),
        (&AWS_ACCESS_KEY_ID_REGEX, REDACTED_SECRET_MARKER),
        (&GOOGLE_API_KEY_REGEX, REDACTED_SECRET_MARKER),
        (&GITHUB_APP_TOKEN_REGEX, REDACTED_SECRET_MARKER),
        (&GITHUB_TOKEN_REGEX, REDACTED_SECRET_MARKER),
        (&BEARER_TOKEN_REGEX, &bearer_replacement),
    ];
    for (pattern, replacement) in passes {
        if let std::borrow::Cow::Owned(next) = pattern.replace_all(&redacted, replacement) {
            redacted = std::borrow::Cow::Owned(next);
        }
    }
    // Nothing matched: hand the input back without copying it.
    match redacted {
        std::borrow::Cow::Owned(next) => next,
        std::borrow::Cow::Borrowed(_) => input,
    }
}

/// Replace the value of every secret assignment that is not a code expression.
fn redact_assignments(haystack: &str) -> String {
    let redacted = SECRET_ASSIGNMENT_REGEX.replace_all(haystack, |caps: &regex::Captures| {
        let spared = caps[3].is_empty()
            && (is_code_expression_value(&caps[4])
                || caps
                    .get(4)
                    .and_then(|value| spaced_generic_value(haystack, &value))
                    .is_some_and(is_code_expression_value));
        if spared {
            caps[0].to_string()
        } else {
            format!("{}{}{}{}", &caps[1], &caps[2], &caps[3], REDACTED_SECRET_MARKER)
        }
    });
    // `into_owned` clones only when no assignment matched; when one was
    // redacted it moves the owned string without an extra allocation.
    redacted.into_owned()
}

/// Redact secrets in every string of a JSON value, in place.
///
/// Recurses into arrays and objects; numbers, booleans, and nulls are left
/// untouched. Use this before persisting or transmitting tool arguments,
/// tool results, or other semi-structured payloads that may embed secrets.
pub fn redact_json_value(value: &mut Value) {
    match value {
        Value::String(text) => {
            let redacted = redact_secrets(std::mem::take(text));
            *text = redacted;
        }
        Value::Array(values) => {
            for value in values {
                redact_json_value(value);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                redact_json_value(value);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Clean every string of a JSON provider body in its decoded form.
///
/// JSON escaping hides control bytes from the text pass, and an escape sequence
/// inside a credential hides the credential from redaction. Returns whether any
/// string changed.
fn sanitize_json_strings(value: &mut Value) -> bool {
    match value {
        Value::String(text) => {
            let clean = redact_secrets(strip_ansi_codes(text).into_owned());
            let changed = clean != *text;
            *text = clean;
            changed
        }
        // `fold` rather than `any`: every string has to be visited.
        Value::Array(values) => values
            .iter_mut()
            .fold(false, |changed, value| sanitize_json_strings(value) | changed),
        Value::Object(values) => values
            .values_mut()
            .fold(false, |changed, value| sanitize_json_strings(value) | changed),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

/// Clean a provider body whose control bytes may still be JSON-escaped.
///
/// A body cut to a size limit does not parse, so its escaped sequences are
/// removed from the text instead.
fn sanitize_escaped_body(body: &str) -> String {
    if let Ok(mut value) = serde_json::from_str::<Value>(body) {
        return if sanitize_json_strings(&mut value) {
            value.to_string()
        } else {
            body.to_owned()
        };
    }
    let decoded = body
        .replace("\\u001b", "\u{1b}")
        .replace("\\u001B", "\u{1b}")
        .replace("\\u0007", "\u{7}");
    strip_ansi_codes(&decoded).into_owned()
}

/// Strip terminal escapes, redact secrets, and return a bounded, UTF-8-safe
/// provider diagnostic.
///
/// Escapes go first, because one inside a credential hides it from redaction.
/// A complete JSON body keeps its exact text unless one of its strings needed
/// cleaning.
///
/// The input is sampled with a carry window so a secret beginning near the
/// output boundary is still redacted before the final size limit is applied.
pub fn sanitize_provider_diagnostic(input: impl AsRef<[u8]>) -> String {
    let input = input.as_ref();
    let sample_len = input.len().min(PROVIDER_DIAGNOSTIC_MAX_BYTES + STREAMING_REDACTION_CARRY_BYTES);
    let sample = String::from_utf8_lossy(input.get(..sample_len).unwrap_or(input));
    let plain = strip_ansi_codes(&sample);
    let redacted = redact_secrets(sanitize_escaped_body(&plain));
    if redacted.len() <= PROVIDER_DIAGNOSTIC_MAX_BYTES {
        return redacted;
    }

    let content_limit = PROVIDER_DIAGNOSTIC_MAX_BYTES.saturating_sub(PROVIDER_DIAGNOSTIC_TRUNCATION_MARKER.len());
    let end = redacted.floor_char_boundary(content_limit);
    format!("{}{}", redacted.get(..end).unwrap_or(&redacted), PROVIDER_DIAGNOSTIC_TRUNCATION_MARKER)
}

#[allow(
    clippy::panic,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
fn compile_regex(pattern: &str) -> Regex {
    match Regex::new(pattern) {
        Ok(regex) => regex,
        // Panic is acceptable thanks to the `load_regex` test
        Err(err) => panic!("invalid regex pattern `{pattern}`: {err}"),
    }
}

#[cfg(test)]
mod tests;
