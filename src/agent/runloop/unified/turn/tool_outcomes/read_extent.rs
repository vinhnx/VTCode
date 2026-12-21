//! Canonical vocabulary and helpers for reasoning about a *read extent* — the
//! offset / limit / line-range / pagination fields that scope a file or search
//! read to a sub-range.
//!
//! # Why this module exists
//!
//! The "which argument keys narrow a read" concept was previously duplicated
//! across four sites (`helpers::READ_OFFSET_KEYS`,
//! `response_content::BOUNDED_READ_KEYS`, and `looping`'s
//! `READ_FILE_OFFSET_KEYS`/`READ_FILE_LIMIT_KEYS`). Those lists drifted — `o`,
//! `end_line`, `page_size_lines`, and `page`/`per_page` each
//! appeared in some copies but not others — and two of them carried
//! "keep aligned with …" comments admitting the fragility. This module is the
//! single source of truth; every consumer delegates here so the vocabulary can
//! never drift again.
//!
//! # Interface guard rails
//!
//! The public surface is intentionally small and value-oriented so the logic
//! is testable in isolation from the turn loop:
//! - [`OFFSET_KEYS`] / [`LIMIT_KEYS`] / [`PAGE_KEYS`]: the raw vocabulary.
//! - [`args_have_bounded_extent`]: did the model explicitly narrow the read?
//! - [`normalization_strip_keys`]: keys to strip for cross-turn read dedup.
//! - [`extent_covers`]: does a cached read's range cover a new query's range?

use serde_json::Value;

/// Keys that specify *where* a read starts (byte/line offset or start line).
pub(crate) const OFFSET_KEYS: &[&str] = &[
    "offset",
    "offset_lines",
    "offset_bytes",
    "o",
    "line_start",
    "start_line",
];

/// Keys that specify *how much* a read covers (limit, page size, or end line).
///
/// End-line keys (`line_end`, `end_line`) are absolute end positions rather
/// than counts, but they behave like limits for coverage purposes: a larger
/// end line covers a smaller one at the same offset.
pub(crate) const LIMIT_KEYS: &[&str] = &[
    "limit",
    "limit_lines",
    "page_size_lines",
    "max_lines",
    "chunk_lines",
    "line_end",
    "end_line",
];

/// Pagination keys that scope a read without mapping cleanly to offset/limit.
pub(crate) const PAGE_KEYS: &[&str] = &["page", "per_page"];

/// Every key that scopes a read to a sub-range (offset ∪ limit ∪ page).
pub(crate) fn bounded_extent_keys() -> impl Iterator<Item = &'static str> {
    OFFSET_KEYS.iter().chain(LIMIT_KEYS).chain(PAGE_KEYS).copied()
}

/// Keys stripped when normalizing a read's arguments for cross-turn dedup:
/// everything that scopes a read.
///
/// Stripping these makes "the same file read with a different slice" hash to
/// the same signature, so redundant re-reads are recognized.
pub(crate) fn normalization_strip_keys() -> impl Iterator<Item = &'static str> {
    bounded_extent_keys()
}

/// Returns `true` when `args` explicitly narrows the read to a sub-range via
/// any offset/limit/page key. A bounded read is a deliberate request for exact
/// content at a known location.
pub(crate) fn args_have_bounded_extent(args: &Value) -> bool {
    // Key presence alone would admit malformed extents (e.g. `"limit": "abc"`
    // or duplicated aliases) as "bounded"; require the values to actually
    // parse so the admission stays a real sub-range request.
    extent_values_are_valid(args)
        && args
            .as_object()
            .is_some_and(|obj| bounded_extent_keys().any(|key| obj.contains_key(key)))
}

fn as_u64_lenient(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

/// First offset value present in `args` under any [`OFFSET_KEYS`] alias, or `0`.
pub(crate) fn extent_offset(args: &Value) -> u64 {
    OFFSET_KEYS
        .iter()
        .find_map(|key| args.get(*key).and_then(as_u64_lenient))
        .unwrap_or(0)
}

/// First limit value present in `args` under any [`LIMIT_KEYS`] alias, if any.
pub(crate) fn extent_limit(args: &Value) -> Option<u64> {
    LIMIT_KEYS.iter().find_map(|key| args.get(*key).and_then(as_u64_lenient))
}

fn raw_flag(args: &Value) -> bool {
    args.get("raw").and_then(Value::as_bool).unwrap_or(false)
}

fn extent_values_are_valid(args: &Value) -> bool {
    let Some(object) = args.as_object() else {
        return false;
    };
    if object.get("raw").is_some_and(|value| !value.is_boolean()) {
        return false;
    }
    let values_are_numeric =
        bounded_extent_keys().all(|key| object.get(key).is_none_or(|value| as_u64_lenient(value).is_some()));
    let has_at_most_one_alias = |keys: &[&str]| keys.iter().filter(|key| object.contains_key(**key)).count() <= 1;
    values_are_numeric && has_at_most_one_alias(OFFSET_KEYS) && has_at_most_one_alias(LIMIT_KEYS)
}

#[derive(Debug, PartialEq, Eq)]
struct PaginationExtent {
    page: Option<u64>,
    per_page: Option<u64>,
}

fn pagination_extent(args: &Value) -> Result<Option<PaginationExtent>, ()> {
    let Some(object) = args.as_object() else {
        return Ok(None);
    };
    if !object.contains_key("page") && !object.contains_key("per_page") {
        return Ok(None);
    }

    let page = match object.get("page") {
        Some(value) => Some(as_u64_lenient(value).ok_or(())?),
        None => None,
    };
    let per_page = match object.get("per_page") {
        Some(value) => Some(as_u64_lenient(value).ok_or(())?),
        None => None,
    };

    Ok(Some(PaginationExtent { page, per_page }))
}

fn pagination_matches(cached: &Value, query: &Value) -> bool {
    match (pagination_extent(cached), pagination_extent(query)) {
        (Ok(None), Ok(None)) => true,
        (Ok(Some(cached)), Ok(Some(query))) => cached == query,
        _ => false,
    }
}

/// Absolute `[start, end)` line range of a bounded read, or `None` when the
/// read is unbounded, paginated, raw, or malformed. Only limit keys the
/// read handler actually applies are honored (`limit`, `l`,
/// `page_size_lines`, `max_lines`, `chunk_lines`, `end_line`); ignored
/// aliases such as `limit_lines`/`line_end` yield `None` so the read counts
/// as unbounded toward the per-path cap.
pub(crate) fn read_extent_range(args: &Value) -> Option<(u64, u64)> {
    if !extent_values_are_valid(args) || raw_flag(args) {
        return None;
    }
    if pagination_extent(args).ok().flatten().is_some() {
        return None;
    }
    let start = extent_offset(args);
    let end = if let Some(end_line) = args.get("end_line").and_then(as_u64_lenient) {
        end_line
    } else {
        const HONORED_LIMIT_KEYS: &[&str] = &["limit", "l", "page_size_lines", "max_lines", "chunk_lines"];
        let limit = HONORED_LIMIT_KEYS
            .iter()
            .find_map(|key| args.get(*key).and_then(as_u64_lenient))?;
        start.checked_add(limit)?
    };
    (end > start).then_some((start, end))
}

/// Returns `true` when a `cached` read's extent covers a `query`'s extent —
/// same raw mode, pagination, and offset, and a cached limit at least as large
/// as the query's (an unbounded cached limit covers any query).
///
/// Understands the full offset/limit alias vocabulary (not just literal
/// `offset`/`limit`), so reads scoped by `start_line`/`end_line` are compared
/// on their true ranges rather than silently treated as identical (which would
/// return the wrong slice's cached content).
pub(crate) fn extent_covers(cached: &Value, query: &Value) -> bool {
    if !extent_values_are_valid(cached) || !extent_values_are_valid(query) {
        return false;
    }
    if raw_flag(cached) != raw_flag(query) {
        return false;
    }
    // Page-based reads select disjoint results. Their exact pagination shape
    // must match; invalid pagination is never safe to reuse.
    if !pagination_matches(cached, query) {
        return false;
    }
    if extent_offset(cached) != extent_offset(query) {
        return false;
    }
    match (extent_limit(cached), extent_limit(query)) {
        (Some(c), Some(q)) => c >= q,
        (None, None) => true,
        // A bounded cached read cannot be guaranteed to cover an unbounded
        // query, and vice versa.
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bounded_extent_detects_all_alias_families() {
        assert!(args_have_bounded_extent(&json!({"offset": 10})));
        assert!(args_have_bounded_extent(&json!({"start_line": 1})));
        assert!(args_have_bounded_extent(&json!({"end_line": 40})));
        assert!(args_have_bounded_extent(&json!({"limit": 100})));
        assert!(args_have_bounded_extent(&json!({"page": 2})));
        assert!(args_have_bounded_extent(&json!({"o": 5})));
    }

    #[test]
    fn whole_file_read_is_not_bounded() {
        assert!(!args_have_bounded_extent(&json!({"action": "read", "path": "src/lib.rs"})));
        assert!(!args_have_bounded_extent(&json!({"action": "read", "path": "src/lib.rs", "encoding": "utf8"})));
    }

    #[test]
    fn malformed_extent_values_are_not_bounded() {
        // Key presence alone must not admit a read past the read-after-write
        // guard: unparseable extents are not a deliberate sub-range request.
        assert!(!args_have_bounded_extent(&json!({"limit": "abc"})));
        assert!(!args_have_bounded_extent(&json!({"offset": true})));
        // Two aliases from the same family are a malformed extent.
        assert!(!args_have_bounded_extent(&json!({"offset": 1, "start_line": 2})));
        // Cross-family combinations stay bounded (e.g. page + per_page).
        assert!(args_have_bounded_extent(&json!({"page": 2, "per_page": 50})));
    }

    #[test]
    fn normalization_strip_keys_includes_all_extent_keys() {
        let keys: Vec<&str> = normalization_strip_keys().collect();
        assert!(keys.contains(&"offset"));
        assert!(keys.contains(&"limit"));
        assert!(keys.contains(&"page"));
        assert!(keys.contains(&"start_line"));
        assert!(!keys.contains(&"encoding"));
    }

    #[test]
    fn extent_offset_reads_aliases_and_defaults_zero() {
        assert_eq!(extent_offset(&json!({})), 0);
        assert_eq!(extent_offset(&json!({"offset": 42})), 42);
        assert_eq!(extent_offset(&json!({"start_line": 7})), 7);
        assert_eq!(extent_offset(&json!({"offset": "13"})), 13);
    }

    #[test]
    fn extent_covers_matches_wider_cached_limit() {
        let cached = json!({"offset": 0, "limit": 500});
        let query = json!({"offset": 0, "limit": 100});
        assert!(extent_covers(&cached, &query));
    }

    #[test]
    fn extent_covers_rejects_different_offset() {
        let cached = json!({"offset": 0, "limit": 500});
        let query = json!({"offset": 100, "limit": 100});
        assert!(!extent_covers(&cached, &query));
    }

    #[test]
    fn extent_covers_rejects_different_line_ranges() {
        // Regression for A1: line-range reads must be compared on their true
        // ranges, not collapsed into "identical" (which returned wrong content).
        let cached = json!({"start_line": 1, "end_line": 40});
        let query = json!({"start_line": 100, "end_line": 140});
        assert!(!extent_covers(&cached, &query));
    }

    #[test]
    fn extent_covers_rejects_raw_mode_mismatch() {
        let cached = json!({"offset": 0, "limit": 500});
        let query = json!({"offset": 0, "limit": 100, "raw": true});
        assert!(!extent_covers(&cached, &query));
    }

    #[test]
    fn extent_covers_requires_matching_pagination() {
        let cached = json!({"page": 1, "per_page": 50});
        assert!(extent_covers(&cached, &json!({"page": 1, "per_page": 50})));
        assert!(!extent_covers(&cached, &json!({"page": 2, "per_page": 50})));
        assert!(!extent_covers(&cached, &json!({"page": 1, "per_page": 100})));
        assert!(!extent_covers(&cached, &json!({"offset": 0, "limit": 50})));
    }

    #[test]
    fn extent_covers_rejects_invalid_pagination() {
        assert!(!extent_covers(&json!({"page": "unknown"}), &json!({"page": "unknown"})));
        assert!(!extent_covers(&json!({"page": 1}), &json!({"page": null})));
    }

    #[test]
    fn extent_covers_rejects_invalid_extent_values() {
        assert!(!extent_covers(&json!({"offset": "unknown"}), &json!({"offset": 0})));
        assert!(!extent_covers(&json!({"limit": "unknown"}), &json!({"limit": 10})));
        assert!(!extent_covers(&json!({"raw": "yes"}), &json!({"raw": false})));
    }

    #[test]
    fn extent_covers_rejects_conflicting_extent_aliases() {
        let cached = json!({"offset": 0, "offset_lines": 20, "limit": 100});
        let query = json!({"offset": 0, "offset_lines": 40, "limit": 100});

        assert!(!extent_covers(&cached, &query));
    }

    #[test]
    fn extent_covers_unbounded_cached_covers_unbounded_query() {
        assert!(extent_covers(&json!({"offset": 0}), &json!({"offset": 0})));
        assert!(!extent_covers(&json!({"offset": 0}), &json!({"offset": 0, "limit": 100})));
    }

    #[test]
    fn read_extent_range_normalizes_offset_limit_and_end_line() {
        assert_eq!(read_extent_range(&json!({"offset": 10, "limit": 20})), Some((10, 30)));
        assert_eq!(read_extent_range(&json!({"start_line": 5, "end_line": 9})), Some((5, 9)));
        // Ignored aliases do not bound the read.
        assert_eq!(read_extent_range(&json!({"limit_lines": 1})), None);
        assert_eq!(read_extent_range(&json!({"line_start": 5, "line_end": 9})), None);
        assert_eq!(read_extent_range(&json!({"limit": 0})), None);
        assert_eq!(read_extent_range(&json!({"offset": 10})), None);
        assert_eq!(read_extent_range(&json!({"page": 1, "per_page": 50})), None);
        assert_eq!(read_extent_range(&json!({"offset": 0, "limit": 10, "raw": true})), None);
    }
}
