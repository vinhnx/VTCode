//! Host-owned result field-projection metadata shared by every tool schema.
//!
//! Split out of `lib.rs` to keep the schema root under the workspace file
//! length cap; re-exported at the crate root so call sites keep one path.

use serde_json::{Value, json};

/// Canonical JSON property name for the common result field-projection field.
///
/// Like `MAX_OUTPUT_TOKENS_FIELD`, this is host-owned trimming metadata:
/// the model names dotted result paths it wants (`["items.id", "items.title"]`)
/// and the client projects the preview instead of returning every field a
/// verbose MCP/builtin payload carries. The full result is still spooled
/// when oversized, so projection never destroys evidence.
pub const OUTPUT_FIELDS_FIELD: &str = "output_fields";
/// Maximum number of dotted paths accepted in [`OUTPUT_FIELDS_FIELD`].
pub const MAX_OUTPUT_FIELDS: usize = 32;

/// Adds the common result field-projection field to an object-shaped schema.
///
/// Mirrors `with_max_output_tokens_parameter`: an existing `output_fields`
/// property (a tool's own parameter) is preserved, and every other schema
/// constraint is untouched.
#[must_use]
pub fn with_output_fields_parameter(mut schema: Value) -> Value {
    let Some(schema_object) = schema.as_object_mut() else {
        return schema;
    };
    let properties = schema_object
        .entry("properties")
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    let Some(properties_object) = properties.as_object_mut() else {
        return schema;
    };
    let _entry = properties_object.entry(OUTPUT_FIELDS_FIELD).or_insert_with(|| {
        json!({
            "type": "array",
            "items": {"type": "string", "minLength": 1},
            "maxItems": MAX_OUTPUT_FIELDS,
            "description": "Dotted result paths to keep (e.g. \"items.id\"); other fields are dropped from the preview. Oversized output is still spooled."
        })
    });
    schema
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn output_fields_parameter_preserves_tool_owned_property() {
        let schema = with_output_fields_parameter(json!({
            "type": "object",
            "properties": {"output_fields": {"type": "string", "description": "Tool-owned meaning."}},
            "additionalProperties": false
        }));
        assert_eq!(schema["properties"]["output_fields"]["type"], json!("string"));
        assert_eq!(schema["additionalProperties"], json!(false));

        let added = with_output_fields_parameter(json!({"type": "object"}));
        assert_eq!(added["properties"]["output_fields"]["items"]["type"], json!("string"));
        // Non-object schemas pass through untouched, like the token-cap helper.
        assert_eq!(with_output_fields_parameter(json!("plain")), json!("plain"));
    }
}
