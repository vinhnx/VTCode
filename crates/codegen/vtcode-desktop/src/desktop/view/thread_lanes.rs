//! Threads that stay open side by side.
//!
//! One service process holds one thread, so every open thread has a process of
//! its own. The view shows one of them; a [`ThreadLane`] carries everything
//! that belongs to a thread, and switching swaps the shown lane with a parked
//! one. A parked thread keeps running: its events wait in order and are
//! replayed through the normal handlers when the user returns, so there is one
//! implementation of what an event does. Only what other surfaces show about a
//! parked thread is tracked as its events arrive (see [`LaneProgress`]).

use super::super::notifications::BackgroundAgentActivity;
use super::*;
use std::collections::VecDeque;
use vtcode_exec_events::ThreadEvent;

mod drain;
mod owed;
mod progress;
mod replay;

use owed::{OwedAnswers, is_window_response};
use progress::LaneProgress;

/// Threads with nothing left to do that keep their service, so returning to a
/// recent one is instant. A thread that still works is never counted.
const MAX_IDLE_PARKED: usize = 3;

/// An event that arrived while its thread was parked.
pub(super) struct ReceivedEvent {
    pub(super) at: Instant,
    pub(super) event: BackendEvent,
}

/// Whether the drain task of a lane has more to do.
pub(super) enum LaneDrain {
    /// Every waiting event was taken.
    Empty,
    /// The batch was full, so more may wait.
    More,
    /// The lane is gone, and its task ends.
    Gone,
}

/// A thread that is loading into the shown lane.
pub(super) struct OpeningThread {
    target: String,
    /// The thread to return to when the load fails.
    previous: Option<String>,
    /// The tab did not exist before, so a failed load takes it away again.
    added_tab: bool,
    /// The load went out.
    sent: bool,
}

#[cfg(test)]
impl OpeningThread {
    pub(super) fn for_test(target: &str) -> Self {
        Self {
            target: target.into(),
            previous: None,
            added_tab: true,
            sent: false,
        }
    }
}

/// Everything that belongs to one thread and its service.
pub(super) struct ThreadLane {
    id: u64,
    backend: Option<BackendHandle>,
    event_rx: Receiver<BackendEvent>,
    event_tx: BackendEventSender,
    event_drain_task: Option<Task<()>>,
    replay: VecDeque<ReceivedEvent>,
    selected_session_id: Option<String>,
    active_primary_agent_display: Option<ActivePrimaryAgentDisplay>,
    transcript: Transcript,
    message_scroller: Entity<MessageScrollerState>,
    transcript_layout_settled: bool,
    restored_history: RestoredHistoryState,
    session_load: SessionLoadState,
    turn_lifecycle: TurnLifecycleState,
    turn_content_seen: bool,
    prompt_queue: PromptQueueState,
    goal_bar: GoalBarState,
    tracker_snapshot: Option<vtcode_exec_events::tracker::TrackerSnapshot>,
    plan_pane: PlanPaneState,
    activity: ActivityPaneState,
    interaction_panel: InteractionPanelState,
    submissions: SubmissionDraftsState,
    attachment_panel: AttachmentPanelState,
    last_usage: Option<vtcode_exec_events::Usage>,
    context_usage: Option<(u64, u64)>,
    background_activity_count: usize,
    ui_progress_active: bool,
    running: bool,
    status: String,
    error: Option<String>,
    configuration: Option<ConfigurationSnapshot>,
    pending_permission_choice: Option<protocol::PermissionMode>,
    service_info: Option<protocol::InitializeResult>,
    models: Vec<protocol::ModelInfo>,
}

/// A thread that is open but not shown.
pub(super) struct ParkedThread {
    session_id: String,
    lane: ThreadLane,
    progress: LaneProgress,
    last_shown: Instant,
}

impl ParkedThread {
    /// Whether the service may stop without losing work or a message.
    fn can_close(&self) -> bool {
        !self.progress.holds_work() && !self.progress.unsent && self.lane.submissions.retained_submission.is_none()
    }

    /// Whether the thread may close unasked: a later load shows all it holds.
    fn is_idle(&self) -> bool {
        self.can_close() && self.lane.attachment_panel.attachments.is_empty()
    }
}

/// A service that was told to stop. It holds the lock of its thread until it
/// exits, so nothing else may open or delete the thread before that.
pub(super) struct ClosingService {
    id: u64,
    session_id: Option<String>,
    /// Held until the update that the service installs has ended.
    installing: Option<BackendHandle>,
    event_rx: Receiver<BackendEvent>,
    event_drain_task: Option<Task<()>>,
    /// Delete the thread once its lock is free.
    then_delete: bool,
}

/// Lanes that are not shown.
#[derive(Default)]
pub(crate) struct ThreadLanes {
    /// Identity of the shown lane.
    shown: u64,
    last_id: u64,
    parked: Vec<ParkedThread>,
    closing: Vec<ClosingService>,
    /// Events of the shown thread from the time it was parked, oldest first.
    pub(super) replay: VecDeque<ReceivedEvent>,
    /// When the event in hand arrived, while it is a replayed one.
    pub(super) replay_clock: Option<Instant>,
    owed: OwedAnswers,
    /// The hidden lane whose answer is in hand.
    answering: Option<u64>,
}

impl ThreadLanes {
    /// Identity of the shown lane.
    pub(super) fn shown(&self) -> u64 {
        self.shown
    }

    /// Remember that the shown service has to answer this request.
    pub(super) fn requested(&self, method: &str) {
        self.owed.requested(self.shown, method);
    }

    /// Note what the shown service answered.
    pub(super) fn shown_answered(&self, event: &BackendEvent) {
        self.owed.answered(self.shown, event);
    }

    /// Whether a service other than the one that speaks now installs an update.
    pub(super) fn another_installs(&self) -> bool {
        let speaker = self.answering.unwrap_or(self.shown);
        self.owed.installer().is_some_and(|lane| lane != speaker)
    }
}

impl DesktopView {
    /// The time the event in hand arrived.
    pub(super) fn event_time(&self) -> Instant {
        self.lanes.replay_clock.unwrap_or_else(Instant::now)
    }

    fn parked(&self, session_id: &str) -> Option<&ParkedThread> {
        self.lanes.parked.iter().find(|thread| thread.session_id == session_id)
    }

    /// Whether a turn of this thread runs now, shown or not.
    pub(super) fn is_session_running(&self, session_id: &str) -> bool {
        if self.selected_session_id.as_deref() == Some(session_id) {
            return self.running;
        }
        self.parked(session_id).is_some_and(|thread| thread.progress.running)
    }

    /// Why this thread needs the user. What a parked thread reported is newer
    /// than the saved list.
    pub(super) fn session_attention(&self, session: &SessionSummary) -> Option<protocol::SessionAttentionKind> {
        match self.parked(&session.session_id) {
            Some(thread) => thread.progress.attention,
            None => session.needs_attention,
        }
    }

    /// Whether this thread is open here, so the list keeps it even before the
    /// archive knows it.
    pub(super) fn is_session_parked(&self, session_id: &str) -> bool {
        self.parked(session_id).is_some()
    }

    /// Parked threads whose work a quit or a workspace switch would end.
    pub(super) fn busy_parked_threads(&self) -> usize {
        self.lanes.parked.iter().filter(|thread| !thread.can_close()).count()
    }

    /// Whether another thread may be shown now. A running turn does not matter:
    /// it goes on in its own service. A transition whose answer changes the
    /// shown thread does.
    pub(super) fn thread_switch_allowed(&self) -> bool {
        let transition_done = match self.session_load.session_request {
            None | Some(protocol::method::SESSION_LOAD) => true,
            // The first service of the window also discovers the workspace.
            Some(protocol::method::INITIALIZE) => self.service_info.is_some(),
            Some(_) => false,
        };
        transition_done
            && self.pending_workspace.is_none()
            && !self.workspace_selection.workspace_selection_pending
            && self.submissions.first_submission.is_none()
            && !self.running_switch_pending()
            && !self.config_page.secret_save_pending
            && (self.backend.is_some() || !self.lanes.parked.is_empty())
    }

    /// Whether leaving closes the shown lane because a load has replaced what it
    /// held. A load that the service works on finishes in the background, so a
    /// quick return finds it.
    fn leaving_discards_load(&self) -> bool {
        let load = &self.session_load;
        load.session_load_task.is_some()
            || match &load.opening {
                Some(opening) => !opening.sent,
                None => load.session_request.is_some(),
            }
    }

    /// A draft that waits in a lane which cannot be parked would be lost.
    fn draft_blocks_leaving(&mut self, cx: &mut Context<Self>) -> bool {
        let blocked = self.submissions.retained_submission.is_some()
            && (self.selected_session_id.is_none() || self.leaving_discards_load());
        if blocked {
            self.error = Some(rust_i18n::t!("app.session.unsent_blocks_change").to_string());
            cx.notify();
        }
        blocked
    }

    /// Open a thread the user picked, or a blank one. The pick overtakes a Back
    /// or Forward that still loads, so the history does not move to its target.
    pub(super) fn open_picked_thread(&mut self, target: Option<String>, cx: &mut Context<Self>) -> bool {
        let overtaken = self.pending_navigation.take_if(|pending| !pending.workspace_switch);
        let opened = match target {
            Some(session_id) => self.open_thread(session_id, cx),
            None => self.open_blank_thread(cx),
        };
        if !opened && overtaken.is_some() {
            self.pending_navigation = overtaken;
        }
        opened
    }

    /// Show a thread. One that is open comes back at once; any other loads into
    /// a service of its own while the thread shown before goes on.
    pub(super) fn open_thread(&mut self, target: String, cx: &mut Context<Self>) -> bool {
        if self.selected_session_id.as_deref() == Some(target.as_str()) {
            return self.session_load.opening.is_none() && self.load_session(target, cx);
        }
        if !self.thread_switch_allowed() || self.draft_blocks_leaving(cx) {
            return false;
        }
        if let Some(index) = self.lanes.parked.iter().position(|thread| thread.session_id == target) {
            let thread = self.lanes.parked.remove(index);
            self.show_lane(thread.lane, cx);
            return true;
        }
        let blank = self.selected_session_id.is_none()
            && self.backend.is_some()
            && self.session_load.session_request != Some(protocol::method::SESSION_LOAD);
        if !blank {
            return self.open_in_new_service(Some(target), cx);
        }
        self.begin_opening(target, None, cx);
        self.selected_session_id.is_some()
    }

    /// Show an empty thread, leaving the current one open.
    pub(super) fn open_blank_thread(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.thread_switch_allowed() || self.draft_blocks_leaving(cx) || !self.open_in_new_service(None, cx) {
            return false;
        }
        self.commit_navigation();
        self.open_side_pane_for_empty_session(cx);
        true
    }

    fn open_in_new_service(&mut self, target: Option<String>, cx: &mut Context<Self>) -> bool {
        let Some(workspace) = self.workspace.clone() else {
            return false;
        };
        // A load that is overtaken shows nothing to return to.
        let previous = match &self.session_load.opening {
            Some(opening) => opening.previous.clone(),
            None => self.selected_session_id.clone(),
        };
        let mut lane = self.fresh_lane(cx);
        let backend = match launch_thread_service(workspace, lane.event_tx.clone()) {
            Ok(backend) => backend,
            Err(error) => {
                self.report_service_launch_failure(error);
                cx.notify();
                return false;
            }
        };
        if target.is_none() {
            // The composer text goes along to the new thread, and so do the
            // files that belong to it.
            std::mem::swap(&mut lane.attachment_panel, &mut self.attachment_panel);
        }
        self.leave_for(lane, cx);
        self.initialize_backend(backend);
        if self.backend.is_none() {
            let previous = previous.and_then(|id| self.take_parked(&id));
            self.replace_failed_lane(previous, cx);
            return false;
        }
        match target {
            Some(target) => self.begin_opening(target, previous, cx),
            None => self.status = rust_i18n::t!(i18n::SESSION_THREAD_READY).to_string(),
        }
        cx.notify();
        true
    }

    fn fresh_lane(&mut self, cx: &mut Context<Self>) -> ThreadLane {
        let (event_tx, event_rx) = BackendEventSender::channel(UI_EVENT_CAPACITY);
        self.lanes.last_id += 1;
        let id = self.lanes.last_id;
        let event_drain_task = Some(Self::spawn_lane_drain(id, event_tx.clone(), cx));
        // Same workspace, same executable: what the shown service reported holds
        // until the new one answers, so no control goes dark. The permission mode
        // is not among it: every service starts with its own, and a prompt must
        // not go out before the one the user chose is in force.
        let configuration = self
            .configuration
            .clone()
            .map(|configuration| ConfigurationSnapshot { session_options: None, ..configuration });
        let mut activity = ActivityPaneState::default();
        activity.finished_collapsed = self.activity.finished_collapsed;
        ThreadLane {
            id,
            backend: None,
            event_rx,
            event_tx,
            event_drain_task,
            replay: VecDeque::new(),
            selected_session_id: None,
            active_primary_agent_display: None,
            transcript: Transcript::default(),
            message_scroller: cx.new(|cx| MessageScrollerState::new(0, cx)),
            transcript_layout_settled: false,
            restored_history: RestoredHistoryState::default(),
            session_load: SessionLoadState::default(),
            turn_lifecycle: TurnLifecycleState::default(),
            turn_content_seen: false,
            prompt_queue: PromptQueueState::default(),
            goal_bar: GoalBarState::default(),
            tracker_snapshot: None,
            plan_pane: PlanPaneState::default(),
            activity,
            interaction_panel: InteractionPanelState::new(cx),
            submissions: SubmissionDraftsState::default(),
            attachment_panel: AttachmentPanelState::new(cx),
            last_usage: None,
            context_usage: None,
            background_activity_count: 0,
            ui_progress_active: false,
            running: false,
            status: String::new(),
            error: None,
            configuration,
            pending_permission_choice: None,
            service_info: self.service_info.clone(),
            models: self.models.clone(),
        }
    }

    /// Exchange the shown thread with `lane`. The one-second tickers belong to
    /// the window: they read whichever thread is shown.
    fn swap_lane(&mut self, lane: &mut ThreadLane) {
        macro_rules! swap_fields {
            ($($field:ident),+ $(,)?) => {
                $(std::mem::swap(&mut self.$field, &mut lane.$field);)+
            };
        }
        swap_fields!(
            backend,
            event_rx,
            event_tx,
            event_drain_task,
            selected_session_id,
            active_primary_agent_display,
            transcript,
            message_scroller,
            restored_history,
            session_load,
            turn_lifecycle,
            turn_content_seen,
            prompt_queue,
            goal_bar,
            tracker_snapshot,
            plan_pane,
            activity,
            interaction_panel,
            submissions,
            attachment_panel,
            last_usage,
            context_usage,
            background_activity_count,
            ui_progress_active,
            running,
            status,
            error,
            configuration,
            pending_permission_choice,
            service_info,
            models,
        );
        std::mem::swap(&mut self.lanes.shown, &mut lane.id);
        std::mem::swap(&mut self.lanes.replay, &mut lane.replay);
        std::mem::swap(&mut self.transcript_view.transcript_layout_settled, &mut lane.transcript_layout_settled);
        std::mem::swap(&mut self.goal_bar.goal_tick_task, &mut lane.goal_bar.goal_tick_task);
        std::mem::swap(&mut self.turn_lifecycle.shimmer_tick_task, &mut lane.turn_lifecycle.shimmer_tick_task);
    }

    /// Show `lane`, and park the thread shown before, or close its service when
    /// there is nothing to come back to.
    fn leave_for(&mut self, mut lane: ThreadLane, cx: &mut Context<Self>) {
        let discard = self.leaving_discards_load();
        self.settle_shown_thread(cx);
        let mut progress = self.shown_progress();
        self.swap_lane(&mut lane);
        // The user left before the thread had caught up.
        for waiting in &lane.replay {
            let _reported = progress.observe(&waiting.event);
        }
        let has_draft = lane.submissions.retained_submission.is_some();
        match lane.selected_session_id.clone() {
            Some(session_id) if !discard && (lane.backend.is_some() || has_draft || progress.unsent) => {
                self.lanes.parked.push(ParkedThread {
                    session_id,
                    lane,
                    progress,
                    last_shown: Instant::now(),
                });
                self.trim_idle_threads();
            }
            _ => {
                if lane.backend.is_none() {
                    self.settle_lost_answers(lane.id, cx);
                }
                self.close_lane(lane, false);
            }
        }
    }

    fn shown_progress(&self) -> LaneProgress {
        LaneProgress {
            running: self.running,
            turn: self.turn_lifecycle.active_turn_id.clone(),
            queued: self.prompt_queue.queue_depth.max(self.prompt_queue.queued_submissions.len()),
            background: self.background_activity_count > 0
                || self.activity.entries().iter().any(|entry| entry.state.is_live()),
            // A saved goal says nothing about work: its service can have crashed.
            goal_active: self.goal_bar.goal_live
                && self
                    .goal_bar
                    .goal_snapshot
                    .as_ref()
                    .is_some_and(|goal| goal.state == vtcode_exec_events::goal::GoalState::Active),
            attention: match (&self.interaction_panel.interaction, &self.selected_session_id) {
                (Some(_), _) => Some(protocol::SessionAttentionKind::AwaitingInput),
                (None, Some(shown)) => self
                    .session_list
                    .sessions
                    .iter()
                    .find(|session| session.session_id == *shown)
                    .and_then(|session| session.needs_attention),
                (None, None) => None,
            },
            submitting: self.submissions.pending_submission.is_some(),
            unsent: false,
        }
    }

    /// End what cannot outlive the time a thread is shown: control of the
    /// browser page, page loads, and state that names its rows.
    fn settle_shown_thread(&mut self, cx: &mut Context<Self>) {
        self.end_web_control();
        self.interrupt_quit_confirm();
        self.interrupt_armed_running_switch();
        self.cancel_session_load_task();
        self.session_load.output_page_pending = None;
        self.session_load.output_page_task = None;
        self.session_load.output_page_error = None;
        self.attachment_panel.attachments_picker_task = None;
        self.attachment_panel.attachments_task = None;
        self.attachment_panel.attachments_picker_open = false;
        self.prompt_queue.editing_queue_echo_id = None;
        if self.interaction_panel.interaction.is_some() {
            self.interaction_panel.parked_answer = Some(self.question_answer.read(cx).value().to_string());
        }
        self.output_viewer = None;
        self.output_viewer_trigger_focus.borrow_mut().clear();
        self.review_screen.clear();
        self.clear_transcript_marks();
    }

    /// Show an open thread, and catch up with what happened meanwhile.
    fn show_lane(&mut self, lane: ThreadLane, cx: &mut Context<Self>) {
        // A blank thread closes when it is left. Its files stay with the
        // composer text that they belong to.
        let mut staged = Vec::new();
        if self.selected_session_id.is_none() {
            for attachment in std::mem::take(&mut self.attachment_panel.attachments) {
                let thumbnail = self.attachment_panel.attachment_thumbnails.remove(&attachment.path);
                staged.push((attachment, thumbnail));
            }
        }
        self.leave_for(lane, cx);
        for (attachment, thumbnail) in staged {
            let _fits = self.stage_attachment(attachment, thumbnail);
        }
        if let Some(session_id) = self.selected_session_id.clone() {
            self.ensure_tab(session_id);
        }
        self.commit_navigation();
        self.settle_side_pane_for_loaded_session(cx);
        self.event_tx.wake();
        cx.notify();
    }

    /// The destination is shown: move the history cursor to it.
    fn commit_navigation(&mut self) {
        match self.pending_navigation.take() {
            Some(pending) => {
                let _moved = self.navigation_history.navigate_to(pending.target_index);
            }
            None => self.record_current_navigation(),
        }
    }

    fn take_parked(&mut self, session_id: &str) -> Option<ThreadLane> {
        let index = self.lanes.parked.iter().position(|thread| thread.session_id == session_id)?;
        Some(self.lanes.parked.remove(index).lane)
    }

    fn begin_opening(&mut self, target: String, previous: Option<String>, cx: &mut Context<Self>) {
        let added_tab = !self.session_list.open_tabs.contains(&target);
        // The tab and the title follow the click, not the load.
        self.selected_session_id = Some(target.clone());
        self.ensure_tab(target.clone());
        self.status = rust_i18n::t!("app.session.updating_session").to_string();
        self.session_load.opening = Some(OpeningThread { target, previous, added_tab, sent: false });
        self.advance_opening(cx);
        cx.notify();
    }

    /// Send the waiting load once the service is ready and the thread is free.
    pub(super) fn advance_opening(&mut self, cx: &mut Context<Self>) {
        let Some(opening) = self.session_load.opening.as_ref() else {
            return;
        };
        if opening.sent || self.session_load.session_request.is_some() {
            return;
        }
        let target = opening.target.clone();
        if self.is_closing(&target) {
            return;
        }
        if let Some(opening) = self.session_load.opening.as_mut() {
            opening.sent = true;
        }
        if !self.load_session(target, cx) {
            self.abandon_opening(cx);
        }
    }

    /// The load failed: return to the thread shown before, with the reason.
    pub(super) fn abandon_opening(&mut self, cx: &mut Context<Self>) {
        let Some(opening) = self.session_load.opening.take() else {
            return;
        };
        self.fail_pending_navigation();
        if opening.added_tab {
            self.remove_tab(&opening.target);
        }
        // Nothing of the target was shown, so its lane has nothing to park.
        self.selected_session_id = None;
        let previous = opening.previous.and_then(|id| self.take_parked(&id));
        self.replace_failed_lane(previous, cx);
    }

    fn replace_failed_lane(&mut self, previous: Option<ThreadLane>, cx: &mut Context<Self>) {
        let error = self.error.take();
        let status = std::mem::take(&mut self.status);
        if let Some(lane) = previous {
            self.show_lane(lane, cx);
        }
        self.error = error;
        self.status = status;
        cx.notify();
    }

    fn is_closing(&self, session_id: &str) -> bool {
        self.lanes
            .closing
            .iter()
            .any(|service| service.session_id.as_deref() == Some(session_id))
    }

    /// Stop the service of a lane. Dropping its handle asks the transport to
    /// shut the process down, which would abort an update that it installs.
    fn close_lane(&mut self, lane: ThreadLane, then_delete: bool) {
        let Some(backend) = lane.backend else {
            detach_task_slot(&mut { lane.event_drain_task });
            return;
        };
        let installing = (self.lanes.owed.installer() == Some(lane.id)).then_some(backend);
        self.lanes.closing.push(ClosingService {
            id: lane.id,
            session_id: lane.selected_session_id,
            installing,
            event_rx: lane.event_rx,
            event_drain_task: lane.event_drain_task,
            then_delete,
        });
    }

    fn trim_idle_threads(&mut self) {
        let installer = self.lanes.owed.installer();
        loop {
            let idle = self
                .lanes
                .parked
                .iter()
                .filter(|thread| thread.is_idle() && installer != Some(thread.lane.id));
            if idle.clone().count() <= MAX_IDLE_PARKED {
                return;
            }
            let Some(oldest) = idle.min_by_key(|thread| thread.last_shown).map(|thread| thread.lane.id) else {
                return;
            };
            self.close_parked_where(|thread| thread.lane.id == oldest);
        }
    }

    fn close_parked_where(&mut self, wanted: impl Fn(&ParkedThread) -> bool) {
        let mut index = 0;
        while let Some(thread) = self.lanes.parked.get(index) {
            if wanted(thread) {
                let thread = self.lanes.parked.remove(index);
                self.close_lane(thread.lane, false);
            } else {
                index += 1;
            }
        }
    }

    /// Stop every parked service that has nothing left to do.
    pub(super) fn close_idle_threads(&mut self) {
        self.close_parked_where(ParkedThread::can_close);
    }

    /// Stop the parked threads that no tab shows. A thread that still works
    /// goes on and stays in the sidebar.
    pub(super) fn release_untabbed_threads(&mut self) {
        let returning = self.session_load.opening.as_ref().and_then(|opening| opening.previous.clone());
        let tabs = self.session_list.open_tabs.clone();
        let installer = self.lanes.owed.installer();
        self.close_parked_where(|thread| {
            thread.is_idle()
                && installer != Some(thread.lane.id)
                && !tabs.contains(&thread.session_id)
                && returning.as_ref() != Some(&thread.session_id)
        });
    }

    /// Delete a thread the user confirmed. Its service, when it has one here,
    /// must exit first because it holds the lock.
    pub(super) fn delete_thread(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.storage.error = None;
        if self.parked(session_id).is_some_and(|thread| thread.progress.holds_work()) {
            self.error = Some(rust_i18n::t!("app.session.delete_running_blocked").to_string());
        } else if let Some(lane) = self.take_parked(session_id) {
            let released = lane.backend.is_none();
            self.close_lane(lane, true);
            if released {
                self.request_thread_delete(session_id);
            }
        } else if let Some(service) = self
            .lanes
            .closing
            .iter_mut()
            .find(|service| service.session_id.as_deref() == Some(session_id))
        {
            service.then_delete = true;
        } else {
            self.request_thread_delete(session_id);
        }
        cx.notify();
    }

    fn request_thread_delete(&self, session_id: &str) {
        let _sent = self.request(protocol::method::SESSION_DELETE, json!({ keys::SESSION_ID: session_id }));
    }
}

#[cfg(not(test))]
use super::super::transport::launch_backend as launch_thread_service;

/// Tests get a service that only records what it was asked.
#[cfg(test)]
#[expect(clippy::unnecessary_wraps, reason = "stands in for the fallible launcher")]
fn launch_thread_service(_workspace: PathBuf, events: BackendEventSender) -> Result<BackendHandle, String> {
    let (commands, requests) = mpsc::channel(16);
    test_services::LAUNCHED.with_borrow_mut(|launched| {
        launched.push_back(test_services::FakeService { requests, events });
    });
    Ok(BackendHandle { commands })
}

#[cfg(test)]
pub(super) mod test_services {
    use super::*;

    /// The far end of a service that a thread switch started.
    pub(in crate::desktop::view) struct FakeService {
        pub(in crate::desktop::view) requests: mpsc::Receiver<BackendCommand>,
        pub(in crate::desktop::view) events: BackendEventSender,
    }

    std::thread_local! {
        pub(super) static LAUNCHED: RefCell<VecDeque<FakeService>> = const { RefCell::new(VecDeque::new()) };
    }

    /// A handshake that this app accepts.
    pub(in crate::desktop::view) fn accepted_handshake() -> Value {
        json!({
            "protocol": protocol::PROTOCOL_VERSION,
            "workspace": std::env::temp_dir(),
            "serverVersion": "test",
        })
    }

    /// The oldest service started since the last call.
    pub(in crate::desktop::view) fn take_launched() -> Option<FakeService> {
        LAUNCHED.with_borrow_mut(VecDeque::pop_front)
    }
}
