//! Keep an open viewer in step with a command that is still running.

use super::*;

/// Output an open viewer holds of a running command. The row keeps less, and
/// drops its start: text that someone reads must not move with it.
const FOLLOWED_OUTPUT_LIMIT: usize = 1024 * 1024;

/// Bytes that must match before output counts as continuing after the row
/// dropped its start.
const OVERLAP_PROBE: usize = 64;

impl DesktopView {
    /// Take in what the viewed row gained since the pages were built. Updates
    /// that arrive during a build are folded into the next one.
    ///
    /// A command can end before its last output arrives, and can run on in the
    /// background after its call ended, so the row is followed until the reader
    /// asks for the full capture of a command that is over.
    pub(in crate::desktop::view) fn follow_live_output(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = self.output_viewer.as_mut().filter(|viewer| viewer.source != Source::Restored) else {
            return;
        };
        let Some(row) = self
            .transcript
            .position_by_id(&viewer.row_id)
            .and_then(|index| self.transcript.get(index))
        else {
            return;
        };
        let running = row.is_running_tool();
        let reads_capture =
            viewer.source == Source::LiveSpool && (viewer.pending.is_some() || viewer.next_offset != Some(0));
        let nothing_new = row.output.is_none() && !viewer.running;
        if !running && (reads_capture || nothing_new) {
            return;
        }
        if viewer.building {
            viewer.outdated = true;
            return;
        }
        let truncated = row.output_truncated;
        let changed = viewer.running != running || viewer.truncated != truncated;
        viewer.running = running;
        viewer.truncated = truncated;
        if let Some(text) = &row.output {
            take_row_output(viewer, text);
        }
        let spool = self.session_load.live_output_spools.get(&viewer.row_id).cloned();
        let source = if !running && self.selected_session_id.is_some() && (truncated || spool.is_some()) {
            Source::LiveSpool
        } else {
            Source::Snapshot
        };
        if source == Source::LiveSpool
            && let Some(spool) = spool
        {
            viewer.item_id = spool;
        }
        if viewer.source != source {
            viewer.source = source;
            viewer.next_offset = (source == Source::LiveSpool).then_some(0);
            viewer.total_bytes = None;
            viewer.pending = None;
            viewer.error = None;
        }
        if grown_or_replaced(viewer) {
            self.rebuild_output_viewer(cx);
        }
        if changed {
            cx.notify();
        }
    }
}

/// Bring the viewer's text up to the row's, adding to what is shown wherever
/// the row continues it.
fn take_row_output(viewer: &mut OutputViewer, text: &gpui_kit::SharedString) {
    let held: usize = viewer.raw.iter().map(|chunk| chunk.len()).sum();
    let more =
        continuation(&viewer.raw, text).filter(|more| held + more.len() <= FOLLOWED_OUTPUT_LIMIT.max(text.len()));
    if more == Some("") {
        return;
    }
    viewer.follow =
        viewer.page + 1 >= viewer.pages.len() && viewer.scroll.offset().y + viewer.scroll.max_offset().y <= px(1.);
    match more {
        Some(more) => {
            viewer.raw.push(more.to_owned().into());
            viewer.join = true;
        }
        None => {
            viewer.raw = vec![text.clone()];
            viewer.processor = Some(OutputProcessor::default());
            viewer.processed_raw = 0;
            viewer.replace_pages = true;
        }
    }
}

fn grown_or_replaced(viewer: &OutputViewer) -> bool {
    viewer.replace_pages || viewer.processed_raw < viewer.raw.len()
}

/// What `text` adds to `chunks`, or `None` when it does not continue them. The
/// start of `text` may be missing, as in a row that keeps only the end.
fn continuation<'a>(chunks: &[gpui_kit::SharedString], text: &'a str) -> Option<&'a str> {
    let appended = chunks.iter().try_fold(text, |rest, chunk| rest.strip_prefix(chunk.as_str()));
    appended.or_else(|| {
        let mut held = 0;
        let recent = chunks
            .iter()
            .rev()
            .take_while(|chunk| {
                let wanted = held < text.len();
                held += chunk.len();
                wanted
            })
            .count();
        let tail: String = chunks.iter().skip(chunks.len() - recent).map(|chunk| chunk.as_str()).collect();
        let probe = text.get(..text.ceil_char_boundary(OVERLAP_PROBE.min(text.len())))?;
        if probe.len() < OVERLAP_PROBE {
            return None;
        }
        tail.match_indices(probe)
            .find_map(|(start, _)| text.strip_prefix(tail.get(start..)?))
    })
}

#[cfg(test)]
mod tests {
    use super::continuation;

    #[test]
    fn only_output_that_continues_counts_as_added() {
        let chunks = ["one\n".into(), "two\n".into()];
        assert_eq!(continuation(&chunks, "one\ntwo\nthree"), Some("three"));
        assert_eq!(continuation(&chunks, "one\ntwo\n"), Some(""));
        assert_eq!(continuation(&chunks, "two\nthree"), None, "too short to tell from other output");
        assert_eq!(continuation(&chunks, "one\n"), None);
    }

    #[test]
    fn output_continues_after_its_start_was_dropped() {
        let line = |number: usize| format!("line {number} of the build, é\n");
        let lines = |range: std::ops::Range<usize>| range.map(line).collect::<String>();
        let chunks: Vec<gpui_kit::SharedString> = vec![lines(0..10).into(), lines(10..11).into(), lines(11..30).into()];
        assert_eq!(continuation(&chunks, &lines(8..32)), Some(lines(30..32).as_str()));
        assert_eq!(continuation(&chunks, &lines(20..30)), Some(""));
        assert_eq!(continuation(&chunks, &lines(31..60)), None, "line 30 is missing");
        assert_eq!(continuation(&chunks, &lines(8..20)), None, "the end is missing");
    }
}
