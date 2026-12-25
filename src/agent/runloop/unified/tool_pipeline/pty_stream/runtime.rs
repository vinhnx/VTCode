use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use anstyle::Color;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::Instant,
};
use vtcode_commons::tool_headlines::IN_BACKGROUND;
use vtcode_core::config::PtyConfig;
use vtcode_core::tools::registry::ToolProgressCallback;
use vtcode_ui::tui::app::{InlineHandle, InlineMessageKind};

use crate::agent::runloop::unified::progress::ProgressReporter;
use crate::agent::runloop::unified::tool_output_handler::LiveLineCounter;

use super::state::PtyStreamState;

enum PtyStreamMessage {
    Output(String),
}

/// How the call behind a live row ended.
struct CallEnd {
    header_color: Color,
    /// The command still runs.
    in_background: bool,
}

const MAX_COALESCED_LIVE_PREVIEW_BYTES: usize = 32 * 1024;

/// Records output that could not enter the bounded live-preview queue. The
/// complete PTY transcript is captured separately; this small coalescing
/// buffer keeps the visible preview honest about pressure without allowing a
/// fast producer to grow memory without bound.
struct LivePreviewDropState {
    pending: StdMutex<String>,
    dropped_chunks: AtomicU64,
    dropped_bytes: AtomicU64,
}

impl LivePreviewDropState {
    fn new() -> Self {
        Self {
            pending: StdMutex::new(String::new()),
            dropped_chunks: AtomicU64::new(0),
            dropped_bytes: AtomicU64::new(0),
        }
    }

    fn record(&self, output: &str) {
        self.dropped_chunks.fetch_add(1, Ordering::Relaxed);
        self.dropped_bytes
            .fetch_add(u64::try_from(output.len()).unwrap_or(u64::MAX), Ordering::Relaxed);

        let Ok(mut pending) = self.pending.lock() else {
            return;
        };
        let remaining = MAX_COALESCED_LIVE_PREVIEW_BYTES.saturating_sub(pending.len());
        if remaining == 0 {
            return;
        }
        pending.push_str(&truncate_to_byte_limit(output, remaining));
    }

    fn take_pending(&self) -> Option<String> {
        let chunks = self.dropped_chunks.swap(0, Ordering::AcqRel);
        let bytes = self.dropped_bytes.swap(0, Ordering::AcqRel);
        let Ok(mut pending) = self.pending.lock() else {
            return (chunks > 0).then(|| format!("\n[live preview coalesced {chunks} chunks / {bytes} bytes]\n"));
        };
        let output = std::mem::take(&mut *pending);
        if chunks == 0 {
            return (!output.is_empty()).then_some(output);
        }
        Some(format!("\n[live preview coalesced {chunks} chunks / {bytes} bytes]\n{output}"))
    }
}

fn truncate_to_byte_limit(text: &str, limit: usize) -> String {
    vtcode_commons::formatting::truncate_utf8_prefix(text, limit).to_string()
}

/// Character budget for a compact running header: the standard cap, reduced
/// on narrow terminals so `• Running `, the headline and a suffix of
/// `suffix_width` columns stay on one row.
fn compact_headline_limit(suffix_width: usize) -> usize {
    let by_width = crossterm::terminal::size()
        .map_or(usize::MAX, |(cols, _)| (cols as usize).saturating_sub("• Running ".chars().count() + suffix_width));
    by_width.clamp(1, vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH)
}

pub(crate) struct PtyStreamRuntime {
    sender: Option<mpsc::Sender<PtyStreamMessage>>,
    finish_sender: Option<oneshot::Sender<CallEnd>>,
    task: Option<JoinHandle<()>>,
    active: Arc<AtomicBool>,
}

async fn update_status_line(progress_reporter: &ProgressReporter, line: &str) {
    let cleaned = vtcode_core::utils::ansi_parser::strip_ansi(line);
    if !cleaned.trim().is_empty() {
        progress_reporter.set_message(cleaned).await;
    }
}

/// Command launches replace the exact rows they emitted; exec-session polls
/// replace one shared trailing block identified by their session id.
fn replace_preview(
    handle: &InlineHandle,
    stream_owner: &Option<String>,
    emitted_count: usize,
    segments: Vec<Vec<vtcode_ui::tui::app::InlineSegment>>,
    link_ranges: Vec<Vec<vtcode_commons::ui_protocol::InlineLinkRange>>,
) {
    if let Some(owner) = stream_owner {
        handle.replace_trailing_pty_with_links(Some(owner.clone()), segments, link_ranges);
    } else {
        handle.replace_last_with_links(emitted_count, InlineMessageKind::Pty, segments, link_ranges);
    }
}

/// Shortest time between two redraws of a compact row.
const COMPACT_REDRAW_INTERVAL: Duration = Duration::from_millis(100);

/// Paints one running command. A compact row changes only when its line count
/// does, so it redraws on that change and at most once per interval.
struct LivePainter {
    handle: InlineHandle,
    progress_reporter: ProgressReporter,
    state: PtyStreamState,
    tail_limit: usize,
    stream_owner: Option<String>,
    compact: bool,
    /// Written before output enters the bounded queue, so chunks the preview
    /// drops still count.
    line_count: Arc<AtomicUsize>,
    drawn_line_count: usize,
    next_redraw: Instant,
}

impl LivePainter {
    fn draw(&mut self) {
        if self.compact {
            let count = self.line_count.load(Ordering::Acquire);
            let mut suffix_width = if count == 0 {
                0
            } else {
                vtcode_commons::tool_headlines::line_count_suffix(count).chars().count()
            };
            if self.state.in_background {
                suffix_width += " · ".chars().count() + IN_BACKGROUND.len();
            }
            self.state.set_line_count(count, compact_headline_limit(suffix_width));
            self.drawn_line_count = count;
            self.next_redraw = Instant::now() + COMPACT_REDRAW_INTERVAL;
        }
        let (replace_count, segments, link_ranges, _) = self.state.render_current_segments(self.tail_limit);
        if !segments.is_empty() {
            replace_preview(&self.handle, &self.stream_owner, replace_count, segments, link_ranges);
        }
    }

    fn count_changed(&self) -> bool {
        self.compact && self.line_count.load(Ordering::Acquire) != self.drawn_line_count
    }

    async fn output(&mut self, output: String) {
        if output.is_empty() {
            return;
        }
        self.state.apply_chunk(&output, self.tail_limit);

        // One bounded transcript block is replaced in place. This is the only
        // reliable realtime surface: the spinner/status line is suppressed
        // while progress owns the footer, so never rely on it alone. The
        // complete capture stays in the spool / Ctrl+T viewer.
        if !self.compact || (self.count_changed() && Instant::now() >= self.next_redraw) {
            self.draw();
        }
        if let Some(last_line) = self.state.last_display_line(self.tail_limit) {
            update_status_line(&self.progress_reporter, &last_line).await;
        }
    }
}

impl PtyStreamRuntime {
    /// Live rows kept visible while a command streams. Capped at 10 so live
    /// previews stay within the same display budget as the 10-row
    /// exec-session completed bodies; the full capture stays in `Ctrl+T`.
    const MAX_LIVE_STREAM_LINES: usize = 10;

    pub(crate) fn start(
        handle: InlineHandle,
        progress_reporter: ProgressReporter,
        tail_limit: usize,
        command_prompt: Option<String>,
        compact_command_header: bool,
        pty_config: PtyConfig,
        workspace_root: Option<&Path>,
        stream_owner: Option<String>,
    ) -> (Self, ToolProgressCallback) {
        let owned_root = workspace_root.map(Path::to_path_buf);
        let (tx, mut rx) = mpsc::channel::<PtyStreamMessage>(256);
        let (finish_tx, mut finish_rx) = oneshot::channel::<CallEnd>();
        let active = Arc::new(AtomicBool::new(true));
        let worker_active = Arc::clone(&active);
        let drop_state = Arc::new(LivePreviewDropState::new());
        let worker_drop_state = Arc::clone(&drop_state);
        let effective_tail_limit = tail_limit.clamp(1, Self::MAX_LIVE_STREAM_LINES);

        let line_count = Arc::new(AtomicUsize::new(0));
        let worker_line_count = Arc::clone(&line_count);

        let task = tokio::spawn(async move {
            let mut state = PtyStreamState::new(command_prompt, pty_config, owned_root.as_deref());
            let header_max_len = if compact_command_header {
                compact_headline_limit(0)
            } else {
                vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH
            };
            state.set_compact_command_header(compact_command_header, header_max_len);
            let mut painter = LivePainter {
                handle,
                progress_reporter,
                state,
                tail_limit: effective_tail_limit,
                stream_owner,
                compact: compact_command_header,
                line_count: worker_line_count,
                drawn_line_count: 0,
                next_redraw: Instant::now(),
            };
            if worker_active.load(Ordering::Relaxed) {
                painter.draw();
                // The first output shows at once.
                painter.next_redraw = Instant::now();
            }

            while worker_active.load(Ordering::Relaxed) {
                tokio::select! {
                    biased;
                    result = &mut finish_rx => {
                        let Ok(end) = result else {
                            break;
                        };
                        // The status channel is deliberately separate from
                        // output, so a busy stream cannot strand the final
                        // status behind a full output queue. Drain output
                        // accepted before shutdown before applying the final
                        // color to the complete block.
                        while let Ok(PtyStreamMessage::Output(output)) = rx.try_recv() {
                            if let Some(coalesced) = worker_drop_state.take_pending() {
                                painter.output(coalesced).await;
                            }
                            painter.output(output).await;
                        }
                        if let Some(coalesced) = worker_drop_state.take_pending() {
                            painter.output(coalesced).await;
                        }
                        painter.state.finish(end.header_color, end.in_background);
                        painter.draw();
                        break;
                    }
                    () = tokio::time::sleep_until(painter.next_redraw), if painter.count_changed() => painter.draw(),
                    message = rx.recv() => {
                        let Some(PtyStreamMessage::Output(output)) = message else {
                            break;
                        };
                        if let Some(coalesced) = worker_drop_state.take_pending() {
                            painter.output(coalesced).await;
                        }
                        painter.output(output).await;
                    }
                }
            }
        });

        let live_counter = StdMutex::new(LiveLineCounter::default());
        let callback_active = Arc::clone(&active);
        let callback_tx = tx.clone();
        let callback_drop_state = Arc::clone(&drop_state);
        let callback: ToolProgressCallback = Arc::new(move |_name: &str, output: &str| {
            if !callback_active.load(Ordering::Relaxed) || output.is_empty() {
                return;
            }
            if compact_command_header {
                let mut counter = live_counter.lock().unwrap_or_else(PoisonError::into_inner);
                line_count.store(counter.feed(output), Ordering::Release);
            }
            match callback_tx.try_send(PtyStreamMessage::Output(output.to_string())) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(PtyStreamMessage::Output(output))) => {
                    callback_drop_state.record(&output);
                }
                Err(mpsc::error::TrySendError::Closed(PtyStreamMessage::Output(output))) => {
                    callback_drop_state.record(&output);
                }
            }
        });

        (
            Self {
                sender: Some(tx),
                finish_sender: Some(finish_tx),
                task: Some(task),
                active,
            },
            callback,
        )
    }

    /// End the live row of a command that is over.
    pub(crate) async fn shutdown(self, header_color: Color) {
        self.end(CallEnd { header_color, in_background: false }).await;
    }

    /// End the live row of a call whose command still runs.
    pub(crate) async fn detach(self, header_color: Color) {
        self.end(CallEnd { header_color, in_background: true }).await;
    }

    async fn end(mut self, end: CallEnd) {
        let _ = self.sender.take();
        if let Some(finish_sender) = self.finish_sender.take() {
            let _ = finish_sender.send(end);
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        self.active.store(false, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn for_test(task: JoinHandle<()>, active: Arc<AtomicBool>) -> Self {
        Self {
            sender: None,
            finish_sender: None,
            task: Some(task),
            active,
        }
    }
}

impl Drop for PtyStreamRuntime {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Relaxed);
        let _ = self.sender.take();
        let _ = self.finish_sender.take();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::LivePreviewDropState;

    #[test]
    fn live_preview_drop_state_coalesces_and_reports_pressure() {
        let state = LivePreviewDropState::new();
        state.record("first\n");
        state.record("second\n");

        let pending = state.take_pending().expect("coalesced preview");
        assert!(pending.contains("live preview coalesced 2 chunks / 13 bytes"));
        assert!(pending.contains("first\nsecond\n"));
        assert!(state.take_pending().is_none());
    }
}
