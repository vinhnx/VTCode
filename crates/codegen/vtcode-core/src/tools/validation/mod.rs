pub mod commands;
pub mod paths;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use jsonschema::ValidationError;
use jsonschema::error::{TypeKind, ValidationErrorKind};
use serde_json::Value;

/// Whether a branch schema itself admits `null` via its declared `type`.
fn branch_type_allows_null(schema: &Value) -> bool {
    match schema.get("type") {
        Some(Value::String(schema_type)) => schema_type == "null",
        Some(Value::Array(types)) => types.iter().any(|schema_type| schema_type.as_str() == Some("null")),
        _ => false,
    }
}

/// Whether `schema` positively forbids `null`.
///
/// True only when a non-null `type` is declared (single, or an array with no
/// `"null"` entry) and no `anyOf`/`oneOf` branch, `enum` entry, or `const`
/// admits `null`. Schemas without a declared type stay conservative: a
/// missing `type` admits any JSON value, including `null`, so the value is
/// kept untouched.
pub(crate) fn schema_forbids_null(schema: &Value) -> bool {
    // `$ref`/`allOf`/`$defs` at any depth can hide a nullable definition
    // this shallow scan cannot see; stay conservative and keep explicit
    // nulls (they may mean "clear") rather than deleting them.
    fn contains_opaque_refs(value: &Value) -> bool {
        match value {
            Value::Object(map) => {
                map.keys().any(|key| matches!(key.as_str(), "$ref" | "allOf" | "$defs"))
                    || map.values().any(contains_opaque_refs)
            }
            Value::Array(items) => items.iter().any(contains_opaque_refs),
            _ => false,
        }
    }
    if contains_opaque_refs(schema) {
        return false;
    }
    if schema
        .get("enum")
        .and_then(Value::as_array)
        .is_some_and(|options| options.iter().any(Value::is_null))
    {
        return false;
    }
    if schema.get("const").is_some_and(Value::is_null) {
        return false;
    }
    let type_forbids_null = match schema.get("type") {
        Some(Value::String(schema_type)) => schema_type != "null",
        Some(Value::Array(types)) => {
            let declared: Vec<&str> = types.iter().filter_map(Value::as_str).collect();
            !declared.is_empty() && declared.iter().all(|schema_type| *schema_type != "null")
        }
        _ => return false,
    };
    let combinator_allows_null = ["anyOf", "oneOf"].iter().any(|keyword| {
        schema
            .get(*keyword)
            .and_then(Value::as_array)
            .is_some_and(|branches| branches.iter().any(branch_type_allows_null))
    });
    type_forbids_null && !combinator_allows_null
}

/// Upper bound on cached compiled validators. Tool schemas are static per
/// registration (plus the two planning-sensitive task-tracker shapes), so
/// the working set is small; the bound only guards against unbounded growth
/// from dynamically generated schemas.
const MAX_CACHED_VALIDATORS: usize = 256;

/// Compiled-validator cache keyed by the serialized schema.
///
/// Preflight runs on every model tool call, and recompiling the JSON Schema
/// graph per call dominates validation cost for the common case of distinct
/// arguments against a stable schema. Invalid schemas are never cached:
/// compilation errors recompute each time so the caller still surfaces the
/// schema error. A poisoned lock degrades to uncached compilation rather
/// than failing validation.
pub(crate) fn validator_for_cached(schema: &Value) -> Result<Arc<jsonschema::Validator>, ValidationError<'static>> {
    static VALIDATOR_CACHE: OnceLock<RwLock<HashMap<String, Arc<jsonschema::Validator>>>> = OnceLock::new();
    let cache = VALIDATOR_CACHE.get_or_init(|| RwLock::new(HashMap::new()));

    // `Value` serialization is infallible in practice; on the unexpected
    // error path, compile without caching instead of keying on a fallback.
    let Ok(key) = serde_json::to_string(schema) else {
        return jsonschema::validator_for(schema).map(Arc::new);
    };

    if let Ok(readable) = cache.read()
        && let Some(cached) = readable.get(&key)
    {
        return Ok(cached.clone());
    }

    let compiled = Arc::new(jsonschema::validator_for(schema)?);
    if let Ok(mut writable) = cache.write() {
        if writable.len() >= MAX_CACHED_VALIDATORS && !writable.contains_key(&key) {
            // Evict one arbitrary entry instead of flushing the whole cache:
            // the static tool schemas stay hot, and a flood of one-off
            // schemas only churns a single slot.
            if let Some(evict) = writable.keys().next().cloned() {
                writable.remove(&evict);
            }
        }
        writable.insert(key, compiled.clone());
    }
    Ok(compiled)
}

/// Extract a condensed representation of a JSON Schema for error hints.
///
/// Returns a JSON object with:
/// - `required`: array of required field names
/// - `properties`: object mapping field name -> its declared `type` (or `"any"` if absent)
///   with enum choices and numeric bounds included when present
///
/// This is intentionally compact so it can be included in validation error
/// payloads without bloating the context.
pub(crate) fn condensed_schema_hint(schema: &Value) -> Option<Value> {
    let properties = schema.get("properties").and_then(Value::as_object)?;
    let required: Vec<Value> = schema.get("required").and_then(Value::as_array).cloned().unwrap_or_default();

    let mut prop_types = serde_json::Map::new();
    for (name, def) in properties {
        let type_str = def.get("type").and_then(Value::as_str).unwrap_or("any").to_string();
        // Surface enum options inline (e.g. "string(grep|glob|list)") so a
        // model that passed an invalid value can self-correct instead of
        // retrying blind with the same malformed arguments.
        let mut rendered = match def.get("enum").and_then(Value::as_array) {
            Some(options) if !options.is_empty() => {
                let joined = options
                    .iter()
                    .map(|option| match option {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join("|");
                format!("{type_str}({joined})")
            }
            _ => type_str,
        };

        let bounds = [
            ("min", def.get("minimum")),
            ("max", def.get("maximum")),
            ("exclusive_min", def.get("exclusiveMinimum").filter(|value| value.is_number())),
            ("exclusive_max", def.get("exclusiveMaximum").filter(|value| value.is_number())),
            ("multiple_of", def.get("multipleOf")),
            ("min_length", def.get("minLength")),
            ("max_length", def.get("maxLength")),
            ("min_items", def.get("minItems")),
            ("max_items", def.get("maxItems")),
        ]
        .into_iter()
        .filter_map(|(label, value)| value.map(|value| format!("{label}={value}")))
        .collect::<Vec<_>>();
        if !bounds.is_empty() {
            if rendered.ends_with(')') {
                rendered.pop();
                rendered.push(',');
            } else {
                rendered.push('(');
            }
            rendered.push_str(&bounds.join(","));
            rendered.push(')');
        }
        prop_types.insert(name.clone(), Value::String(rendered));
    }

    Some(serde_json::json!({
        "required": required,
        "properties": prop_types,
    }))
}

/// Render a `jsonschema` validation failure into a model-actionable message.
///
/// The default jsonschema error only quotes the offending *value*
/// (e.g. `"content" is not one of "github", "sarif" ...`), which hides which
/// field was wrong and led agents to retry the same malformed call blindly for
/// many turns. This prefixes the failure with its JSON-pointer path and, for
/// enum/const/type failures, lists the accepted values so the model can
/// self-correct in a single pass instead of retrying the malformed call.
pub(crate) fn describe_jsonschema_error(err: &ValidationError<'_>) -> String {
    let path = err.instance_path().to_string();
    let path_label = if path.is_empty() { "(root)".to_string() } else { path };
    let schema_path = err.schema_path().to_string();
    let value = err.instance();
    let raw_value_str = match &**value {
        Value::String(s) => format!("\"{s}\""),
        other => other.to_string(),
    };
    let value_str = truncate_for_error(&raw_value_str, 500);
    match err.kind() {
        ValidationErrorKind::Enum { options } => {
            let opts = options
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .map(|v| match v {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            format!("field '{path_label}' value {value_str} is not one of the allowed enum: [{opts}]")
        }
        ValidationErrorKind::Constant { expected_value } => {
            format!("field '{path_label}' value {value_str} must equal the required const {expected_value}")
        }
        ValidationErrorKind::Type { kind } => {
            let expected = match kind {
                TypeKind::Single(t) => t.to_string(),
                TypeKind::Multiple(set) => format!("{set:?}"),
            };
            format!("field '{path_label}' has wrong type: expected {expected}, got {value_str}")
        }
        ValidationErrorKind::Required { property } => {
            let name = match property {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            format!("field '{path_label}' missing required property '{name}' (schema {schema_path})")
        }
        ValidationErrorKind::AdditionalProperties { unexpected } => {
            format!("unexpected field(s) {unexpected:?} not allowed by the schema (did you use the right field name?)")
        }
        ValidationErrorKind::Not { schema } => {
            let forbidden = forbidden_properties_from_not_schema(schema);
            if forbidden.is_empty() {
                let schema_str = truncate_for_error(&schema.to_string(), 300);
                format!(
                    "field '{path_label}' value {value_str} is forbidden by schema {schema_path} (not {schema_str}); remove the forbidden field(s) and retry"
                )
            } else {
                let present = present_forbidden_fields(value, &forbidden);
                let offending = if present.is_empty() { forbidden.clone() } else { present };
                format!(
                    "field '{path_label}' must not include {offending:?} for this action (schema {schema_path} forbids them); remove {offending:?} and retry"
                )
            }
        }
        ValidationErrorKind::AnyOf { context } => {
            describe_combinator_error(&path_label, &schema_path, "anyOf", context)
        }
        ValidationErrorKind::OneOfNotValid { context } => {
            describe_combinator_error(&path_label, &schema_path, "oneOf", context)
        }
        ValidationErrorKind::OneOfMultipleValid { context } => {
            let _ = context;
            format!(
                "field '{path_label}' value {value_str} matches more than one allowed shape (schema {schema_path} oneOf); make the call match exactly one variant"
            )
        }
        ValidationErrorKind::FalseSchema => {
            format!("field '{path_label}' value {value_str} is not allowed here (schema {schema_path} disallows it)")
        }
        ValidationErrorKind::Minimum { limit } => {
            format!(
                "field '{path_label}' value {value_str} is below the minimum of {limit} (schema {schema_path}); increase it and retry"
            )
        }
        ValidationErrorKind::Maximum { limit } => {
            format!(
                "field '{path_label}' value {value_str} is above the maximum of {limit} (schema {schema_path}); decrease it and retry"
            )
        }
        ValidationErrorKind::ExclusiveMinimum { limit } => {
            format!(
                "field '{path_label}' value {value_str} must be greater than the exclusive minimum of {limit} (schema {schema_path}); increase it and retry"
            )
        }
        ValidationErrorKind::ExclusiveMaximum { limit } => {
            format!(
                "field '{path_label}' value {value_str} must be less than the exclusive maximum of {limit} (schema {schema_path}); decrease it and retry"
            )
        }
        ValidationErrorKind::MultipleOf { multiple_of } => {
            format!(
                "field '{path_label}' value {value_str} must be a multiple of {multiple_of} (schema {schema_path}); adjust it and retry"
            )
        }
        ValidationErrorKind::MinLength { limit } => {
            format!(
                "field '{path_label}' value {value_str} must have at least {limit} characters (schema {schema_path}); lengthen it and retry"
            )
        }
        ValidationErrorKind::MaxLength { limit } => {
            format!(
                "field '{path_label}' value {value_str} must have at most {limit} characters (schema {schema_path}); shorten it and retry"
            )
        }
        ValidationErrorKind::MinItems { limit } => {
            format!(
                "field '{path_label}' must contain at least {limit} items (schema {schema_path}); add more items and retry"
            )
        }
        ValidationErrorKind::MaxItems { limit } => {
            format!(
                "field '{path_label}' must contain at most {limit} items (schema {schema_path}); remove items and retry"
            )
        }
        ValidationErrorKind::UniqueItems => {
            format!(
                "field '{path_label}' must not contain duplicate items (schema {schema_path}); remove duplicates and retry"
            )
        }
        ValidationErrorKind::Pattern { pattern } => {
            let pattern = truncate_for_error(pattern, 200);
            format!(
                "field '{path_label}' value {value_str} does not match the required pattern '{pattern}' (schema {schema_path}); fix the format and retry"
            )
        }
        _ => {
            // Fall back to the validator's own message plus the schema location
            // so conditional (`if`/`then`/`not`) failures don't collapse to a
            // bare value dump. Truncate to keep large objects out of context.
            let detail = truncate_for_error(&err.to_string(), 500);
            if schema_path.is_empty() {
                format!("field '{path_label}' failed validation: {detail}")
            } else {
                format!("field '{path_label}' failed validation (schema {schema_path}): {detail}")
            }
        }
    }
}

fn truncate_for_error(raw: &str, limit: usize) -> String {
    vtcode_commons::formatting::truncate_byte_budget(raw, limit, "…")
}

fn forbidden_properties_from_not_schema(schema: &Value) -> Vec<String> {
    // Only `required` (direct or inside anyOf/oneOf/allOf branches) forbids
    // presence. A bare `properties` entry without `required` does not forbid
    // the key, so it must not be reported as forbidden.
    let mut out = Vec::new();
    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        for entry in required {
            if let Some(name) = entry.as_str() {
                out.push(name.to_string());
            }
        }
    }
    for key in ["anyOf", "oneOf", "allOf"] {
        if let Some(branches) = schema.get(key).and_then(Value::as_array) {
            for branch in branches {
                for name in forbidden_properties_from_not_schema(branch) {
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
            }
        }
    }
    out
}

fn present_forbidden_fields(instance: &Value, forbidden: &[String]) -> Vec<String> {
    let Some(map) = instance.as_object() else {
        return Vec::new();
    };
    forbidden.iter().filter(|name| map.contains_key(*name)).cloned().collect()
}

fn describe_combinator_error(
    path_label: &str,
    schema_path: &str,
    keyword: &str,
    context: &[Vec<ValidationError<'static>>],
) -> String {
    // Label branches so the model can tell variants apart, and render inner
    // errors through the same path-aware describer (one level only: nested
    // combinators fall back to their Display to avoid exponential expansion).
    let mut variants: Vec<String> = Vec::new();
    for (idx, branch) in context.iter().take(3).enumerate() {
        let mut parts: Vec<String> = Vec::new();
        for error in branch.iter().take(2) {
            let rendered = match error.kind() {
                ValidationErrorKind::AnyOf { .. }
                | ValidationErrorKind::OneOfNotValid { .. }
                | ValidationErrorKind::OneOfMultipleValid { .. } => truncate_for_error(&error.to_string(), 300),
                _ => truncate_for_error(&describe_jsonschema_error(error), 300),
            };
            parts.push(rendered);
        }
        if parts.is_empty() {
            continue;
        }
        variants.push(format!("variant {}: {}", idx + 1, parts.join(" + ")));
    }
    if variants.is_empty() {
        format!(
            "field '{path_label}' does not match any allowed shape (schema {schema_path} {keyword}); adjust the arguments to match one variant and retry"
        )
    } else {
        format!(
            "field '{path_label}' does not match any allowed shape (schema {schema_path} {keyword}): {}",
            variants.join(" | ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn enum_error_names_field_and_valid_options() {
        let schema = json!({
            "type": "object",
            "properties": {
                "format": {"type": "string", "enum": ["github", "sarif", "files_with_matches", "count"]}
            }
        });
        let instance = json!({ "format": "content" });
        let error = jsonschema::validate(&schema, &instance).unwrap_err();
        let msg = describe_jsonschema_error(&error);
        assert!(msg.contains("field '/format'"), "msg was: {msg}");
        assert!(msg.contains("\"content\""), "msg was: {msg}");
        assert!(msg.contains("github, sarif, files_with_matches, count"), "msg was: {msg}");
    }

    #[test]
    fn multiple_errors_are_described_independently() {
        // A single invalid call can violate several schema constraints at once.
        // Each failure must be describable on its own so a caller can join them
        // into one self-correction message.
        let schema = json!({
            "type": "object",
            "required": ["action", "format"],
            "properties": {
                "action": {"type": "string"},
                "format": {"type": "string", "enum": ["github", "sarif"]}
            }
        });
        let instance = json!({ "format": "content" });
        let validator = jsonschema::validator_for(&schema).expect("schema is valid");
        let errors: Vec<_> = validator.iter_errors(&instance).collect();
        assert!(errors.len() >= 2, "expected both missing-action and bad-format errors, got {}", errors.len());
        let messages: Vec<String> = errors.iter().map(describe_jsonschema_error).collect();
        assert!(messages.iter().any(|m| m.contains("missing required property 'action'")));
        assert!(
            messages
                .iter()
                .any(|m| m.contains("field '/format'") && m.contains("\"content\""))
        );
    }

    #[test]
    fn missing_required_names_property() {
        let schema = json!({
            "type": "object",
            "required": ["action"],
            "properties": { "action": {"type": "string"} }
        });
        let instance = json!({});
        let error = jsonschema::validate(&schema, &instance).unwrap_err();
        let msg = describe_jsonschema_error(&error);
        assert!(msg.contains("missing required property 'action'"), "msg was: {msg}");
    }

    #[test]
    fn numeric_bounds_are_included_in_schema_hint() {
        let schema = json!({
            "type": "object",
            "properties": {
                "max_results": {"type": "integer", "minimum": 1, "maximum": 100}
            }
        });

        let hint = condensed_schema_hint(&schema).expect("object schema should produce a hint");
        assert_eq!(hint["properties"]["max_results"], "integer(min=1,max=100)");
    }

    #[test]
    fn not_error_names_forbidden_fields_and_schema_path() {
        let schema = json!({
            "type": "object",
            "properties": {
                "action": {"type": "string"},
                "index": {"type": "integer"},
                "index_path": {"type": "string"}
            },
            "required": ["action"],
            "allOf": [
                {
                    "if": {"properties": {"action": {"const": "create"}}, "required": ["action"]},
                    "then": {"not": {"anyOf": [{"required": ["index"]}, {"required": ["index_path"]}]}}
                }
            ]
        });
        let instance = json!({"action": "create", "title": "README plan", "index": 1, "index_path": "1"});
        let validator = jsonschema::validator_for(&schema).expect("schema is valid");
        let errors: Vec<_> = validator.iter_errors(&instance).collect();
        assert!(!errors.is_empty(), "expected a not-violation");
        let messages: Vec<String> = errors.iter().map(describe_jsonschema_error).collect();
        let combined = messages.join("; ");
        assert!(combined.contains("must not include"), "msg was: {combined}");
        assert!(combined.contains("index"), "msg was: {combined}");
        assert!(
            !combined.contains("failed validation: {\"action\""),
            "should not dump the whole object, got: {combined}"
        );
    }

    #[test]
    fn fallback_includes_schema_path_instead_of_bare_dump() {
        let schema = json!({
            "type": "object",
            "properties": {"name": {"type": "string", "minLength": 5}}
        });
        let instance = json!({"name": "abc"});
        let validator = jsonschema::validator_for(&schema).expect("schema is valid");
        let errors: Vec<_> = validator.iter_errors(&instance).collect();
        assert!(!errors.is_empty());
        let msg = describe_jsonschema_error(&errors[0]);
        assert!(msg.contains("field '"), "msg was: {msg}");
        assert!(msg.contains("/properties/name"), "msg was: {msg}");
    }

    #[test]
    fn required_error_includes_instance_and_schema_location() {
        let schema = json!({
            "type": "object",
            "properties": {
                "items": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {"description": {"type": "string"}},
                        "required": ["description"]
                    }
                }
            },
            "required": ["items"]
        });
        // Asymmetric: first element valid, second missing description.
        let instance = json!({"items": [{"description": "ok"}, {"status": "completed"}]});
        let validator = jsonschema::validator_for(&schema).expect("schema is valid");
        let errors: Vec<_> = validator.iter_errors(&instance).collect();
        assert!(!errors.is_empty(), "expected a nested required violation");
        let combined = errors.iter().map(describe_jsonschema_error).collect::<Vec<_>>().join("; ");
        assert!(combined.contains("missing required property 'description'"), "msg was: {combined}");
        assert!(combined.contains("/items/1"), "msg was: {combined}");
    }

    #[test]
    fn combinator_error_labels_variants() {
        let schema = json!({
            "type": "object",
            "properties": {"action": {"type": "string"}},
            "required": ["action"],
            "allOf": [
                {
                    "if": {"properties": {"action": {"const": "update"}}, "required": ["action"]},
                    "then": {
                        "anyOf": [
                            {"required": ["index"]},
                            {"required": ["index_path"]}
                        ]
                    }
                }
            ]
        });
        let instance = json!({"action": "update"});
        let validator = jsonschema::validator_for(&schema).expect("schema is valid");
        let errors: Vec<_> = validator.iter_errors(&instance).collect();
        assert!(!errors.is_empty(), "expected an anyOf violation");
        let combined = errors.iter().map(describe_jsonschema_error).collect::<Vec<_>>().join("; ");
        assert!(combined.contains("does not match any allowed shape"), "msg was: {combined}");
        assert!(combined.contains("variant 1"), "msg was: {combined}");
    }

    #[test]
    fn length_and_array_bounds_are_included_in_schema_hint() {
        let schema = json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "minLength": 2, "maxLength": 8},
                "tags": {"type": "array", "minItems": 1, "maxItems": 3},
                "score": {"type": "number", "exclusiveMinimum": 0, "exclusiveMaximum": 10, "multipleOf": 0.5}
            }
        });

        let hint = condensed_schema_hint(&schema).expect("object schema should produce a hint");
        let name = hint["properties"]["name"].as_str().expect("name hint is a string");
        assert!(name.contains("min_length=2"), "name hint was: {name}");
        assert!(name.contains("max_length=8"), "name hint was: {name}");
        let tags = hint["properties"]["tags"].as_str().expect("tags hint is a string");
        assert!(tags.contains("min_items=1"), "tags hint was: {tags}");
        assert!(tags.contains("max_items=3"), "tags hint was: {tags}");
        let score = hint["properties"]["score"].as_str().expect("score hint is a string");
        assert!(score.contains("exclusive_min=0"), "score hint was: {score}");
        assert!(score.contains("exclusive_max=10"), "score hint was: {score}");
        assert!(score.contains("multiple_of=0.5"), "score hint was: {score}");
    }

    #[test]
    fn bounds_unique_and_pattern_errors_name_field_and_limit() {
        let schema = json!({
            "type": "object",
            "properties": {
                "count": {"type": "integer", "minimum": 2, "maximum": 5},
                "tags": {"type": "array", "minItems": 2, "uniqueItems": true},
                "code": {"type": "string", "pattern": "^[A-Z]+$"}
            }
        });
        let validator = jsonschema::validator_for(&schema).expect("schema is valid");
        let describe_first = |instance: &Value| {
            validator
                .iter_errors(instance)
                .next()
                .map(|error| describe_jsonschema_error(&error))
                .expect("instance must violate the schema")
        };

        let below = describe_first(&json!({"count": 1}));
        assert!(below.contains("field '/count'"), "msg was: {below}");
        assert!(below.contains("below the minimum of 2"), "msg was: {below}");

        let above = describe_first(&json!({"count": 9}));
        assert!(above.contains("field '/count'"), "msg was: {above}");
        assert!(above.contains("above the maximum of 5"), "msg was: {above}");

        let too_few = describe_first(&json!({"tags": ["a"]}));
        assert!(too_few.contains("field '/tags'"), "msg was: {too_few}");
        assert!(too_few.contains("at least 2 items"), "msg was: {too_few}");

        let duplicates = describe_first(&json!({"tags": ["a", "a"]}));
        assert!(duplicates.contains("duplicate"), "msg was: {duplicates}");

        let pattern = describe_first(&json!({"code": "abc"}));
        assert!(pattern.contains("field '/code'"), "msg was: {pattern}");
        assert!(pattern.contains("^[A-Z]+$"), "msg was: {pattern}");
    }

    #[test]
    fn schema_forbids_null_truth_table() {
        assert!(schema_forbids_null(&json!({"type": "integer"})));
        assert!(schema_forbids_null(&json!({"type": ["integer", "string"]})));
        assert!(!schema_forbids_null(&json!({"type": "null"})));
        assert!(!schema_forbids_null(&json!({"type": ["integer", "null"]})));
        assert!(!schema_forbids_null(&json!({})));
        assert!(!schema_forbids_null(&json!({"minimum": 1})));
        assert!(!schema_forbids_null(&json!({"type": "string", "enum": ["a", null]})));
        assert!(!schema_forbids_null(&json!({"type": "integer", "anyOf": [{"type": "null"}]})));
        assert!(!schema_forbids_null(&json!({"type": "integer", "const": null})));
    }

    #[test]
    fn validator_cache_reuses_compiled_validator_for_equal_schemas() {
        let schema = json!({"type": "object", "properties": {"n": {"type": "integer", "minimum": 1}}});
        let first = validator_for_cached(&schema).expect("valid schema compiles");
        let second = validator_for_cached(&schema.clone()).expect("equal schema hits the cache");
        assert!(Arc::ptr_eq(&first, &second), "equal schemas must share one compiled validator");

        let other_schema = json!({"type": "object", "properties": {"s": {"type": "string"}}});
        let other = validator_for_cached(&other_schema).expect("distinct valid schema compiles");
        assert!(!Arc::ptr_eq(&first, &other), "distinct schemas must not share a validator");

        let invalid = json!({"type": "object", "properties": {"n": {"type": "bogus-type"}}});
        assert!(validator_for_cached(&invalid).is_err(), "invalid schemas must error, not cache");
        assert!(validator_for_cached(&invalid).is_err(), "invalid schemas must error on every call");
    }

    #[test]
    fn validator_cache_stays_functional_past_capacity() {
        let mut last_schema = json!({"type": "object"});
        for index in 0..(MAX_CACHED_VALIDATORS + 8) {
            last_schema = json!({
                "type": "object",
                "properties": {format!("n{index}"): {"type": "integer"}},
            });
            assert!(validator_for_cached(&last_schema).is_ok(), "schema {index} must compile past capacity");
        }
        let last = validator_for_cached(&last_schema).expect("most recent schema compiles");
        let again = validator_for_cached(&last_schema.clone()).expect("most recent schema hits the cache");
        assert!(Arc::ptr_eq(&last, &again), "eviction must keep the bounded cache usable");
    }
}
