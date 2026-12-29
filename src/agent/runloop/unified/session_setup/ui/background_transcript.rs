//! Feed the transcript viewer of the Background panel.
//!
//! The viewer opens in the UI the moment Enter is pressed on a row. The session
//! event callback forwards `InlineEvent::WatchBackgroundTranscript` into a watch
//! channel that this task reads, so the request is served while a turn runs: the
//! idle input loop, which only drains between turns, is never involved. The task
//! polls the shown row and sends its rows only when something changed.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::subagents::SubagentController;
use vtcode_core::tools::exec_session::ExecSessionManager;
use vtcode_tui_runtime::utils::ansi::AnsiRenderer;
use vtcode_ui::tui::app::{BackgroundTarget, InlineHandle, LocalAgentKind};

use self::child::ChildView;
use self::process::ProcessView;
pub(super) use self::process::{readable_output, redacted};
use crate::agent::runloop::unified::reasoning::resolve_reasoning_visibility;

mod child;
mod process;

/// The row the viewer shows, or `None` while it is closed.
pub(crate) type BackgroundWatchSender = watch::Sender<Option<BackgroundTarget>>;
pub(crate) type BackgroundWatchReceiver = watch::Receiver<Option<BackgroundTarget>>;

/// How often the viewer reads a running subagent or command.
const LIVE_INTERVAL: Duration = Duration::from_millis(250);
/// How often it reads a row that is at rest. Reading a managed subprocess also
/// refreshes its process state on disk, so those stay at this pace too.
const REST_INTERVAL: Duration = Duration::from_secs(1);

/// How long it still reads a removed agent. Its row leaves the panel with the
/// next refresh, which closes the viewer without a request to stop; until then
/// the main agent may resume it.
const CLOSED_LINGER: Duration = Duration::from_secs(10);

pub(crate) fn background_watch_channel() -> (BackgroundWatchSender, BackgroundWatchReceiver) {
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

/// Where the viewer reads its rows from.
pub(super) struct BackgroundSources {
    pub(super) controller: Option<Arc<SubagentController>>,
    pub(super) exec_sessions: ExecSessionManager,
    pub(super) workspace: PathBuf,
}

/// What the viewer shows for one row, before it is rendered.
#[derive(Hash)]
enum View {
    Child(Box<ChildView>),
    Process(ProcessView),
    Unavailable(String),
}

impl BackgroundSources {
    async fn load(&self, target: &BackgroundTarget) -> View {
        let view = match (target.kind, self.controller.as_ref()) {
            (LocalAgentKind::ExecSession, _) => self
                .exec_sessions
                .background_session_snapshot(&target.id)
                .await
                .map(|snapshot| View::Process(ProcessView::of_command(&snapshot))),
            (LocalAgentKind::Delegated, Some(controller)) => ChildView::load(controller, &target.id)
                .await
                .map(|view| View::Child(Box::new(view))),
            (LocalAgentKind::Background, Some(controller)) => controller
                .background_snapshot(&target.id)
                .await
                .map(|snapshot| View::Process(ProcessView::of_subprocess(&snapshot))),
            (_, None) => Err(anyhow::anyhow!("subagents are not active in this session")),
        };
        view.unwrap_or_else(|error| View::Unavailable(format!("Nothing to show: {error:#}")))
    }
}

impl View {
    fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish()
    }

    fn pause(&self, live_interval: Duration) -> Duration {
        let live = match self {
            Self::Child(child) => child.is_live(),
            Self::Process(process) => process.is_live_command(),
            // The error can be temporary.
            Self::Unavailable(_) => false,
        };
        if live { live_interval } else { REST_INTERVAL }
    }

    fn render(&self, renderer: &mut AnsiRenderer, workspace: &std::path::Path) -> anyhow::Result<()> {
        match self {
            Self::Child(child) => child.render(renderer, workspace),
            Self::Process(process) => process.render(renderer),
            Self::Unavailable(reason) => render_note(renderer, reason),
        }
    }
}

/// A plain notice. It uses the info style on purpose: error and warning lines
/// are diagnostics, which bypass the capture and would reach the main transcript
/// instead of the viewer.
fn render_note(renderer: &mut AnsiRenderer, text: &str) -> anyhow::Result<()> {
    renderer.line(vtcode_tui_runtime::utils::ansi::MessageStyle::Info, text)
}

/// Serve the viewer until the session ends (the watch sender drops).
pub(super) async fn run(
    watch: BackgroundWatchReceiver,
    sources: BackgroundSources,
    handle: InlineHandle,
    renderer: AnsiRenderer,
) {
    follow(watch, sources, handle, renderer, LIVE_INTERVAL).await;
}

async fn follow(
    mut watch: BackgroundWatchReceiver,
    sources: BackgroundSources,
    handle: InlineHandle,
    mut renderer: AnsiRenderer,
    live_interval: Duration,
) {
    let mut shown: Option<u64> = None;
    let mut closed_since = None;
    loop {
        // Drop the read guard before any await: holding it would block the UI
        // thread trying to open the viewer. `has_changed` catches a request that
        // lands after the wait below ended on its timer.
        let (is_new_request, target) = {
            let request = watch.borrow_and_update();
            (request.has_changed(), request.clone())
        };
        if is_new_request {
            shown = None;
            closed_since = None;
        }
        let pause = match target {
            Some(target) => {
                let view = sources.load(&target).await;
                let fingerprint = view.fingerprint();
                if shown != Some(fingerprint) {
                    let lines = renderer
                        .capture_transcript(|renderer| view.render(renderer, &sources.workspace))
                        .unwrap_or_else(|error| {
                            tracing::warn!(%error, "Failed to render a background transcript");
                            Vec::new()
                        });
                    handle.set_background_transcript(target, lines);
                    shown = Some(fingerprint);
                }
                if matches!(&view, View::Child(child) if child.is_closed()) {
                    let since = *closed_since.get_or_insert_with(tokio::time::Instant::now);
                    (since.elapsed() < CLOSED_LINGER).then_some(REST_INTERVAL)
                } else {
                    closed_since = None;
                    Some(view.pause(live_interval))
                }
            }
            None => None,
        };
        // A closed viewer waits on the watch alone: no periodic wake-ups.
        let timer = async {
            match pause {
                Some(pause) => tokio::time::sleep(pause).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            changed = watch.changed() => {
                if changed.is_err() {
                    return;
                }
                // A new request always renders, even for the same row: the UI
                // rebuilt its viewer and holds no rows yet.
                shown = None;
                closed_since = None;
            }
            () = timer => {}
        }
    }
}

#[cfg(test)]
mod tests;
