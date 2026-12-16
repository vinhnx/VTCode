//! Generic utility functions

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

/// Get current Unix timestamp in seconds
#[inline]
pub fn current_timestamp() -> u64 {
    current_timestamp_result().unwrap_or(0)
}

/// Get current Unix timestamp in seconds as a fallible operation.
#[inline]
fn current_timestamp_result() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("System clock is before UNIX_EPOCH while generating timestamp")?
        .as_secs())
}

/// Calculate the SHA256 hash of `content` and return it as a 64-character
/// lowercase hex string (the standard hex encoding of the 32-byte digest).
///
/// Use this helper whenever a caller needs a stable, ASCII-safe fingerprint
/// of arbitrary bytes - for example, hashing file contents for change
/// detection, config fingerprints, or cache keys.
pub fn calculate_sha256(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    let digest = hasher.finalize();
    let mut output = String::with_capacity(digest.len() * 2);

    for byte in digest {
        output.push(nibble_to_hex(byte >> 4));
        output.push(nibble_to_hex(byte & 0x0f));
    }

    output
}

/// Map a 4-bit value to its lowercase hexadecimal digit.
///
/// Both call sites pass either `byte >> 4` or `byte & 0x0f`, so `nibble` is
/// structurally confined to `0..=15`. The lookup itself is total: the mask
/// keeps the index in bounds, while the `debug_assert!` keeps a violated
/// contract loud (vtcode's release profile keeps debug assertions enabled).
fn nibble_to_hex(nibble: u8) -> char {
    debug_assert!(nibble <= 0x0f, "hex nibble outside 0..=15: {nibble}");
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    char::from(DIGITS.get(usize::from(nibble & 0x0f)).copied().unwrap_or(b'?'))
}

/// Extract a string value from a simple TOML key assignment within the
/// `[package]` section. Only the lines between the `[package]` header and the
/// next table header are searched, so `version = "..."` under a later
/// `[dependencies.x]` or `[workspace.package]` table is never picked up.
/// Only single-line assignments match, mirroring valid TOML basic strings.
pub fn extract_toml_str(content: &str, key: &str) -> Option<String> {
    // Example target: name = "vtcode". Only lines inside `[package]` count
    // when the header exists; without one, the whole content is searched.
    let header = content.lines().position(|line| line.trim() == "[package]");
    let stop_at_header = header.is_some();
    for line in content.lines().skip(header.map_or(0, |index| index + 1)) {
        if stop_at_header && line.trim_start().starts_with('[') {
            break;
        }
        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        if lhs.trim() != key {
            continue;
        }
        // The anchored pattern this replaces required a non-empty quoted
        // value with nothing but whitespace after the closing quote.
        let value = rhs.trim();
        let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
            continue;
        };
        if inner.is_empty() || inner.contains('"') {
            continue;
        }
        return Some(inner.to_string());
    }
    None
}

/// Get the first meaningful section of the README/markdown as an excerpt
pub fn extract_readme_excerpt(md: &str, max_len: usize) -> String {
    // Take from start until we pass the first major sections or hit max_len
    let mut excerpt = String::with_capacity(max_len.min(md.len()));
    for line in md.lines() {
        // Stop if we reach a deep section far into the doc
        if excerpt.len() > max_len {
            break;
        }
        excerpt.push_str(line);
        excerpt.push('\n');
        // Prefer stopping after an initial overview section
        if line.trim().starts_with("## ") && excerpt.len() > (max_len / 2) {
            break;
        }
    }
    crate::formatting::truncate_byte_budget(&excerpt, max_len, "...\n")
}

/// Whether the environment variable `var_name` is set to an affirmative flag.
///
/// Accepts `1`, `true`, `yes`, `on`, or `debug` (case-insensitive, surrounding
/// whitespace ignored). This is the canonical env-flag parser; do not fork the
/// accepted-value set per crate.
///
/// ```
/// # use vtcode_commons::utils::env_flag_enabled;
/// // Unset variables are disabled.
/// assert!(!env_flag_enabled("VTCODE_ENV_FLAG_DOCTEST_DEFINITELY_UNSET"));
/// ```
#[must_use]
pub fn env_flag_enabled(var_name: &str) -> bool {
    env_flag_value_enabled(std::env::var(var_name).ok().as_deref())
}

/// Whether an already-read environment value is an affirmative flag.
///
/// This is the same accepted-value set as [`env_flag_enabled`], applied to a
/// value the caller has already read. Callers that snapshot the environment
/// (see `vtcode_commons::terminal_capabilities::TerminalEnv`) reuse one
/// canonical rule instead of forking the value set.
///
/// ```
/// # use vtcode_commons::utils::env_flag_value_enabled;
/// assert!(env_flag_value_enabled(Some("1")));
/// assert!(!env_flag_value_enabled(Some("0")));
/// assert!(!env_flag_value_enabled(None));
/// ```
#[must_use]
pub fn env_flag_value_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on" | "debug")
    })
}

/// Parse a boolean env-var value, returning `None` when unrecognized.
///
/// Accepted truthy values: `1`, `true`, `yes`, `on`. Accepted falsy values:
/// `0`, `false`, `no`, `off`. Matching is case-insensitive after trimming
/// whitespace. This is the canonical tri-state parser; do not fork the
/// accepted-value set per crate.
#[must_use]
pub fn parse_bool_env_value(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Read the environment variable `name` as a boolean, returning `default`
/// when it is unset or unrecognized.
///
/// ```
/// # use vtcode_commons::utils::parse_env_bool;
/// // Unset variables fall back to the caller-supplied default.
/// assert!(!parse_env_bool("VTCODE_ENV_BOOL_DOCTEST_DEFINITELY_UNSET", false));
/// assert!(parse_env_bool("VTCODE_ENV_BOOL_DOCTEST_DEFINITELY_UNSET", true));
/// ```
#[must_use]
pub fn parse_env_bool(name: &str, default: bool) -> bool {
    std::env::var(name)
        .ok()
        .and_then(|value| parse_bool_env_value(&value))
        .unwrap_or(default)
}

/// Safe text replacement with validation
pub fn safe_replace_text(content: &str, old_str: &str, new_str: &str) -> Result<String> {
    if old_str.is_empty() {
        return Err(anyhow::anyhow!("old_string cannot be empty"));
    }

    if !content.contains(old_str) {
        return Err(anyhow::anyhow!("Text '{old_str}' not found in content"));
    }

    Ok(content.replace(old_str, new_str))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_lookup_stays_inside_the_package_table() {
        let manifest = r#"
[package]
name = "vtcode"
version.workspace = true
description = "agent"

[dependencies.serde]
version = "1.0.0"

[workspace.package]
version = "9.9.9"
"#;
        assert_eq!(extract_toml_str(manifest, "name").as_deref(), Some("vtcode"));
        assert_eq!(extract_toml_str(manifest, "description").as_deref(), Some("agent"));
        assert_eq!(extract_toml_str(manifest, "version"), None, "later tables must not leak in");

        let plain = "[package]\nname = \"x\"\nversion = \"0.1.0\"\n";
        assert_eq!(extract_toml_str(plain, "version").as_deref(), Some("0.1.0"));
        assert_eq!(extract_toml_str("name = \"loose\"", "name").as_deref(), Some("loose"));

        // Keys match literally (regex metacharacters carry no meaning), and
        // empty values or trailing comments never matched the anchored
        // quoted pattern, so they still do not match.
        assert_eq!(extract_toml_str("a.b = \"v1\"", "a.b").as_deref(), Some("v1"));
        assert_eq!(extract_toml_str("aXb = \"v1\"", "a.b"), None);
        assert_eq!(extract_toml_str("name = \"\"", "name"), None);
        assert_eq!(extract_toml_str("name = \"x\" # note", "name"), None);
        assert_eq!(extract_toml_str("names = \"x\"\nname = \"y\"", "name").as_deref(), Some("y"));
    }

    #[test]
    fn nibble_to_hex_covers_the_full_four_bit_domain() {
        let mapped: String = (0u8..=15).map(nibble_to_hex).collect();
        assert_eq!(mapped, "0123456789abcdef");

        // Independent oracle: a hardened SHA-256 vector exercises both digit
        // halves (high nibble `>> 4`, low nibble `& 0x0f`) across many bytes.
        assert_eq!(calculate_sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    #[should_panic(expected = "hex nibble outside 0..=15")]
    fn nibble_to_hex_fails_loud_when_its_contract_is_violated() {
        let _ = nibble_to_hex(16);
    }

    #[test]
    fn readme_excerpt_does_not_split_utf8() {
        let markdown = "你".repeat(700);

        assert_eq!(extract_readme_excerpt(&markdown, 1201), format!("{}...\n", "你".repeat(400)));
    }

    #[test]
    fn parse_bool_env_value_accepts_canonical_sets() {
        for truthy in ["1", "true", "YES", " On ", "on"] {
            assert_eq!(parse_bool_env_value(truthy), Some(true), "{truthy}");
        }
        for falsy in ["0", "false", "NO", " Off ", "off"] {
            assert_eq!(parse_bool_env_value(falsy), Some(false), "{falsy}");
        }
        for unrecognized in ["", "debug", "2", "maybe"] {
            assert_eq!(parse_bool_env_value(unrecognized), None, "{unrecognized}");
        }
    }

    #[test]
    fn parse_env_bool_falls_back_to_default_when_unset_or_unrecognized() {
        assert!(!parse_env_bool("VTCODE_ENV_BOOL_TEST_DEFINITELY_UNSET", false));
        assert!(parse_env_bool("VTCODE_ENV_BOOL_TEST_DEFINITELY_UNSET", true));

        let guard = crate::env_lock::lock();
        guard.set_var("VTCODE_ENV_BOOL_TEST_VALUE", "yes");
        assert!(parse_env_bool("VTCODE_ENV_BOOL_TEST_VALUE", false));
        guard.set_var("VTCODE_ENV_BOOL_TEST_VALUE", "bogus");
        assert!(!parse_env_bool("VTCODE_ENV_BOOL_TEST_VALUE", false));
    }
}
