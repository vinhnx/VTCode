//! Universal message content converted into Gemini request parts.

use super::models::{InlineData, Part};
use crate::provider::{ContentPart, MessageContent};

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
}
