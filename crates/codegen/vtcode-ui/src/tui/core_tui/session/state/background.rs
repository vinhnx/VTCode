//! Background and PTY activity indicators derived from session state.

use super::*;

impl Session {
    pub(crate) fn active_pty_session_count(&self) -> usize {
        self.active_pty_sessions
            .as_ref()
            .map(|counter| counter.load(Ordering::Relaxed))
            .unwrap_or(0)
    }

    pub(crate) fn has_active_foreground_pty(&self) -> bool {
        self.active_pty_session_count() > 0
    }

    /// Record the number of live background tasks from the latest local-agents
    /// refresh. Background work is asynchronous: it drives the global loading
    /// shimmer but must never look like an in-flight turn, so this is kept out
    /// of [`Self::is_running_activity`].
    pub(crate) fn set_background_activity_count(&mut self, count: usize) {
        if self.background_activity_count != count {
            self.background_activity_count = count;
            self.mark_dirty();
        }
    }

    /// Retained finished agents/processes (completed, failed, stopped, exited).
    pub(crate) fn set_background_finished_count(&mut self, count: usize) {
        if self.background_finished_count != count {
            self.background_finished_count = count;
            self.mark_dirty();
        }
    }

    /// How many of the live background tasks are delegated agents. The parent
    /// resumes when they finish, so they read as waiting, not as background.
    pub(crate) fn set_awaited_agent_count(&mut self, count: usize) {
        if self.awaited_agent_count != count {
            self.awaited_agent_count = count;
            self.mark_dirty();
        }
    }

    pub(crate) fn has_background_activity(&self) -> bool {
        self.background_activity_count > 0
    }

    pub(crate) fn has_background_history(&self) -> bool {
        self.background_finished_count > 0
    }

    pub(crate) fn set_background_indicator_hits(&mut self, hits: Vec<Rect>) {
        if self.background_indicator_hits != hits {
            self.background_indicator_hits = hits;
            self.mark_dirty();
        }
    }

    #[cfg(test)]
    pub(crate) fn background_indicator_hits(&self) -> &[Rect] {
        &self.background_indicator_hits
    }

    pub(crate) fn background_indicator_contains(&self, column: u16, row: u16) -> bool {
        let pos = Position { x: column, y: row };
        self.background_indicator_hits.iter().any(|area| area.contains(pos))
    }

    /// Input-status indicator while background tasks run. The wording contains
    /// a shimmer needle (`running `) so [`status_requires_shimmer`] animates it
    /// through the shared loading path. When nothing is live but finished
    /// history remains, show a finished summary instead so the indicator stays
    /// openable.
    ///
    /// The bottom-line copy is idle-only: while `progress` owns the transcript
    /// loading row the count moves to that row (plus a static header badge),
    /// so the composer line never blinks as turn phases toggle underneath.
    pub(crate) fn background_activity_status_text(&self) -> Option<String> {
        let plural = |count: usize| if count == 1 { "" } else { "s" };
        let agents = self.awaited_agent_count;
        let tasks = self.background_activity_count.saturating_sub(agents);
        match (agents, tasks) {
            (0, 0) => {}
            (0, _) => return Some(format!("Running {tasks} background task{}...", plural(tasks))),
            (_, 0) => return Some(format!("Waiting on {agents} agent{}...", plural(agents))),
            _ => {
                return Some(format!(
                    "Waiting on {agents} agent{}, running {tasks} background task{}...",
                    plural(agents),
                    plural(tasks)
                ));
            }
        }
        self.has_background_history().then(|| {
            format!(
                "{} agent{} finished",
                self.background_finished_count,
                if self.background_finished_count == 1 { "" } else { "s" }
            )
        })
    }

    /// Shared live-count label (`1 background`, `2 backgrounds`) for the
    /// header badge and the transcript progress suffix, so both surfaces
    /// pluralize identically and never drift back to a shorthand.
    pub(crate) fn background_count_label(count: usize) -> String {
        format!("{count} background{}", if count == 1 { "" } else { "s" })
    }

    /// Short static header badge for live background work. Finished history
    /// belongs to the bottom status line, not the top-level CLI header.
    pub(crate) fn background_header_badge_text(&self) -> Option<String> {
        self.has_background_activity()
            .then(|| format!("• {}", Self::background_count_label(self.background_activity_count)))
    }

    pub(crate) fn background_shortcut_label(&self) -> &str {
        self.primary_binding_label(Action::BackgroundOperation).unwrap_or("Ctrl+B")
    }

    pub(crate) fn foreground_pty_background_hint(&self) -> Option<String> {
        // The shared foreground counter covers both PTY and pipe exec sessions
        // (see `ExecSessionManager::insert_session`); the name stays `pty` for
        // surgical compatibility with existing callers.
        self.has_active_foreground_pty()
            .then(|| format!("{} background", self.background_shortcut_label()))
    }

    pub(super) fn active_pty_status_text(&self) -> Option<&'static str> {
        self.has_active_foreground_pty().then_some(ACTIVE_PTY_STATUS_TEXT)
    }

    /// Semantic loading indicator derived from the status text and activity
    /// state, without the animation policy. Animation-side gating belongs to
    /// the appearance settings; loading classification must not depend on
    /// accessibility settings. A blocked turn is quiescent and commandable,
    /// so the persistent blocked label never looks like loading.
    fn status_indicator_active(&self) -> bool {
        self.activity_state.is_busy()
            || (!matches!(self.activity_state, ActivityState::Blocked)
                && status_requires_shimmer(self.animation_status_text()))
    }

    pub(crate) fn has_status_spinner(&self) -> bool {
        self.appearance.should_animate_progress_status() && self.status_indicator_active()
    }

    pub(crate) fn is_shimmer_active(&self) -> bool {
        self.has_status_spinner() || self.thinking_spinner.is_active
    }

    /// Whether any canonical global loading observer is live, independent of
    /// whether accessibility policy currently animates it.
    pub(crate) fn loading_activity_active(&self) -> bool {
        vtcode_commons::ui_protocol::LoadingActivity {
            blocked: matches!(self.activity_state, ActivityState::Blocked),
            turn: self.status_indicator_active(),
            thinking: self.thinking_spinner.is_active,
            progress: self.progress.is_animated(),
            background: self.background_status_shimmer_active(),
        }
        .is_active()
    }
}
