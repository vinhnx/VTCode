//! A large, read-only output surface. Rendering is limited to one sanitized
//! page; source pages remain separate so terminal escapes can cross boundaries.

use super::super::output_sections::{STRUCTURED_OUTPUT_MARKER, human_output_text};
use super::*;
use vtcode_commons::ansi::AnsiStripStream;

const VIEWER_PAGE_BYTES: usize = 16 * 1024;
const LEGACY_MARKER: &str = "Structured result with fields:";

#[derive(Default)]
struct OutputProcessor {
    ansi: AnsiStripStream,
    /// Enough preceding input to recognize a marker crossing a source boundary.
    marker_tail: String,
    bytes_seen: usize,
    requires_projection: bool,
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

    fn append(&mut self, chunks: &[gpui_kit::SharedString]) -> Vec<gpui_kit::SharedString> {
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Snapshot,
    Restored,
    LiveSpool,
}

pub(super) struct OutputViewer {
    row_id: String,
    item_id: String,
    title: gpui_kit::SharedString,
    source: Source,
    raw: Vec<gpui_kit::SharedString>,
    pages: Vec<gpui_kit::SharedString>,
    processor: Option<OutputProcessor>,
    processed_raw: usize,
    replace_pages: bool,
    page: usize,
    truncated: bool,
    running: bool,
    next_offset: Option<u64>,
    total_bytes: Option<u64>,
    pending: Option<PendingOutputPage>,
    error: Option<String>,
    building: bool,
    advance: bool,
    generation: u64,
    task: Option<Task<()>>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    /// The conversation was on screen when this opened.
    from_conversation: bool,
    scroll: ScrollHandle,
}

/// Reuse the canonical human projection on the joined raw capture whenever
/// a possible metadata marker is present. Parsing the joined input is
/// necessary because the marker and JSON can cross arbitrary page boundaries.
fn output_pages(chunks: &[gpui_kit::SharedString]) -> Vec<gpui_kit::SharedString> {
    let raw = chunks.iter().map(|chunk| chunk.as_str()).collect::<String>();
    let human = human_output_text(&raw);
    OutputProcessor::default().append(&[human.into()])
}
impl OutputViewer {
    pub(super) fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// The transcript row whose output this is.
    pub(super) fn row_id(&self) -> &str {
        &self.row_id
    }
}

impl DesktopView {
    /// Open a tool row's full capture in the side pane's Activity tab, beside
    /// the conversation it came from.
    pub(super) fn open_output_viewer_for(&mut self, row_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let output = output_for(&self.transcript, &self.restored_history.restored_activity, Some(&row_id))
            .filter(|output| output.row_id == row_id || output.id == row_id)
            .or_else(|| {
                let row = self
                    .restored_history
                    .restored_activity
                    .iter()
                    .chain(self.transcript.items())
                    .find(|row| row.id == row_id)?;
                Some(OutputView {
                    id: self
                        .session_load
                        .live_output_spools
                        .get(&row_id)
                        .cloned()
                        .unwrap_or_else(|| row_id.clone()),
                    row_id: row_id.clone(),
                    title: row.title.clone(),
                    text: "".into(),
                    running: row.is_running_tool(),
                    truncated: true,
                })
            });
        let Some(mut output) = output else {
            return;
        };
        let spooled = self.session_load.live_output_spools.get(&row_id);
        if let Some(id) = spooled {
            output.id = id.clone();
        }
        let cursor = self.session_load.restored_output_cursors.get(&output.id);
        let source = if cursor.is_some() || self.session_load.restored_output_pages.contains_key(&output.id) {
            Source::Restored
        } else if !output.running && self.selected_session_id.is_some() && (output.truncated || spooled.is_some()) {
            Source::LiveSpool
        } else {
            Source::Snapshot
        };
        let raw = self
            .session_load
            .restored_output_pages
            .get(&output.id)
            .cloned()
            .unwrap_or_else(|| {
                let text = if cursor.is_some() {
                    output
                        .text
                        .strip_suffix(protocol::RESTORED_OUTPUT_TRUNCATION_SUFFIX)
                        .map(gpui_kit::SharedString::from)
                        .unwrap_or_else(|| output.text.clone())
                } else {
                    output.text.clone()
                };
                vec![text]
            });
        let truncated = output.truncated
            || (cursor.is_none()
                && output.text.ends_with(protocol::RESTORED_OUTPUT_TRUNCATION_SUFFIX)
                && !self.session_load.restored_output_pages.contains_key(&output.id));
        let focus = cx.focus_handle().tab_stop(true);
        // The task list and an open viewer unmount when this one appears, so
        // return to the tab, or to wherever the first viewer was opened from.
        let return_focus = match self.output_viewer.take() {
            Some(open) if open.focus.contains_focused(window, cx) => open.return_focus,
            _ if self.side_pane_contains_focus(window, cx) => Some(self.side_pane.content_focus.clone()),
            _ => window.focused(cx),
        };
        let from_conversation = self.side_pane_placement(window) != SidePanePlacement::Full;
        let viewer = OutputViewer {
            row_id: output.row_id,
            item_id: output.id,
            title: output.title,
            source,
            raw,
            pages: Vec::new(),
            processor: Some(OutputProcessor::default()),
            processed_raw: 0,
            replace_pages: false,
            page: 0,
            truncated,
            running: output.running,
            next_offset: (source == Source::LiveSpool).then_some(0),
            total_bytes: None,
            pending: None,
            error: None,
            building: false,
            advance: false,
            generation: 0,
            task: None,
            focus: focus.clone(),
            return_focus,
            from_conversation,
            scroll: ScrollHandle::default(),
        };
        self.output_viewer = Some(viewer);
        self.rebuild_output_viewer(cx);
        if source == Source::LiveSpool {
            self.request_live_viewer_page(cx);
        }
        // Opening the tab focuses the viewer it now hosts.
        self.open_side_pane_tab(SidePaneTab::Activity, window, cx);
    }

    fn rebuild_output_viewer(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = self.output_viewer.as_mut() else {
            return;
        };
        // A live-spool response can arrive while the snapshot is still being
        // prepared. The completion callback schedules any newly queued chunks.
        if viewer.building {
            return;
        }
        let Some(mut processor) = viewer.processor.take() else {
            return;
        };
        viewer.generation = viewer.generation.wrapping_add(1);
        let generation = viewer.generation;
        let item_id = viewer.item_id.clone();
        let end = viewer.raw.len();
        let added = viewer.raw.iter().skip(viewer.processed_raw).cloned().collect::<Vec<_>>();
        let full = processor.requires_projection.then(|| viewer.raw.clone());
        viewer.building = true;
        viewer.task = Some(cx.spawn(async move |view, cx| {
            let (processor, pages, projected) = cx
                .background_spawn(async move {
                    let (pages, projected) = match full {
                        Some(raw) => (output_pages(&raw), true),
                        None => (processor.append(&added), false),
                    };
                    (processor, pages, projected)
                })
                .await;
            let _updated = view.update(cx, |view, cx| {
                let Some(viewer) = view.output_viewer.as_mut() else {
                    return;
                };
                if viewer.generation != generation || viewer.item_id != item_id {
                    return;
                }
                let requires_projection = processor.requires_projection;
                viewer.processor = Some(processor);
                viewer.processed_raw = end;
                viewer.building = false;
                detach_task_slot(&mut viewer.task);
                if requires_projection && !projected {
                    // A marker can straddle two chunks. Redo the projection
                    // only after it becomes recognizable, never per ordinary page.
                    view.rebuild_output_viewer(cx);
                    return;
                }
                let mut reset_scroll = viewer.replace_pages;
                let previous_page = viewer.page;
                if projected || viewer.replace_pages {
                    viewer.pages = pages;
                    viewer.replace_pages = false;
                } else {
                    viewer.pages.extend(pages);
                }
                if viewer.raw.len() > end {
                    view.rebuild_output_viewer(cx);
                    return;
                }
                if viewer.advance {
                    viewer.page = (viewer.page + 1).min(viewer.pages.len().saturating_sub(1));
                    viewer.advance = false;
                    reset_scroll = true;
                } else {
                    viewer.page = viewer.page.min(viewer.pages.len().saturating_sub(1));
                }
                if reset_scroll || viewer.page != previous_page {
                    viewer.scroll.set_offset(point(px(0.), px(0.)));
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn refresh_output_viewer_after_restored_page(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let Some(viewer) = self.output_viewer.as_mut() else {
            return;
        };
        if viewer.source != Source::Restored || viewer.item_id != item_id {
            return;
        }
        if let Some(pages) = self.session_load.restored_output_pages.get(item_id) {
            let loaded = viewer.raw.len();
            viewer.raw.extend(pages.iter().skip(loaded).cloned());
            self.rebuild_output_viewer(cx);
        }
    }

    pub(super) fn close_output_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = self.output_viewer.take() else {
            return;
        };
        // Opened from the transcript, the way back is the transcript, which a
        // full-width pane would keep covered.
        if viewer.from_conversation {
            self.uncover_conversation(window, cx);
        }
        self.restore_overlay_focus(viewer.return_focus, window, cx);
        cx.notify();
    }

    pub(super) fn interrupt_output_requests(&mut self, cx: &mut Context<Self>) {
        if self.session_load.output_page_pending.is_some() {
            self.fail_output_page(cx);
        }
        if let Some(viewer) = self.output_viewer.as_mut()
            && viewer.pending.take().is_some()
        {
            viewer.advance = false;
            viewer.error = Some("The service disconnected while loading output. Reconnect and retry.".into());
            cx.notify();
        }
    }

    pub(super) fn stop_output_viewer_advance(&mut self, item_id: &str) {
        if let Some(viewer) = self.output_viewer.as_mut()
            && viewer.source == Source::Restored
            && viewer.item_id == item_id
        {
            viewer.advance = false;
        }
    }

    fn request_live_viewer_page(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = self.output_viewer.as_ref() else {
            return;
        };
        let (Some(offset), Some(session_id)) = (viewer.next_offset, self.selected_session_id.clone()) else {
            return;
        };
        if viewer.pending.is_some() {
            return;
        }
        let pending = PendingOutputPage {
            request_id: uuid_like_id(),
            session_id,
            item_id: viewer.item_id.clone(),
            offset,
        };
        let queued = self.request(
            protocol::method::SESSION_OUTPUT_READ,
            json!({
                keys::SESSION_ID: pending.session_id,
                keys::REQUEST_ID: pending.request_id,
                keys::ITEM_ID: pending.item_id,
                keys::OFFSET: pending.offset,
            }),
        );
        if let Some(viewer) = self.output_viewer.as_mut() {
            if queued {
                viewer.pending = Some(pending);
                viewer.error = None;
            } else {
                viewer.error = Some("Output capture could not be requested. Try again.".into());
            }
        }
        cx.notify();
    }

    /// Returns true only for the viewer's own request; restored paging keeps
    /// its existing response path and validation.
    pub(super) fn handle_viewer_output_response(
        &mut self,
        request_id: &str,
        result: Option<Value>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pending) = self
            .output_viewer
            .as_ref()
            .and_then(|viewer| viewer.pending.as_ref())
            .filter(|pending| pending.request_id == request_id)
            .cloned()
        else {
            return false;
        };
        let parsed = result.and_then(|value| serde_json::from_value::<SessionOutputPage>(value).ok());
        let Some(viewer) = self.output_viewer.as_mut() else {
            return true;
        };
        viewer.pending = None;
        let valid = error.is_none()
            && parsed.as_ref().is_some_and(|page| {
                let size = page.next_offset.checked_sub(page.offset);
                page.session_id == pending.session_id
                    && page.item_id == pending.item_id
                    && page.request_id == pending.request_id
                    && page.offset == pending.offset
                    && page.next_offset <= page.total_bytes
                    && page.has_more == (page.next_offset < page.total_bytes)
                    && size == Some(page.text.len() as u64)
                    && page.text.len() <= protocol::MAX_SESSION_OUTPUT_PAGE_BYTES
                    && (page.next_offset > page.offset || page.total_bytes == 0)
                    && viewer.total_bytes.is_none_or(|total| total == page.total_bytes)
                    && self.selected_session_id.as_deref() == Some(pending.session_id.as_str())
            });
        if !valid {
            viewer.error = Some("Could not read the capture; showing available output. Retry to continue.".into());
            viewer.advance = false;
            cx.notify();
            return true;
        }
        let Some(page) = parsed else { return true };
        if pending.offset == 0 {
            viewer.generation = viewer.generation.wrapping_add(1);
            viewer.task = None;
            viewer.building = false;
            viewer.raw.clear();
            viewer.processor = Some(OutputProcessor::default());
            viewer.processed_raw = 0;
            viewer.replace_pages = true;
            viewer.page = 0;
            viewer.advance = false;
        }
        viewer.raw.push(page.text.into());
        viewer.next_offset = page.has_more.then_some(page.next_offset);
        viewer.total_bytes = Some(page.total_bytes);
        viewer.truncated = false;
        self.rebuild_output_viewer(cx);
        cx.notify();
        true
    }

    fn next_output_viewer_page(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = self.output_viewer.as_mut() else {
            return;
        };
        if viewer.building {
            return;
        }
        if viewer.page + 1 < viewer.pages.len() {
            viewer.page += 1;
            viewer.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
            return;
        }
        viewer.advance = true;
        let item_id = viewer.item_id.clone();
        match viewer.source {
            Source::Restored => self.request_more_captured_output(&item_id, cx),
            Source::LiveSpool => self.request_live_viewer_page(cx),
            Source::Snapshot => {}
        }
    }

    pub(super) fn render_output_viewer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(viewer) = self.output_viewer.as_ref() else {
            return div().into_any_element();
        };
        let colors = cx.theme().colors;
        let restored_more = self.session_load.restored_output_cursors.contains_key(&viewer.item_id);
        let loaded_more = viewer.page + 1 < viewer.pages.len();
        let restored_pending = self.session_load.output_page_pending.as_ref();
        let pending = viewer.pending.is_some()
            || (viewer.source == Source::Restored
                && restored_pending.is_some_and(|pending| pending.item_id == viewer.item_id));
        let another_pending = viewer.source == Source::Restored
            && restored_pending.is_some_and(|pending| pending.item_id != viewer.item_id);
        let more = loaded_more
            || (viewer.source == Source::Restored && restored_more)
            || (viewer.source == Source::LiveSpool && viewer.next_offset.is_some());
        let error = viewer.error.clone().or_else(|| {
            self.session_load
                .output_page_error
                .as_ref()
                .and_then(|(id, error)| (id == &viewer.item_id).then(|| error.clone()))
        });
        let notice = if viewer.running {
            Some("Snapshot of running output; later output is not included.")
        } else if viewer.truncated && viewer.source != Source::LiveSpool {
            Some("Output capture is incomplete or unavailable; only retained output is shown.")
        } else {
            None
        };
        let text = viewer.pages.get(viewer.page).cloned().unwrap_or_default();
        let page_label = format!("Page {} of {} loaded", viewer.page + 1, viewer.pages.len().max(1));
        let scroll = viewer.scroll.clone();
        let focus = viewer.focus.clone();
        let line_height = cx.theme().mono_font_size * 1.25;
        let back = rust_i18n::t!("app.side_pane.back_to_activity").to_string();
        div()
            .id("output-viewer")
            .test_support()
            .track_focus(&viewer.focus)
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, window, cx| {
                if !focus.is_focused(window) {
                    return;
                }
                let modifiers = event.keystroke.modifiers;
                if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
                    return;
                }
                let offset = scroll.offset();
                let step = window.viewport_size().height * 0.6;
                let target = match key::Named::parse(event.keystroke.key.as_str()) {
                    Some(key::Named::Up) => offset.y + line_height,
                    Some(key::Named::Down) => offset.y - line_height,
                    Some(key::Named::PageUp) => offset.y + step,
                    Some(key::Named::PageDown) => offset.y - step,
                    Some(key::Named::Home) => px(0.),
                    Some(key::Named::End) => -scroll.max_offset().y,
                    _ => return,
                };
                scroll.set_offset(point(offset.x, target.clamp(-scroll.max_offset().y, px(0.))));
                cx.stop_propagation();
                cx.notify();
            }))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(
                        desktop_ghost_button("close-output-viewer")
                            .icon(IconName::ArrowLeft)
                            .small()
                            .accessibility_label(back.clone())
                            .tooltip(back)
                            .on_click(cx.listener(|view, _, window, cx| view.close_output_viewer(window, cx))),
                    )
                    .child(div().flex_1().min_w_0().truncate().font_medium().child(viewer.title.clone())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .child(
                        desktop_ghost_button("output-viewer-previous")
                            .label("Previous page")
                            .small()
                            .desktop_disabled(viewer.page == 0 || viewer.building)
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(viewer) = view.output_viewer.as_mut() {
                                    viewer.page = viewer.page.saturating_sub(1);
                                    viewer.scroll.set_offset(point(px(0.), px(0.)));
                                    cx.notify();
                                }
                            })),
                    )
                    .child(div().text_sm().child(page_label))
                    .child(
                        desktop_ghost_button("output-viewer-next")
                            .label(if error.is_some() {
                                "Retry / next page"
                            } else {
                                "Next page"
                            })
                            .small()
                            .desktop_disabled(
                                !more || viewer.building || (!loaded_more && (pending || another_pending)),
                            )
                            .on_click(cx.listener(|view, _, _, cx| view.next_output_viewer_page(cx))),
                    ),
            )
            .when(viewer.building || pending, |panel| panel.child(div().px_3().text_sm().child("Loading output…")))
            .when(another_pending && !loaded_more, |panel| {
                panel.child(div().px_3().text_sm().child("Another capture is loading."))
            })
            .when(
                (viewer.source == Source::Restored && restored_more)
                    || (viewer.source == Source::LiveSpool && viewer.next_offset.is_some()),
                |panel| panel.child(div().px_3().text_sm().child("More captured output may be available.")),
            )
            .when_some(notice, |panel, notice| panel.child(div().px_3().text_sm().child(notice)))
            .when_some(error, |panel, error| panel.child(warning_alert("output-viewer-error", error, &colors)))
            .child(
                div()
                    .id("output-viewer-body")
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(text.clone())
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&viewer.scroll)
                    .overflow_y_scroll()
                    .vertical_scrollbar(&viewer.scroll)
                    .p_3()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(cx.theme().mono_font_size)
                    .child(render_selectable_output_text("output-viewer-text", &text)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt as _;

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
            pages.iter().map(|page| page.as_str()).collect::<String>(),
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
            assert_eq!(pages.iter().map(|page| page.as_str()).collect::<String>(), expected);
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
        assert_eq!(pages.iter().map(|page| page.as_str()).collect::<String>(), format!("{first} "));
        assert_eq!(next.iter().map(|page| page.as_str()).collect::<String>(), "界");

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

    #[gpui_kit::test]
    fn background_restored_page_preserves_reader_scroll(cx: &mut gpui_kit::TestAppContext) {
        let (window, view) = super::super::tests::open_desktop(cx);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                let mut row = TranscriptItem::new("capture".into(), "tool".into(), "Command".into(), "done".into());
                let first = "first line\n".repeat(200);
                row.output = Some(first.clone().into());
                view.transcript.push(row);
                let _old = view
                    .session_load
                    .restored_output_pages
                    .insert("capture".into(), vec![first.into()]);
                view.open_output_viewer_for("capture".into(), window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        view.update(cx, |view, cx| {
            let viewer = view.output_viewer.as_mut().unwrap();
            viewer.scroll.set_offset(point(px(0.), px(-37.)));
            view.session_load
                .restored_output_pages
                .get_mut("capture")
                .unwrap()
                .push("second".into());
            view.refresh_output_viewer_after_restored_page("capture", cx);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        view.update(cx, |view, _| {
            let viewer = view.output_viewer.as_ref().unwrap();
            assert_eq!(viewer.scroll.offset().y, px(-37.));
            assert_eq!(viewer.page, 0);
        });
    }
}

/// The selected or newest aggregated command/tool output for the viewer.
#[derive(Clone, Debug)]
pub(super) struct OutputView {
    pub(super) id: String,
    pub(super) row_id: String,
    pub(super) title: gpui_kit::SharedString,
    pub(super) text: gpui_kit::SharedString,
    pub(super) running: bool,
    pub(super) truncated: bool,
}

pub(super) fn output_for(
    transcript: &Transcript,
    restored: &[TranscriptItem],
    selected_id: Option<&str>,
) -> Option<OutputView> {
    if let Some(item) = selected_id.and_then(|id| {
        restored
            .iter()
            .chain(transcript.items())
            .find(|item| item.id == id || item.output_item_id.as_deref() == Some(id))
    }) {
        let selected = output_view(item).or_else(|| {
            item.has_archived_output().then(|| OutputView {
                id: item.id.clone(),
                row_id: item.id.clone(),
                title: item.title.clone(),
                text: human_output_text(&item.text).into(),
                truncated: false,
                running: false,
            })
        });
        if selected.is_some() || item.session_poll.is_some() {
            return selected;
        }
    }
    restored.iter().chain(transcript.items()).rev().find_map(output_view)
}

fn output_view(item: &TranscriptItem) -> Option<OutputView> {
    Some(OutputView {
        id: item.output_item_id.clone().unwrap_or_else(|| item.id.clone()),
        row_id: item.id.clone(),
        title: item.title.clone(),
        text: item.output.as_ref()?.clone(),
        truncated: item.output_truncated,
        running: item
            .text
            .lines()
            .next()
            .is_some_and(|status| ActivityState::from_status(status) == ActivityState::Running),
    })
}
