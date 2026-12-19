use crate::tui::core_tui::types::ContentPart;

#[derive(Clone, Debug)]
pub struct InputHistoryEntry {
    pub(super) content: String,
    pub(super) elements: Vec<ContentPart>,
}

impl InputHistoryEntry {
    pub fn from_content_and_attachments(content: String, attachments: Vec<ContentPart>) -> Self {
        let mut elements = Vec::new();
        if !content.is_empty() {
            elements.push(ContentPart::text(content.clone()));
        }
        elements.extend(attachments.into_iter().filter(ContentPart::is_image));
        Self { content, elements }
    }

    /// Create an entry restored from archived history. Archived timestamps
    /// are not retained: entries carry no timestamp anymore.
    pub fn from_archived_content(content: String) -> Self {
        let elements = if content.is_empty() {
            Vec::new()
        } else {
            vec![ContentPart::text(&content)]
        };
        Self { content, elements }
    }

    #[cfg(test)]
    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn has_attachments(&self) -> bool {
        self.elements.iter().any(|part| part.is_image())
    }

    pub fn is_empty(&self) -> bool {
        self.content.trim().is_empty() && !self.has_attachments()
    }

    pub fn attachment_elements(&self) -> Vec<ContentPart> {
        self.elements.iter().filter(|part| part.is_image()).cloned().collect()
    }
}
