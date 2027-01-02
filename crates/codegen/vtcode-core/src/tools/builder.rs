//! Builder for the JSON results of the file tools.

use serde_json::{Map, Value, json};

/// A successful tool result: top-level fields plus optional `metadata.data`.
#[must_use = "build the response before discarding the builder"]
#[derive(Default)]
pub struct ToolResponseBuilder {
    fields: Map<String, Value>,
    explicit: Vec<String>,
    data: Map<String, Value>,
}

impl ToolResponseBuilder {
    /// Set a user-friendly status message
    pub(crate) fn message(mut self, message: impl Into<String>) -> Self {
        self.fields.insert("message".to_string(), Value::String(message.into()));
        self
    }

    /// Set the main content
    pub(crate) fn content(mut self, content: impl Into<String>) -> Self {
        self.fields.insert("content".to_string(), Value::String(content.into()));
        self
    }

    /// Add structured data to the metadata
    pub(crate) fn data(mut self, key: impl Into<String>, value: Value) -> Self {
        self.data.insert(key.into(), value);
        self
    }

    /// Add a custom top-level field to the final JSON response
    pub(crate) fn field(mut self, key: impl Into<String>, value: Value) -> Self {
        let key = key.into();
        self.fields.insert(key.clone(), value);
        self.explicit.push(key);
        self
    }

    #[must_use]
    pub(crate) fn build_json(mut self) -> Value {
        // Keys already surfaced with `.field()` stay top-level only: a copy inside `metadata.data` would
        // re-serialize the same values on every tool result. A `.data()` entry that shares a name with
        // `message` or `content` is different information and survives.
        for key in &self.explicit {
            self.data.remove(key);
        }
        let mut response = json!({"success": true, "status": "success"});
        if let Some(object) = response.as_object_mut() {
            if !self.data.is_empty() {
                object.insert("metadata".to_string(), json!({"data": self.data}));
            }
            object.extend(self.fields);
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::ToolResponseBuilder;
    use serde_json::json;

    #[test]
    fn build_json_keeps_metadata_only_keys_and_deduplicates_field_keys() {
        let value = ToolResponseBuilder::default()
            .field("content_kind", json!("text"))
            .field("encoding", json!("utf8"))
            .data("content_kind", json!("text"))
            .data("encoding", json!("utf8"))
            .data("size_bytes", json!(1024))
            .build_json();

        // Duplicated keys stay top-level only; metadata-only keys survive.
        assert_eq!(value["content_kind"], json!("text"));
        assert_eq!(value["encoding"], json!("utf8"));
        assert_eq!(value["metadata"]["data"]["size_bytes"], json!(1024));
        assert!(value["metadata"]["data"].get("content_kind").is_none());
        assert!(value["metadata"]["data"].get("encoding").is_none());
    }

    #[test]
    fn build_json_omits_metadata_object_when_all_data_keys_are_duplicates() {
        let value = ToolResponseBuilder::default()
            .field("content_kind", json!("text"))
            .data("content_kind", json!("text"))
            .build_json();

        assert_eq!(value["content_kind"], json!("text"));
        assert!(value.get("metadata").is_none());
    }

    #[test]
    fn build_json_keeps_data_keys_colliding_with_structural_names() {
        // A `.data()` entry must not vanish because it shares a name with a
        // builder-structural key; only explicit `.field()` twins dedup.
        let value = ToolResponseBuilder::default()
            .message("done")
            .field("kind", json!("top"))
            .data("message", json!("from data"))
            .data("kind", json!("from data"))
            .build_json();

        assert_eq!(value["message"], json!("done"));
        assert_eq!(value["kind"], json!("top"));
        assert_eq!(value["metadata"]["data"]["message"], json!("from data"));
        assert!(value["metadata"]["data"].get("kind").is_none());
    }
}
