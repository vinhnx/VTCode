//! Feed the TUI subagent transcript viewer.
//!
//! The viewer opens in the UI the moment Enter is pressed on a delegated row.
//! The session event callback forwards `InlineEvent::WatchSubagentTranscript`
//! into a watch channel that this task reads, so the request is served while a
//! turn runs: the idle input loop, which only drains between turns, is never
//! involved. The child's live history is rendered with the resume renderer the
//! main transcript uses (`build_structured_resume_lines`) and captured as
//! transcript rows, so the viewer shows the child exactly like the main agent.

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::watch;
use vtcode_commons::ui_protocol::InlineTranscriptLine;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::llm::provider as uni;
use vtcode_core::subagents::{SubagentController, SubagentStatus};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::InlineHandle;

use super::resume_render::{build_structured_resume_lines, render_resume_lines};
use crate::agent::runloop::unified::reasoning::resolve_reasoning_visibility;

/// The delegated child the viewer shows, or `None` while it is closed.
pub(crate) type SubagentWatchSender = watch::Sender<Option<String>>;
pub(crate) type SubagentWatchReceiver = watch::Receiver<Option<String>>;

/// How often an open viewer re-reads its child. A read renders only when the
/// child's history changed, so an idle or finished child costs one snapshot.
const FOLLOW_INTERVAL: Duration = Duration::from_secs(1);

/// Newest history messages rendered. Older ones collapse into one notice so a
/// long child never makes each refresh re-render its whole history.
pub(super) const MAX_VIEWER_MESSAGES: usize = 400;

pub(crate) fn subagent_watch_channel() -> (SubagentWatchSender, SubagentWatchReceiver) {
    watch::channel(None)
}

/// A renderer configured like the main transcript renderer, used only to
/// capture rows: it never delivers to the transcript.
pub(super) fn viewer_renderer(handle: &InlineHandle, vt_cfg: Option<&VTCodeConfig>) -> AnsiRenderer {
    let highlight_config = vt_cfg.map(|cfg| cfg.syntax_highlighting.clone()).unwrap_or_default();
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), highlight_config);
    // Children may run on another model; show their reasoning when the user
    // keeps reasoning visible at all.
    renderer.set_reasoning_visible(resolve_reasoning_visibility(vt_cfg, true));
    if let Some(cfg) = vt_cfg {
        renderer.set_screen_reader_mode(cfg.ui.screen_reader_mode);
        renderer.set_tool_display_mode(cfg.ui.tool_display_mode);
        renderer.set_communication_style(cfg.ui.communication_style);
        renderer.set_diff_preview_mode(cfg.ui.diff_preview_mode);
    }
    renderer
}

/// Identity of what was last rendered: a re-render happens only when the
/// child, its status, or its history changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HistoryFingerprint {
    status: SubagentStatus,
    message_count: usize,
    last_message: u64,
}

impl HistoryFingerprint {
    fn of(status: SubagentStatus, messages: &[uni::Message]) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        if let Some(last) = messages.last() {
            last.content.as_text().hash(&mut hasher);
            last.tool_calls.as_ref().map(Vec::len).hash(&mut hasher);
        }
        Self {
            status,
            message_count: messages.len(),
            last_message: hasher.finish(),
        }
    }
}

/// Render a child's history as transcript rows, newest `MAX_VIEWER_MESSAGES`.
pub(super) fn render_child_transcript(
    renderer: &mut AnsiRenderer,
    messages: &[uni::Message],
) -> Result<Vec<InlineTranscriptLine>> {
    let hidden = messages.len().saturating_sub(MAX_VIEWER_MESSAGES);
    let lines = build_structured_resume_lines(&messages[hidden..], true);
    renderer.capture_transcript(|renderer| {
        if hidden > 0 {
            renderer.line(MessageStyle::Info, &format!("{hidden} earlier messages are not shown."))?;
        }
        render_resume_lines(renderer, &lines)
    })
}

/// A one-line notice in place of the transcript. It uses the info style on
/// purpose: error and warning lines are diagnostics, which bypass the capture
/// and would reach the main transcript instead of the viewer.
fn render_notice(renderer: &mut AnsiRenderer, text: &str) -> Vec<InlineTranscriptLine> {
    renderer
        .capture_transcript(|renderer| renderer.line(MessageStyle::Info, text))
        .unwrap_or_default()
}

/// Serve the viewer until the session ends (the watch sender drops).
pub(super) async fn run(
    watch: SubagentWatchReceiver,
    controller: Arc<SubagentController>,
    handle: InlineHandle,
    renderer: AnsiRenderer,
) {
    follow(watch, controller, handle, renderer, FOLLOW_INTERVAL).await;
}

async fn follow(
    mut watch: SubagentWatchReceiver,
    controller: Arc<SubagentController>,
    handle: InlineHandle,
    mut renderer: AnsiRenderer,
    follow_interval: Duration,
) {
    let mut interval = tokio::time::interval(follow_interval);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut rendered: Option<(String, Option<HistoryFingerprint>)> = None;
    loop {
        // A closed viewer waits on the watch alone: no periodic wake-ups.
        let following = watch.borrow().is_some();
        // Biased toward the watch branch: when a tick and a new request are
        // both ready, the request must win. The unbiased select could take
        // the tick branch instead, and the `borrow_and_update` below would
        // then consume the unseen version without resetting `rendered`, so
        // reopening the same child never re-rendered (the viewer stayed
        // empty until the child changed). `Ref::has_changed` is the
        // authoritative backstop for a send that lands between the poll
        // and the borrow on another thread.
        let mut new_request = false;
        tokio::select! {
            biased;
            changed = watch.changed() => {
                if changed.is_err() {
                    return;
                }
                new_request = true;
            }
            _ = interval.tick(), if following => {}
        }
        // Materialize the id and drop the watch read guard before any
        // await: holding it across `snapshot_for_thread` would block the
        // sender thread trying to open the viewer.
        let (borrow_changed, current) = {
            let borrowed = watch.borrow_and_update();
            let changed = borrowed.has_changed();
            let current = borrowed.clone();
            (changed, current)
        };
        if new_request || borrow_changed {
            // A new request always renders, even for the same child: the
            // UI rebuilt its viewer and holds no rows yet. The next
            // follow-up read is one full interval after it.
            rendered = None;
            interval.reset();
        }
        let Some(id) = current else {
            continue;
        };
        let snapshot = controller.snapshot_for_thread(&id).await;
        let fingerprint = snapshot
            .as_ref()
            .ok()
            .map(|snapshot| HistoryFingerprint::of(snapshot.status, &snapshot.snapshot.messages));
        if rendered
            .as_ref()
            .is_some_and(|(shown, last)| *shown == id && *last == fingerprint)
        {
            continue;
        }
        let lines = match snapshot {
            Ok(snapshot) => render_child_transcript(&mut renderer, &snapshot.snapshot.messages)
                .unwrap_or_else(|err| render_notice(&mut renderer, &format!("Failed to render transcript: {err}"))),
            Err(err) => render_notice(&mut renderer, &format!("Transcript unavailable: {err}")),
        };
        handle.set_subagent_transcript(id.clone(), lines);
        rendered = Some((id, fingerprint));
    }
}

#[cfg(test)]
mod tests;
