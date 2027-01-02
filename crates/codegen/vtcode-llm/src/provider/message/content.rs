//! Content parts and image handling for provider-neutral messages.

use super::*;

/// Detail level for image processing (DeepSeek/OpenAI `detail` field).
///
/// `Original` is retained for Gemini compatibility but not used for DeepSeek/OpenAI chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageDetail {
    #[serde(rename = "low")]
    Low,
    #[serde(rename = "high")]
    High,
    #[serde(rename = "original")]
    Original,
    #[serde(rename = "auto")]
    Auto,
}

impl ImageDetail {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::High => "high",
            Self::Original => "original",
            Self::Auto => "auto",
        }
    }
}

/// Content type for messages that can include both text and images
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ContentPart {
    Text {
        text: String,
    },
    Image {
        data: String,      // Base64 encoded image data (empty when `image_url` is used)
        mime_type: String, // MIME type (e.g., "image/png")
        #[serde(rename = "type")]
        content_type: String, // "image"
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<ImageDetail>, // DeepSeek/OpenAI detail: low|high|original|auto
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image_url: Option<String>, // External https URL alternative to base64 data
    },
    File {
        #[serde(rename = "type")]
        content_type: String, // "file" or "input_file"
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filename: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_data: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_url: Option<String>,
    },
}

impl ContentPart {
    pub fn text(text: String) -> Self {
        ContentPart::Text { text }
    }

    pub fn image(data: String, mime_type: String) -> Self {
        ContentPart::Image {
            data,
            mime_type,
            content_type: "image".to_owned(),
            detail: None,
            image_url: None,
        }
    }

    /// Validate image part invariants (MIME allowlist, size, URL limits).
    ///
    /// DeepSeek supports JPEG/PNG/GIF/WebP; other types are warned but not rejected
    /// to keep the interface open for future providers.
    pub(crate) fn validate_image(&self) -> Result<(), String> {
        match self {
            ContentPart::Image { data, mime_type, image_url, .. } => {
                if let Some(url) = image_url {
                    if url.len() > 8192 {
                        return Err(format!("image URL exceeds 8192 chars: {}", url.len()));
                    }
                    if !(url.starts_with("https://") || url.starts_with("http://")) {
                        return Err(format!("image URL must be https://: {url:?}"));
                    }
                } else {
                    if data.is_empty() || mime_type.is_empty() {
                        return Err("image data and mime_type must be non-empty for base64 images".to_owned());
                    }
                    const ALLOWED: &[&str] = &["image/jpeg", "image/png", "image/gif", "image/webp"];
                    if !ALLOWED.contains(&mime_type.as_str()) {
                        tracing::warn!(mime_type = %mime_type, "image MIME type not in DeepSeek allowlist");
                    }
                    // Rough size check: base64 string length * 3/4 ≈ decoded bytes
                    let decoded_approx = data.len() * 3 / 4;
                    if decoded_approx > 32 * 1024 * 1024 {
                        return Err(format!("image exceeds 32MiB limit: ~{} bytes", decoded_approx));
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    #[cfg(any(feature = "anthropic-api", test))]
    pub(crate) fn file_from_id(file_id: String) -> Self {
        ContentPart::File {
            content_type: "file".to_owned(),
            filename: None,
            file_id: Some(file_id),
            file_data: None,
            file_url: None,
        }
    }

    pub fn file_from_url(file_url: String) -> Self {
        ContentPart::File {
            content_type: "input_file".to_owned(),
            filename: None,
            file_id: None,
            file_data: None,
            file_url: Some(file_url),
        }
    }

    pub fn file_from_data(filename: String, file_data: String) -> Self {
        ContentPart::File {
            content_type: "input_file".to_owned(),
            filename: Some(filename),
            file_id: None,
            file_data: Some(file_data),
            file_url: None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            ContentPart::Text { text } => Some(text),
            _ => None,
        }
    }

    pub(crate) fn is_image(&self) -> bool {
        matches!(self, ContentPart::Image { .. })
    }

    #[cfg(feature = "copilot")]
    pub(crate) fn is_file(&self) -> bool {
        matches!(self, ContentPart::File { .. })
    }
}
