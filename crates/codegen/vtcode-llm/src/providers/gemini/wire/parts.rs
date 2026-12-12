//! Universal message content converted into Gemini request parts.

use super::models::{InlineData, Part};
use crate::provider::{ContentPart, Message, MessageContent};

/// Convert universal message content into Gemini request parts.
///
/// Empty text yields no part, images become inline data, and a file
/// attachment becomes a placeholder text part, because the Gemini API
/// cannot take the file reference itself.
pub fn parts_from_message_content(content: &MessageContent) -> Vec<Part> {
    match content {
        MessageContent::Text(text) => {
            if text.is_empty() {
                Vec::new()
            } else {
                vec![Part::Text { text: text.clone(), thought_signature: None }]
            }
        }
        MessageContent::Parts(parts) => {
            let mut converted = Vec::with_capacity(parts.len());
            for part in parts {
                match part {
                    ContentPart::Text { text } => {
                        if !text.is_empty() {
                            converted.push(Part::Text { text: text.clone(), thought_signature: None });
                        }
                    }
                    ContentPart::Image { data, mime_type, .. } => {
                        converted.push(Part::InlineData {
                            inline_data: InlineData { mime_type: mime_type.clone(), data: data.clone() },
                        });
                    }
                    ContentPart::File { filename, file_id, file_url, .. } => {
                        let fallback = filename
                            .clone()
                            .or_else(|| file_id.clone())
                            .or_else(|| file_url.clone())
                            .unwrap_or_else(|| "attached file".to_string());
                        converted.push(Part::Text {
                            text: format!("[File input not directly supported: {fallback}]"),
                            thought_signature: None,
                        });
                    }
                }
            }
            converted
        }
    }
}

/// Wire marker prefixing serialized preserved parts inside reasoning
/// details. One definition for both writers and readers: the prefix is
/// part of the on-the-wire format, so the copies must never drift.
pub const GEMINI_PRESERVED_PARTS_PREFIX: &str = "__vtcode_gemini_parts__:";

/// Extract preserved Gemini parts stashed in a message's reasoning details.
///
/// The details carry the prefix marker plus the serialized parts; any
/// other detail (or a malformed payload) yields `None` so callers fall
/// back to converting the visible content.
pub fn preserved_parts_from_message(message: &Message) -> Option<Vec<Part>> {
    let details = message.reasoning_details.as_ref()?;
    for detail in details {
        let Some(text) = detail.as_str() else {
            continue;
        };
        let Some(payload) = text.strip_prefix(GEMINI_PRESERVED_PARTS_PREFIX) else {
            continue;
        };
        if let Ok(parts) = serde_json::from_str::<Vec<Part>>(payload) {
            return Some(parts);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn file(filename: Option<&str>, file_id: Option<&str>, file_url: Option<&str>) -> ContentPart {
        ContentPart::File {
            content_type: "file".to_string(),
            filename: filename.map(str::to_string),
            file_id: file_id.map(str::to_string),
            file_data: None,
            file_url: file_url.map(str::to_string),
        }
    }

    /// The JSON actually sent on the wire; a serialization failure shows up as `null`.
    fn wire_json(content: &MessageContent) -> serde_json::Value {
        serde_json::to_value(parts_from_message_content(content)).unwrap_or_default()
    }

    #[test]
    fn empty_text_yields_no_parts() {
        assert!(parts_from_message_content(&MessageContent::Text(String::new())).is_empty());
    }

    #[test]
    fn text_becomes_one_text_part() {
        assert_eq!(wire_json(&MessageContent::Text("hello".to_string())), json!([{ "text": "hello" }]));
    }

    #[test]
    fn parts_keep_text_and_images_and_drop_empty_text() {
        let content = MessageContent::Parts(vec![
            ContentPart::text("look".to_string()),
            ContentPart::Image {
                data: "QUJD".to_string(),
                mime_type: "image/png".to_string(),
                content_type: "image".to_string(),
                detail: None,
                image_url: None,
            },
            ContentPart::text(String::new()),
        ]);

        assert_eq!(
            wire_json(&content),
            json!([{ "text": "look" }, { "inline_data": { "mime_type": "image/png", "data": "QUJD" } }])
        );
    }

    #[test]
    fn file_attachment_label_prefers_filename_then_id_then_url_then_generic() {
        let content = MessageContent::Parts(vec![
            file(Some("notes.txt"), Some("file_1"), Some("https://example.test/a")),
            file(None, Some("file_2"), Some("https://example.test/b")),
            file(None, None, Some("https://example.test/c")),
            file(None, None, None),
        ]);

        let texts: Vec<String> = parts_from_message_content(&content)
            .into_iter()
            .map(|part| match part {
                Part::Text { text, .. } => text,
                other => format!("unexpected part: {other:?}"),
            })
            .collect();

        assert_eq!(
            texts,
            vec![
                "[File input not directly supported: notes.txt]".to_string(),
                "[File input not directly supported: file_2]".to_string(),
                "[File input not directly supported: https://example.test/c]".to_string(),
                "[File input not directly supported: attached file]".to_string(),
            ]
        );
    }
    fn message_with_details(details: Vec<serde_json::Value>) -> Message {
        Message {
            reasoning_details: Some(details),
            ..Message::assistant("working".to_string())
        }
    }

    #[test]
    fn preserved_parts_round_trip_through_details() {
        let parts = vec![Part::Text { text: "kept".to_string(), thought_signature: None }];
        let serialized = serde_json::to_string(&parts).unwrap_or_default();
        let message = message_with_details(vec![serde_json::json!(format!(
            "{GEMINI_PRESERVED_PARTS_PREFIX}{serialized}"
        ))]);
        assert_eq!(
            serde_json::to_value(preserved_parts_from_message(&message)).unwrap_or_default(),
            serde_json::to_value(&parts).unwrap_or_default()
        );
    }

    #[test]
    fn preserved_parts_skip_unrelated_and_malformed_details() {
        let message = message_with_details(vec![
            serde_json::json!("ordinary reasoning"),
            serde_json::json!(format!("{GEMINI_PRESERVED_PARTS_PREFIX}not json")),
        ]);
        assert!(preserved_parts_from_message(&message).is_none());
        assert!(preserved_parts_from_message(&Message::assistant("x".to_string())).is_none());
    }
}
