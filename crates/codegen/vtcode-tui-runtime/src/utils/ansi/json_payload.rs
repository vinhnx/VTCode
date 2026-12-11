//! Collapse policy for oversized JSON tool output.

use super::*;

use crate::ui::tui::InlineMessageKind;
use crate::utils::transcript;
use anyhow::Result;

pub(super) const INLINE_JSON_COLLAPSE_BYTES: usize = 50_000;
pub(super) const INLINE_JSON_COLLAPSE_LINES: usize = 200;

pub(super) struct LargeJsonPayload<'a> {
    text: &'a str,
    line_count: usize,
}

impl InlineSink {
    pub(super) fn detect_large_json_payload<'a>(
        kind: InlineMessageKind,
        text: &'a str,
    ) -> Option<LargeJsonPayload<'a>> {
        if !matches!(kind, InlineMessageKind::Tool | InlineMessageKind::Pty) {
            return None;
        }

        let candidate = Self::unwrap_single_fenced_block(text).unwrap_or(text);
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            return None;
        }

        if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
            return None;
        }
        if !(trimmed.ends_with('}') || trimmed.ends_with(']')) {
            return None;
        }

        let line_count = Self::count_lines(candidate);
        if candidate.len() < INLINE_JSON_COLLAPSE_BYTES && line_count < INLINE_JSON_COLLAPSE_LINES {
            return None;
        }

        Some(LargeJsonPayload { text: candidate, line_count })
    }

    pub(super) fn emit_large_json_payload(
        &mut self,
        payload: LargeJsonPayload<'_>,
        indent: &str,
        kind: InlineMessageKind,
        record_transcript: bool,
    ) -> Result<()> {
        let full_text = if !indent.is_empty() {
            Self::indent_multiline(payload.text, indent)
        } else {
            payload.text.to_string()
        };
        if record_transcript {
            transcript::append(&full_text);
        }
        self.handle.append_pasted_message(kind, full_text, payload.line_count);
        Ok(())
    }
}
