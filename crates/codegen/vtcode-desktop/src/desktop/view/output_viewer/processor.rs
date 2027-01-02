//! Captured output as display pages: terminal escapes stripped, and the
//! structured-result envelope replaced by its readable form.

use crate::desktop::output_sections::{STRUCTURED_OUTPUT_MARKER, human_output_text};
use vtcode_commons::ansi::AnsiStripStream;

const VIEWER_PAGE_BYTES: usize = 16 * 1024;
const LEGACY_MARKER: &str = "Structured result with fields:";

#[derive(Default)]
pub(super) struct OutputProcessor {
    ansi: AnsiStripStream,
    /// Enough preceding input to recognize a marker crossing a source boundary.
    marker_tail: String,
    bytes_seen: usize,
    pub(super) requires_projection: bool,
}

impl OutputProcessor {
    fn observe_metadata(&mut self, text: &str) {
        let keep = STRUCTURED_OUTPUT_MARKER.len().max(LEGACY_MARKER.len()) + 1;
        let prefix_end = text.floor_char_boundary(keep.min(text.len()));
        let mut probe = String::with_capacity(self.marker_tail.len() + prefix_end);
        probe.push_str(&self.marker_tail);
        probe.push_str(text.split_at(prefix_end).0);
        let probe_start = self.bytes_seen.saturating_sub(self.marker_tail.len());
        let structured = probe.match_indices(STRUCTURED_OUTPUT_MARKER).any(|(index, _)| {
            (index == 0 && probe_start == 0) || (index > 0 && probe.as_bytes().get(index - 1) == Some(&b'\n'))
        }) || text.match_indices(STRUCTURED_OUTPUT_MARKER).any(|(index, _)| {
            if index == 0 {
                self.bytes_seen == 0 || self.marker_tail.ends_with('\n')
            } else {
                text.as_bytes().get(index - 1) == Some(&b'\n')
            }
        });
        let legacy = probe_start == 0 && probe.starts_with(LEGACY_MARKER);
        self.bytes_seen = self.bytes_seen.saturating_add(text.len());
        if text.len() >= keep {
            let start = text.ceil_char_boundary(text.len() - keep);
            self.marker_tail.clear();
            self.marker_tail.push_str(text.split_at(start).1);
        } else {
            self.marker_tail.push_str(text);
            let start = self.marker_tail.ceil_char_boundary(self.marker_tail.len().saturating_sub(keep));
            drop(self.marker_tail.drain(..start));
        }
        self.requires_projection |= structured || legacy;
    }

    pub(super) fn append(&mut self, chunks: &[gpui_kit::SharedString]) -> Vec<gpui_kit::SharedString> {
        let mut pages = Vec::new();
        for chunk in chunks {
            let mut start = 0;
            while start < chunk.len() {
                let end = chunk.floor_char_boundary((start + VIEWER_PAGE_BYTES).min(chunk.len()));
                let part = chunk.split_at(start).1.split_at(end - start).0;
                self.observe_metadata(part);
                pages.push(self.ansi.strip_chunk(part).into());
                start = end;
            }
        }
        pages
    }

    /// End of capture: release what the stripper still holds, so a dangling
    /// escape does not take the line break it executed with it.
    pub(super) fn finish(&mut self) -> String {
        self.ansi.finish()
    }
}

/// Add `more` where `pages` end. Live output arrives a few lines at a time,
/// which must fill the last page rather than each start one.
pub(super) fn join_pages(pages: &mut Vec<gpui_kit::SharedString>, more: Vec<gpui_kit::SharedString>) {
    for page in more {
        match pages.last_mut() {
            Some(last) if last.len() + page.len() <= VIEWER_PAGE_BYTES => *last = format!("{last}{page}").into(),
            _ => pages.push(page),
        }
    }
}

/// Reuse the canonical human projection on the joined raw capture whenever
/// a possible metadata marker is present. Parsing the joined input is
/// necessary because the marker and JSON can cross arbitrary page boundaries.
pub(super) fn output_pages(chunks: &[gpui_kit::SharedString]) -> Vec<gpui_kit::SharedString> {
    let raw = chunks.iter().map(gpui::SharedString::as_str).collect::<String>();
    let human = human_output_text(&raw);
    let mut processor = OutputProcessor::default();
    let mut pages = processor.append(&[human.into()]);
    let held = processor.finish();
    if !held.is_empty() {
        join_pages(&mut pages, vec![held.into()]);
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_output_fills_the_last_page_before_starting_another() {
        let mut pages = vec!["a".repeat(VIEWER_PAGE_BYTES - 1).into()];
        join_pages(&mut pages, vec!["b".into(), "c".into(), "d".into()]);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages.first().map(|page| page.len()), Some(VIEWER_PAGE_BYTES));
        assert_eq!(pages.last().map(gpui::SharedString::as_str), Some("cd"));
    }

    #[test]
    fn structured_projection_crosses_source_and_display_pages() {
        let leading = format!("{}界\n", "x".repeat(VIEWER_PAGE_BYTES - 5));
        let chunks = vec![
            format!("{leading}Struct").into(),
            "ured output:\n{\"backend\":\"private\",\"spool_".into(),
            "note\":\"kept note\",\"preview\":\"hidden\"}\ntrailing \u{1b}[3".into(),
            "1mred\u{1b}[0m\n".into(),
        ];
        let pages = output_pages(&chunks);
        assert!(pages.iter().all(|page| page.len() <= VIEWER_PAGE_BYTES));
        assert_eq!(
            pages.iter().map(gpui::SharedString::as_str).collect::<String>(),
            format!("{}界\nkept note\ntrailing red", "x".repeat(VIEWER_PAGE_BYTES - 5))
        );
    }
    #[test]
    fn projection_keeps_invalid_and_midline_markers_and_strips_legacy_prefix() {
        let cases = [
            (
                vec!["prefix Structured out", "put:\n{\"hidden\":true}"],
                "prefix Structured output:\n{\"hidden\":true}",
            ),
            (vec!["before\nStructured out", "put:\n{\"broken\":"], "before\nStructured output:\n{\"broken\":"),
            (vec!["Structured result with ", "fields: status\nvisible\n"], "visible\n"),
            (vec!["before\nStructured output:\n{\"pid\":1}\n", "tail\n"], "before\ntail"),
        ];
        for (chunks, expected) in cases {
            let chunks = chunks.into_iter().map(gpui_kit::SharedString::from).collect::<Vec<_>>();
            let pages = output_pages(&chunks);
            assert_eq!(pages.iter().map(gpui::SharedString::as_str).collect::<String>(), expected);
        }
    }
    #[test]
    fn ordinary_chunks_are_processed_once_and_keep_ansi_state() {
        let mut processor = OutputProcessor::default();
        let first = "a".repeat(VIEWER_PAGE_BYTES * 3);
        let pages = processor.append(&[first.clone().into(), " \u{1b}[3".into()]);
        assert_eq!(processor.bytes_seen, first.len() + 4);
        assert!(!processor.requires_projection);
        let next = processor.append(&["1m界\u{1b}[0m".into()]);
        assert_eq!(processor.bytes_seen, first.len() + 4 + "1m界\u{1b}[0m".len());
        assert!(!processor.requires_projection);
        assert_eq!(pages.iter().map(gpui::SharedString::as_str).collect::<String>(), format!("{first} "));
        assert_eq!(next.iter().map(gpui::SharedString::as_str).collect::<String>(), "界");

        let mut metadata = OutputProcessor::default();
        let _pages = metadata.append(&["plain\nStruct".into()]);
        assert!(!metadata.requires_projection);
        let _pages = metadata.append(&["ured output:\n{\"pid\":1}".into()]);
        assert!(metadata.requires_projection);
    }

    #[test]
    fn marker_detection_handles_every_chunk_boundary_and_long_unicode_prefixes() {
        let text = format!("{}界\nStructured output:\n{{\"pid\":1}}", "x".repeat(VIEWER_PAGE_BYTES + 5));
        let marker_start = text.find(STRUCTURED_OUTPUT_MARKER).unwrap();
        for split in text.char_indices().map(|(index, _)| index).filter(|&index| {
            index == 0 || (marker_start - 4..=marker_start + STRUCTURED_OUTPUT_MARKER.len()).contains(&index)
        }) {
            let (first, second) = text.split_at(split);
            let mut processor = OutputProcessor::default();
            processor.observe_metadata(first);
            processor.observe_metadata(second);
            assert!(processor.requires_projection, "missed boundary {split}");
            assert!(processor.marker_tail.len() <= LEGACY_MARKER.len() + 1);
        }

        let mut processor = OutputProcessor::default();
        processor.observe_metadata("text Structured out");
        processor.observe_metadata("put:\n{\"pid\":1}");
        assert!(!processor.requires_projection, "mid-line text is not metadata");

        let mut processor = OutputProcessor::default();
        processor.observe_metadata("Structured result with ");
        processor.observe_metadata("fields: status\nvisible");
        assert!(processor.requires_projection);
    }
}
