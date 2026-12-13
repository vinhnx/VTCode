//! Shared model-visible tool-output preview limits.

use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use vtcode_utility_tool_specs::{
    DEFAULT_MAX_OUTPUT_TOKENS, MAX_MAX_OUTPUT_TOKENS, MAX_OUTPUT_FIELDS, MAX_OUTPUT_TOKENS_FIELD,
    MIN_MAX_OUTPUT_TOKENS, OUTPUT_FIELDS_FIELD,
};

/// Default per-result preview budget for plan-mode inspections that omit an
/// explicit `max_output_tokens` (`2_000` tokens ≈ 8 KiB). Planning research
/// fans out across many reads, so the smaller default keeps a dozen previews
/// inside the `96 KiB` plan turn budget. Explicit large values on
/// non-verification calls are clamped to [`PLAN_MODE_MAX_OUTPUT_TOKENS`];
/// verification commands are never clamped.
pub(crate) const PLAN_MODE_DEFAULT_MAX_OUTPUT_TOKENS: usize = 2_000;

/// Maximum per-result preview budget for plan-mode non-verification calls
/// (`4_000` tokens ≈ 16 KiB). Session `session-vtcode-20260923T065602Z`
/// requested `12_000-30_000` tokens per inspection, exhausting the `96 KiB`
/// turn budget after two previews and forcing stubbed retries. Clamping keeps
/// at least six previews visible before exhaustion while spool paging (with
/// preview credit) stays available for full content.
pub(crate) const PLAN_MODE_MAX_OUTPUT_TOKENS: usize = 4_000;

/// Maximum per-result preview budget for execution-mode non-verification
/// calls (`6_000` tokens ≈ 24 KiB). Session `session-vtcode-20260923T064245Z`
/// ran `5_000-7_000`-token inspections plus unbounded (`10_000`-token
/// default) calls against the `64 KiB` execution turn budget, exhausting it
/// after two or three previews. The `6_000`-token bound keeps one default
/// inspection inside the turn budget with room for tracker echoes and several
/// small calls; verification commands are exempt so build/test output
/// stays authoritative, and spool paging (with preview credit) stays
/// available for full content.
pub(crate) const EXEC_MODE_MAX_OUTPUT_TOKENS: usize = 6_000;

/// Validates and returns the requested model-visible result preview budget.
///
/// A missing value resolves to the stable default. Values must be JSON integers
/// so callers cannot silently coerce floats or strings into a larger context
/// allocation than the model requested.
///
/// This is validation only (bounds-check); per-mode preview policy lives in
/// [`resolve_max_output_tokens`].
pub(crate) fn max_output_tokens(args: &Value) -> Result<usize> {
    max_output_tokens_uncapped(args)
}

/// Mode-aware variant of [`max_output_tokens`].
///
/// An omitted value on a non-verification call resolves to the mode default
/// ([`PLAN_MODE_DEFAULT_MAX_OUTPUT_TOKENS`] in planning,
/// [`EXEC_MODE_MAX_OUTPUT_TOKENS`] in execution). An explicit value on a
/// non-verification call is clamped to the mode max
/// ([`PLAN_MODE_MAX_OUTPUT_TOKENS`] in planning,
/// [`EXEC_MODE_MAX_OUTPUT_TOKENS`] in execution) so one large inspection
/// cannot exhaust the turn preview budget; verification commands keep the
/// full default so build/test output stays authoritative.
pub(crate) fn resolve_max_output_tokens(args: &Value, planning_active: bool, is_verification: bool) -> Result<usize> {
    if planning_active && !is_verification {
        if args.get(MAX_OUTPUT_TOKENS_FIELD).is_none() {
            return Ok(PLAN_MODE_DEFAULT_MAX_OUTPUT_TOKENS);
        }
        let tokens = max_output_tokens_uncapped(args)?;
        return Ok(tokens.min(PLAN_MODE_MAX_OUTPUT_TOKENS));
    }
    if !is_verification {
        if args.get(MAX_OUTPUT_TOKENS_FIELD).is_none() {
            return Ok(EXEC_MODE_MAX_OUTPUT_TOKENS);
        }
        let tokens = max_output_tokens_uncapped(args)?;
        return Ok(tokens.min(EXEC_MODE_MAX_OUTPUT_TOKENS));
    }
    max_output_tokens_uncapped(args)
}

fn max_output_tokens_uncapped(args: &Value) -> Result<usize> {
    let Some(value) = args.get(MAX_OUTPUT_TOKENS_FIELD) else {
        return Ok(DEFAULT_MAX_OUTPUT_TOKENS);
    };
    let Some(tokens) = value.as_u64() else {
        return Err(anyhow!(
            "max_output_tokens must be an integer between {MIN_MAX_OUTPUT_TOKENS} and {MAX_MAX_OUTPUT_TOKENS}"
        ));
    };
    let tokens = usize::try_from(tokens).with_context(|| {
        format!("max_output_tokens must be an integer between {MIN_MAX_OUTPUT_TOKENS} and {MAX_MAX_OUTPUT_TOKENS}")
    })?;
    if !(MIN_MAX_OUTPUT_TOKENS..=MAX_MAX_OUTPUT_TOKENS).contains(&tokens) {
        return Err(anyhow!(
            "max_output_tokens must be an integer between {MIN_MAX_OUTPUT_TOKENS} and {MAX_MAX_OUTPUT_TOKENS}"
        ));
    }
    Ok(tokens)
}

/// Whether the call explicitly sets `max_output_tokens`. An explicit budget is
/// the model's own context choice and replaces the configured spool threshold.
pub(crate) fn has_explicit_max_output_tokens(args: &Value) -> bool {
    args.get(MAX_OUTPUT_TOKENS_FIELD).is_some_and(|value| !value.is_null())
}

/// Removes execution-only output metadata before validating a legacy schema.
/// The fields are retained in the original payload and reach the execution
/// pipeline, but schemas authored before these common options remain strict.
pub(crate) fn args_without_output_metadata(args: &Value) -> Value {
    let mut args = args.clone();
    if let Some(object) = args.as_object_mut() {
        object.remove(MAX_OUTPUT_TOKENS_FIELD);
        object.remove(OUTPUT_FIELDS_FIELD);
    }
    args
}

/// Removes only the named metadata fields from an args copy. `prepare`
/// strips each host-owned field independently: a handler that declares its
/// own `output_fields` keeps it (and host projection stays off for that
/// call), while the token cap can still be host-owned, and vice versa.
pub(crate) fn args_without_named_output_metadata(args: &Value, strip_token_cap: bool, strip_fields: bool) -> Value {
    let mut args = args.clone();
    if let Some(object) = args.as_object_mut() {
        if strip_token_cap {
            object.remove(MAX_OUTPUT_TOKENS_FIELD);
        }
        if strip_fields {
            object.remove(OUTPUT_FIELDS_FIELD);
        }
    }
    args
}

/// Whether a handler explicitly consumes the named common field in its schema.
pub(crate) fn handler_accepts_field(schema: Option<&Value>, field: &str) -> bool {
    schema
        .and_then(|schema| schema.get("properties"))
        .and_then(Value::as_object)
        .is_some_and(|properties| properties.contains_key(field))
}

/// Whether a handler explicitly consumes the common output-limit field.
pub(crate) fn handler_accepts_output_metadata(schema: Option<&Value>) -> bool {
    handler_accepts_field(schema, MAX_OUTPUT_TOKENS_FIELD)
}

/// Maximum characters in one dotted `output_fields` path.
const MAX_OUTPUT_FIELD_PATH_CHARS: usize = 128;

/// Parses and validates the optional `output_fields` projection from args.
///
/// Absent or `null` means no projection. Otherwise the value must be an
/// array of at most [`MAX_OUTPUT_FIELDS`] non-empty dotted paths; each path
/// segment must be non-empty (no leading, trailing, or doubled dots) and the
/// whole path fits the char cap. Duplicates collapse, preserving first-seen
/// order. Invalid shapes error like a bad `max_output_tokens`, so the model
/// gets a corrective turn instead of a silently unprojected (or empty)
/// result.
pub(crate) fn output_fields(args: &Value) -> Result<Vec<String>> {
    let Some(value) = args.get(OUTPUT_FIELDS_FIELD) else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let invalid = || {
        anyhow!(
            "output_fields must be an array of up to {MAX_OUTPUT_FIELDS} non-empty dotted field paths (for example \"items.id\")"
        )
    };
    let Some(entries) = value.as_array() else {
        return Err(invalid());
    };
    if entries.len() > MAX_OUTPUT_FIELDS {
        return Err(invalid());
    }
    let mut fields: Vec<String> = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(path) = entry.as_str() else {
            return Err(invalid());
        };
        let path = path.trim();
        if path.is_empty() || path.chars().count() > MAX_OUTPUT_FIELD_PATH_CHARS {
            return Err(invalid());
        }
        // Canonicalize segment whitespace ("items . id" -> "items.id") so a
        // padded segment still resolves against real result keys.
        let segments: Vec<&str> = path.split('.').collect();
        if segments.iter().any(|segment| segment.trim().is_empty()) {
            return Err(invalid());
        }
        let canonical = segments.iter().map(|segment| segment.trim()).collect::<Vec<_>>().join(".");
        if !fields.iter().any(|existing| existing == &canonical) {
            fields.push(canonical);
        }
    }
    Ok(fields)
}

/// Caps for the `available_fields` miss hint: at most this many top-level
/// key names, each truncated to this many characters (keys are
/// server-controlled and can be arbitrarily long).
const MAX_AVAILABLE_FIELDS: usize = 32;
const MAX_AVAILABLE_FIELD_CHARS: usize = 64;

/// Marker/hint keys inserted into projected object results. Exported for
/// serve-path consumers outside this module (result-cache exclusion,
/// duplicate-history marker comparison) so the names cannot drift.
pub const OUTPUT_FIELDS_APPLIED_KEY: &str = "output_fields_applied";
pub const OUTPUT_FIELDS_MISSING_KEY: &str = "output_fields_missing";
pub const AVAILABLE_FIELDS_KEY: &str = "available_fields";
pub const AVAILABLE_FIELDS_TRUNCATED_KEY: &str = "available_fields_truncated";

/// Project a previously produced tool result for a new call's args.
///
/// Used by serve paths outside the registry (working-history duplicate
/// reuse in the runloop) that re-serve an earlier result: canonical
/// results are unprojected, so the serving call's `output_fields` apply
/// here. Returns `None` for invalid field shapes so the caller falls
/// through to execution, where preflight rejects them properly.
pub fn projected_tool_result_for_args(value: Value, args: &Value) -> Option<Value> {
    let fields = output_fields(args).ok()?;
    Some(project_output_fields(value, &fields))
}

/// Keys projection always preserves at the result root, derived from the
/// actual readers of the normalized value so the set cannot drift by
/// omission:
///
/// - spool provenance (`spool_*`): keeps the full output findable.
/// - outcome facts (`success`, `error`, `exit_code`, `process_id`, the
///   truncation spellings, `content_type`): read by
///   `structured_tool_output_error` and `ToolResultFacts` — absent exit
///   code there reads as success, so projecting outcome away would turn a
///   failed verifier into a recorded success.
/// - PTY continuation handles (`session_id`, `next_*_args`,
///   `lifecycle_state`, `is_exited`): read by the runner's detached-session
///   identity and the runloop result cache. A model naming `["output"]`
///   for a still-running command must not lose the only handle that can
///   wait on or poll it.
///
/// Trim payload, never outcome or continuation. The contract test below
/// enumerates every reader key and asserts membership here.
const PROJECTION_PRESERVED_KEYS: &[&str] = &[
    "spool_path",
    "spool_complete",
    "spool_pending",
    "spooled_bytes",
    "spool_line_count",
    "spool_note",
    crate::tools::result_facts::TRUNCATED_KEY,
    crate::tools::result_facts::OUTPUT_TRUNCATED_KEY,
    crate::tools::result_facts::IS_TRUNCATED_KEY,
    crate::tools::result_facts::EXIT_CODE_KEY,
    crate::tools::result_facts::PROCESS_ID_KEY,
    crate::tools::result_facts::CONTENT_TYPE_KEY,
    "success",
    "error",
    "status",
    "has_more",
    "query_truncated",
    "session_id",
    "next_continue_args",
    "next_wait_args",
    "next_read_args",
    "lifecycle_state",
    "is_exited",
];

/// Project a tool-result preview to the model's named dotted `fields`.
///
/// Object roots keep only the requested paths (grouped by first segment,
/// recursing through nested objects and arrays); array roots project each
/// element. Spool provenance plus outcome-fact keys survive (see
/// [`PROJECTION_PRESERVED_KEYS`]); the full oversized result was already
/// spooled before projection runs.
/// Scalar roots cannot be projected and pass through unchanged (preview
/// caps already bounded them). An object root gains an
/// `output_fields_applied` marker listing what was asked for, so an empty
/// projection is distinguishable from an empty result.
///
/// The model usually names fields before seeing a result shape, so a miss
/// must be self-correcting instead of a blind retry: paths that resolve
/// nowhere are echoed as `output_fields_missing`, and when nothing
/// resolved the root's top-level keys ride along as `available_fields`
/// (capped) so the next call can name real fields. Both hints cost tokens
/// only on a miss, and carry no values the unprojected result would not
/// already have shown.
pub(crate) fn project_output_fields(value: Value, fields: &[String]) -> Value {
    if fields.is_empty() {
        return value;
    }
    match value {
        Value::Object(map) => {
            let preserved: Vec<(String, Value)> = PROJECTION_PRESERVED_KEYS
                .iter()
                .filter_map(|key| map.get(*key).map(|existing| ((*key).to_string(), existing.clone())))
                .collect();
            // Per-path resolution check for the miss hints (≤32 paths).
            // Clone-free walk: projecting per field would clone whole
            // subtrees (and the inner-Code-Mode path projects raw,
            // unbounded server results).
            let missing: Vec<String> = fields.iter().filter(|field| !field_resolves(&map, field)).cloned().collect();
            let none_resolved = missing.len() == fields.len();
            // The hint is usable only if every shown name round-trips as a
            // path: capped/truncated/dotted keys break that, so flag the
            // list instead of silently looping the model's retries.
            let available_truncated = none_resolved
                && (map.len() > MAX_AVAILABLE_FIELDS
                    || map
                        .keys()
                        .take(MAX_AVAILABLE_FIELDS)
                        .any(|key| key.chars().count() > MAX_AVAILABLE_FIELD_CHARS || key.contains('.')));
            let available_fields: Vec<Value> = if none_resolved {
                map.keys()
                    .take(MAX_AVAILABLE_FIELDS)
                    .map(|key| Value::String(key.chars().take(MAX_AVAILABLE_FIELD_CHARS).collect()))
                    .collect()
            } else {
                Vec::new()
            };
            let mut projected = project_object(&map, fields).unwrap_or_else(|| Value::Object(serde_json::Map::new()));
            if let Some(object) = projected.as_object_mut() {
                for (key, existing) in preserved {
                    // Whole preserved value wins over a named sub-path
                    // (`next_wait_args.action` must not truncate away the
                    // nested `session_id` alongside it).
                    object.insert(key, existing);
                }
                // Hints never overwrite a legitimately projected payload
                // value that happens to use a hint key name.
                if !missing.is_empty() {
                    object
                        .entry(OUTPUT_FIELDS_MISSING_KEY.to_string())
                        .or_insert_with(|| Value::Array(missing.into_iter().map(Value::String).collect()));
                }
                if none_resolved {
                    object
                        .entry(AVAILABLE_FIELDS_KEY.to_string())
                        .or_insert_with(|| Value::Array(available_fields));
                    if available_truncated {
                        object
                            .entry(AVAILABLE_FIELDS_TRUNCATED_KEY.to_string())
                            .or_insert(Value::Bool(true));
                    }
                }
                object.insert(
                    OUTPUT_FIELDS_APPLIED_KEY.to_string(),
                    Value::Array(fields.iter().map(|field| Value::String(field.clone())).collect()),
                );
            }
            projected
        }
        Value::Array(items) => {
            let projected: Vec<Value> = items.iter().filter_map(|item| project_value(item, fields)).collect();
            Value::Array(projected)
        }
        scalar => scalar,
    }
}

/// Project one node against relative dotted paths; `None` when no path
/// resolves below this node.
fn project_value(value: &Value, fields: &[String]) -> Option<Value> {
    match value {
        Value::Object(map) => project_object(map, fields),
        Value::Array(items) => {
            let projected: Vec<Value> = items.iter().filter_map(|item| project_value(item, fields)).collect();
            if projected.is_empty() && !items.is_empty() {
                None
            } else {
                Some(Value::Array(projected))
            }
        }
        _ => None,
    }
}

fn project_object(map: &serde_json::Map<String, Value>, fields: &[String]) -> Option<Value> {
    // Group by first segment in first-seen order; a terminal group (the bare
    // segment itself was named) keeps the whole subtree.
    let mut groups: Vec<(String, Vec<String>, bool)> = Vec::new();
    for field in fields {
        let (head, rest) = match field.split_once('.') {
            Some((head, rest)) => (head, Some(rest)),
            None => (field.as_str(), None),
        };
        if !groups.iter().any(|(name, _, _)| name == head) {
            groups.push((head.to_string(), Vec::new(), false));
        }
        if let Some(group) = groups.iter_mut().find(|(name, _, _)| name == head) {
            match rest {
                Some(rest) => group.1.push(rest.to_string()),
                None => group.2 = true,
            }
        }
    }

    let mut projected = serde_json::Map::new();
    for (head, sub_fields, terminal) in &groups {
        let Some(child) = map.get(head) else {
            continue;
        };
        if *terminal {
            projected.insert(head.clone(), child.clone());
        } else if let Some(projected_child) = project_value(child, sub_fields) {
            projected.insert(head.clone(), projected_child);
        }
    }
    if projected.is_empty() {
        None
    } else {
        Some(Value::Object(projected))
    }
}

/// Whether one dotted path resolves anywhere under `map`, mirroring
/// [`project_object`] semantics (terminal key present, or any array
/// element resolving the rest; an empty array projects to a kept empty
/// array, so it resolves) without cloning subtrees.
fn field_resolves(map: &serde_json::Map<String, Value>, field: &str) -> bool {
    let mut segments = field.split('.');
    let Some(head) = segments.next() else {
        return false;
    };
    let Some(child) = map.get(head) else {
        return false;
    };
    let rest: Vec<&str> = segments.collect();
    segment_resolves(child, &rest)
}

fn segment_resolves(value: &Value, segments: &[&str]) -> bool {
    let Some((head, rest)) = segments.split_first() else {
        return true;
    };
    match value {
        Value::Object(map) => map.get(*head).is_some_and(|child| segment_resolves(child, rest)),
        Value::Array(items) => items.is_empty() || items.iter().any(|item| segment_resolves(item, segments)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn max_output_tokens_defaults_and_enforces_integer_bounds() {
        assert_eq!(max_output_tokens(&json!({})).unwrap(), DEFAULT_MAX_OUTPUT_TOKENS);
        assert_eq!(max_output_tokens(&json!({"max_output_tokens": 1})).unwrap(), 1);
        assert_eq!(max_output_tokens(&json!({"max_output_tokens": 50_000})).unwrap(), 50_000);
        assert!(max_output_tokens(&json!({"max_output_tokens": 0})).is_err());
        assert!(max_output_tokens(&json!({"max_output_tokens": 50_001})).is_err());
        assert!(max_output_tokens(&json!({"max_output_tokens": 1.0})).is_err());
        assert!(max_output_tokens(&json!({"max_output_tokens": "100"})).is_err());
    }

    #[test]
    fn plan_mode_clamp_applies_only_to_omitted_non_verification_defaults() {
        // Omitted value in planning resolves to the smaller inspection default.
        assert_eq!(resolve_max_output_tokens(&json!({}), true, false).unwrap(), PLAN_MODE_DEFAULT_MAX_OUTPUT_TOKENS);
        // The plan default resolves strictly below the execution default.
        assert!(
            resolve_max_output_tokens(&json!({}), true, false).unwrap()
                < resolve_max_output_tokens(&json!({}), false, false).unwrap()
        );
        // Explicit large values in planning are clamped to the plan max so a
        // single inspection cannot exhaust the turn preview budget.
        assert_eq!(
            resolve_max_output_tokens(&json!({"max_output_tokens": DEFAULT_MAX_OUTPUT_TOKENS}), true, false).unwrap(),
            PLAN_MODE_MAX_OUTPUT_TOKENS
        );
        assert_eq!(
            resolve_max_output_tokens(&json!({"max_output_tokens": 30_000}), true, false).unwrap(),
            PLAN_MODE_MAX_OUTPUT_TOKENS
        );
        // Small explicit values below the max are preserved.
        assert_eq!(resolve_max_output_tokens(&json!({"max_output_tokens": 1}), true, false).unwrap(), 1);
        assert_eq!(
            resolve_max_output_tokens(&json!({"max_output_tokens": PLAN_MODE_MAX_OUTPUT_TOKENS}), true, false).unwrap(),
            PLAN_MODE_MAX_OUTPUT_TOKENS
        );
        // Verification commands keep the full default in planning.
        assert_eq!(resolve_max_output_tokens(&json!({}), true, true).unwrap(), DEFAULT_MAX_OUTPUT_TOKENS);
        // Execution non-verification omits to the execution bound and clamps
        // explicit large values to it; small explicit values are preserved.
        assert_eq!(resolve_max_output_tokens(&json!({}), false, false).unwrap(), EXEC_MODE_MAX_OUTPUT_TOKENS);
        assert_eq!(
            resolve_max_output_tokens(&json!({"max_output_tokens": 7_000}), false, false).unwrap(),
            EXEC_MODE_MAX_OUTPUT_TOKENS
        );
        assert_eq!(
            resolve_max_output_tokens(&json!({"max_output_tokens": 30_000}), false, false).unwrap(),
            EXEC_MODE_MAX_OUTPUT_TOKENS
        );
        assert_eq!(resolve_max_output_tokens(&json!({"max_output_tokens": 250}), false, false).unwrap(), 250);
        // Execution verification keeps the full default, omitted or explicit.
        assert_eq!(resolve_max_output_tokens(&json!({}), false, true).unwrap(), DEFAULT_MAX_OUTPUT_TOKENS);
        assert_eq!(resolve_max_output_tokens(&json!({"max_output_tokens": 30_000}), false, true).unwrap(), 30_000);
        // Invalid values still error in every mode.
        assert!(resolve_max_output_tokens(&json!({"max_output_tokens": 0}), true, false).is_err());
        assert!(resolve_max_output_tokens(&json!({"max_output_tokens": "100"}), true, false).is_err());
    }

    #[test]
    fn output_fields_parses_dedupes_and_validates_bounds() {
        assert_eq!(output_fields(&json!({})).unwrap(), Vec::<String>::new());
        assert_eq!(output_fields(&json!({"output_fields": null})).unwrap(), Vec::<String>::new());
        assert_eq!(
            output_fields(&json!({"output_fields": ["items.id", " items . title ", "items.id", "name"]})).unwrap(),
            vec!["items.id".to_string(), "items.title".to_string(), "name".to_string()]
        );
        for invalid in [
            json!({"output_fields": "id"}),
            json!({"output_fields": [42]}),
            json!({"output_fields": [""]}),
            json!({"output_fields": ["  "]}),
            json!({"output_fields": [".id"]}),
            json!({"output_fields": ["id."]}),
            json!({"output_fields": ["a..b"]}),
            json!({"output_fields": ["x".repeat(129)]}),
            json!({"output_fields": vec!["id"; MAX_OUTPUT_FIELDS + 1]}),
        ] {
            assert!(output_fields(&invalid).is_err(), "{invalid}");
        }
        // Boundary: exactly the cap, and exactly the char cap, are valid.
        assert_eq!(
            output_fields(&json!({"output_fields": vec!["id"; MAX_OUTPUT_FIELDS]}))
                .unwrap()
                .len(),
            1
        );
        assert!(output_fields(&json!({"output_fields": ["x".repeat(MAX_OUTPUT_FIELD_PATH_CHARS)]})).is_ok());
    }

    #[test]
    fn project_output_fields_keeps_named_paths_through_objects_and_arrays() {
        let value = json!({
            "count": 2,
            "items": [
                {"id": 1, "title": "a", "body": "drop-a"},
                {"id": 2, "title": "b", "body": "drop-b"}
            ],
            "meta": {"page": 1, "trace_id": "drop-trace"},
            "spool_path": ".vtcode/context/out.json",
            "unused": true
        });
        let projected = project_output_fields(
            value,
            &[
                "items.id".to_string(),
                "items.title".to_string(),
                "meta.page".to_string(),
            ],
        );
        assert_eq!(
            projected,
            json!({
                "items": [{"id": 1, "title": "a"}, {"id": 2, "title": "b"}],
                "meta": {"page": 1},
                "spool_path": ".vtcode/context/out.json",
                "output_fields_applied": ["items.id", "items.title", "meta.page"]
            })
        );

        // Outcome facts survive projection even when unnamed: a failed
        // verifier projected to ["output"] must still read as failed to
        // structured-error detection and ToolResultFacts (absent exit code
        // would otherwise read as success and mask the failure).
        let failed = json!({
            "success": false,
            "error": "tests failed",
            "exit_code": 1,
            "output": "FAILED: 3 tests",
            "noise": "drop"
        });
        let projected = project_output_fields(failed, &["output".to_string()]);
        assert_eq!(
            projected,
            json!({
                "output": "FAILED: 3 tests",
                "success": false,
                "error": "tests failed",
                "exit_code": 1,
                "output_fields_applied": ["output"]
            })
        );
        assert!(!crate::tools::result_facts::ToolResultFacts::from_value(&projected).command_succeeded());

        // Terminal segment keeps the whole subtree; missing paths yield only
        // the marker, never an error and never the unprojected payload.
        let value = json!({"items": [{"id": 1}], "noise": "x"});
        assert_eq!(
            project_output_fields(value.clone(), &["items".to_string()]),
            json!({"items": [{"id": 1}], "output_fields_applied": ["items"]})
        );
        // Total miss: the marker alone would force a blind retry, so the
        // result also echoes the missing path and the actual top-level
        // keys, letting the next call name real fields.
        assert_eq!(
            project_output_fields(value.clone(), &["absent.path".to_string()]),
            json!({
                "output_fields_missing": ["absent.path"],
                "available_fields": ["items", "noise"],
                "output_fields_applied": ["absent.path"]
            })
        );
        // Partial miss: resolved fields project normally, the missing one
        // is echoed, and no available-fields dump rides along.
        assert_eq!(
            project_output_fields(value, &["items.id".to_string(), "bogus".to_string()]),
            json!({
                "items": [{"id": 1}],
                "output_fields_missing": ["bogus"],
                "output_fields_applied": ["items.id", "bogus"]
            })
        );

        // Hint caps are flagged, never silently partial: >32 keys, a
        // >64-char key, or a dotted key all mark the list truncated so the
        // model does not retry with a name that cannot round-trip.
        let many: serde_json::Map<String, Value> = (0..40).map(|i| (format!("k{i}"), json!(i))).collect();
        let projected = project_output_fields(Value::Object(many), &["nope".to_string()]);
        assert_eq!(projected["available_fields"].as_array().expect("hint").len(), MAX_AVAILABLE_FIELDS);
        assert_eq!(projected["available_fields_truncated"], json!(true));

        let dotted = project_output_fields(json!({"a.b": 1, "plain": 2}), &["nope".to_string()]);
        assert_eq!(dotted["available_fields"], json!(["a.b", "plain"]));
        assert_eq!(dotted["available_fields_truncated"], json!(true));

        let long_key = "x".repeat(100);
        let mut long_map = serde_json::Map::new();
        long_map.insert(long_key.clone(), json!(1));
        let projected = project_output_fields(Value::Object(long_map), &["nope".to_string()]);
        assert_eq!(projected["available_fields"][0].as_str().expect("hint").chars().count(), MAX_AVAILABLE_FIELD_CHARS);
        assert_eq!(projected["available_fields_truncated"], json!(true));

        // A legitimately requested payload value under a hint key name is
        // never overwritten by the hint.
        let colliding = json!({"output_fields_missing": "real-value", "other": 1});
        let projected = project_output_fields(colliding, &["output_fields_missing".to_string(), "bogus".to_string()]);
        assert_eq!(projected["output_fields_missing"], json!("real-value"));
        assert_eq!(projected["output_fields_applied"], json!(["output_fields_missing", "bogus"]));

        // Array root projects per element; scalar root passes through.
        assert_eq!(
            project_output_fields(json!([{"id": 1, "x": 9}, {"id": 2, "x": 9}]), &["id".to_string()]),
            json!([{"id": 1}, {"id": 2}])
        );
        assert_eq!(project_output_fields(json!("text"), &["id".to_string()]), json!("text"));
        // Empty field list is the identity (no marker).
        let plain = json!({"a": 1});
        assert_eq!(project_output_fields(plain.clone(), &[]), plain);
    }

    #[test]
    fn preserved_keys_cover_every_reader_of_the_normalized_result() {
        // Contract: every key a downstream reader consumes from the
        // normalized result root must survive projection. Enumerated from
        // ToolResultFacts consts, structured_tool_output_error (success/
        // error), spool metadata, and the PTY continuation readers
        // (runner detached identity + runloop cache gating).
        let reader_keys = [
            crate::tools::result_facts::TRUNCATED_KEY,
            crate::tools::result_facts::OUTPUT_TRUNCATED_KEY,
            crate::tools::result_facts::IS_TRUNCATED_KEY,
            crate::tools::result_facts::EXIT_CODE_KEY,
            crate::tools::result_facts::PROCESS_ID_KEY,
            crate::tools::result_facts::CONTENT_TYPE_KEY,
            crate::tools::spool_reference::SPOOL_PATH_KEY,
            "success",
            "error",
            "status",
            "has_more",
            "query_truncated",
            "session_id",
            "next_continue_args",
            "next_wait_args",
            "next_read_args",
            "lifecycle_state",
            "is_exited",
        ];
        for key in reader_keys {
            assert!(PROJECTION_PRESERVED_KEYS.contains(&key), "reader key {key} must survive projection");
        }

        // A still-running command projected to ["output"] keeps its handle.
        let running = json!({
            "output": "building…",
            "session_id": "run-1",
            "lifecycle_state": "running",
            "next_wait_args": {"session_id": "run-1", "action": "wait"},
            "noise": true
        });
        let projected = project_output_fields(running.clone(), &["output".to_string()]);
        assert_eq!(projected["session_id"], "run-1");
        assert_eq!(projected["lifecycle_state"], "running");
        assert_eq!(projected["next_wait_args"]["action"], "wait");
        assert!(projected.get("noise").is_none(), "{projected}");

        // Naming a sub-path of a preserved key restores the whole value:
        // `next_wait_args.action` must not truncate away its session_id.
        let projected = project_output_fields(running, &["next_wait_args.action".to_string()]);
        assert_eq!(projected["next_wait_args"], json!({"session_id": "run-1", "action": "wait"}));
    }

    #[test]
    fn named_output_metadata_stripping_is_independent_per_field() {
        let original = json!({"input": "v", "max_output_tokens": 23, "output_fields": ["id"]});
        assert_eq!(
            args_without_named_output_metadata(&original, true, false),
            json!({"input": "v", "output_fields": ["id"]})
        );
        assert_eq!(
            args_without_named_output_metadata(&original, false, true),
            json!({"input": "v", "max_output_tokens": 23})
        );
        assert_eq!(args_without_output_metadata(&original), json!({"input": "v"}));
        assert!(handler_accepts_field(Some(&json!({"properties": {"output_fields": {}}})), OUTPUT_FIELDS_FIELD));
        assert!(!handler_accepts_field(Some(&json!({"properties": {"other": {}}})), OUTPUT_FIELDS_FIELD));
    }

    #[test]
    fn output_metadata_is_removed_only_from_schema_validation_copy() {
        let original = json!({"input": "value", "max_output_tokens": 23});
        assert_eq!(args_without_output_metadata(&original), json!({"input": "value"}));
        assert_eq!(original["max_output_tokens"], 23);
    }

    #[test]
    fn handler_metadata_forwarding_requires_an_explicit_schema_field() {
        assert!(!handler_accepts_output_metadata(Some(&json!({"type": "object"}))));
        assert!(handler_accepts_output_metadata(Some(&json!({
            "type": "object",
            "properties": {"max_output_tokens": {"type": "integer"}}
        }))));
    }
}
