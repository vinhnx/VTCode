//! Taking the events of every open thread, shown or not.

use super::*;

impl DesktopView {
    /// One task per lane, for as long as its service lives, whether or not the
    /// thread is shown.
    pub(in super::super) fn spawn_lane_drain(
        id: u64,
        event_tx: BackendEventSender,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |weak_view, cx| {
            loop {
                event_tx.notified().await;
                match weak_view.update_in(cx, |view, window, cx| view.drain_lane(id, window, cx)) {
                    Ok(LaneDrain::Empty) => {}
                    Ok(LaneDrain::More) => event_tx.wake(),
                    Ok(LaneDrain::Gone) | Err(_) => break,
                }
            }
        })
    }

    pub(in super::super) fn start_event_drain(&mut self, cx: &mut Context<Self>) {
        if self.event_drain_task.is_none() {
            self.event_drain_task = Some(Self::spawn_lane_drain(self.lanes.shown, self.event_tx.clone(), cx));
        }
    }

    fn drain_lane(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> LaneDrain {
        if self.lanes.shown == id {
            let more = self.drain_events(window, cx);
            if self.lanes.shown == id {
                return if more { LaneDrain::More } else { LaneDrain::Empty };
            }
            // A failed load gave way to the thread before it, which waits.
            self.event_tx.wake();
        }
        if let Some(index) = self.lanes.parked.iter().position(|thread| thread.lane.id == id) {
            return self.drain_parked(index, window, cx);
        }
        self.drain_closing(id, cx)
    }

    /// Take the waiting events of a parked thread. The channel is bounded and
    /// the service blocks when it is full, so this must not wait for the user.
    fn drain_parked(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> LaneDrain {
        let mut window_events = Vec::new();
        let mut news = Vec::new();
        let mut taken = 0;
        let mut turn_ended = false;
        let mut lost = false;
        let Some(thread) = self.lanes.parked.get_mut(index) else {
            return LaneDrain::Gone;
        };
        let id = thread.lane.id;
        let session_id = thread.session_id.clone();
        let before = thread.progress.clone();
        while taken < UI_EVENT_CAPACITY
            && let Ok(event) = thread.lane.event_rx.try_recv()
        {
            taken += 1;
            if let BackendEvent::Browser(request) = &event {
                // The page belongs to the thread on screen.
                if let Some(backend) = &thread.lane.backend {
                    web_control::refuse_hidden_thread(backend, request.clone());
                }
                continue;
            }
            if is_window_response(&event) {
                window_events.push(event);
                continue;
            }
            let was_running = thread.progress.running;
            lost |= matches!(event, BackendEvent::Exited { .. } | BackendEvent::LaunchFailed(_));
            if let Some(activity) = thread.progress.observe(&event) {
                news.push((activity, news_key(&session_id, &event)));
            }
            turn_ended |= was_running && !thread.progress.running;
            replay::remember(&mut thread.lane.replay, ReceivedEvent { at: Instant::now(), event });
        }
        if lost {
            // Nothing else reports that the service is gone, so whoever closes
            // the thread must not wait for it.
            thread.lane.backend = None;
        }
        let after = thread.progress.clone();
        // Without its service and without work to report there is nothing to
        // return to that a load would not show.
        let empty = lost && thread.is_idle() && after.attention.is_none();
        if empty {
            let mut lane = self.lanes.parked.remove(index).lane;
            detach_task_slot(&mut lane.event_drain_task);
        }
        let answered = !window_events.is_empty();
        self.apply_hidden_answers(id, window_events, cx);
        if lost {
            self.settle_lost_answers(id, cx);
        }
        if turn_ended {
            self.set_session_completed(&session_id, after.attention.is_none());
            self.workspace_disk_changed(cx);
        }
        for (activity, key) in news {
            let target = NotificationTarget::Thread { session_id: session_id.clone() };
            self.deliver_agent_activity(activity, target, key, true, window, cx);
        }
        if before != after || answered {
            self.trim_idle_threads();
            cx.notify();
        }
        match (empty, taken == UI_EVENT_CAPACITY) {
            (true, _) => LaneDrain::Gone,
            (false, true) => LaneDrain::More,
            (false, false) => LaneDrain::Empty,
        }
    }

    /// Apply what a hidden service answered to the window.
    fn apply_hidden_answers(&mut self, lane: u64, events: Vec<BackendEvent>, cx: &mut Context<Self>) {
        for event in events {
            self.lanes.owed.answered(lane, &event);
            self.lanes.answering = Some(lane);
            let _changed = self.handle_backend_event_tracked(event, cx);
            self.lanes.answering = None;
            cx.notify();
        }
    }

    fn drain_closing(&mut self, id: u64, cx: &mut Context<Self>) -> LaneDrain {
        let Some(index) = self.lanes.closing.iter().position(|service| service.id == id) else {
            return LaneDrain::Gone;
        };
        let mut exited = false;
        let mut window_events = Vec::new();
        if let Some(service) = self.lanes.closing.get(index) {
            for event in service.event_rx.try_iter() {
                exited |= matches!(event, BackendEvent::Exited { .. } | BackendEvent::LaunchFailed(_));
                if is_window_response(&event) {
                    window_events.push(event);
                }
            }
        }
        self.apply_hidden_answers(id, window_events, cx);
        if self.lanes.owed.installer() != Some(id)
            && let Some(service) = self.lanes.closing.get_mut(index)
        {
            service.installing = None;
        }
        if !exited {
            return LaneDrain::Empty;
        }
        self.settle_lost_answers(id, cx);
        let mut service = self.lanes.closing.remove(index);
        detach_task_slot(&mut service.event_drain_task);
        if service.then_delete
            && let Some(session_id) = &service.session_id
        {
            self.request_thread_delete(session_id);
        }
        self.advance_opening(cx);
        LaneDrain::Gone
    }
}

/// Names the turn or the question, so one event makes one notification.
fn news_key(session_id: &str, event: &BackendEvent) -> String {
    match event {
        BackendEvent::Interaction(interaction) => format!("interaction:{}", interaction.interaction_id),
        BackendEvent::ThreadEvent(notification) => {
            format!("thread:{session_id}:{}", notification.turn_id.as_deref().unwrap_or_default())
        }
        BackendEvent::Exited { .. } | BackendEvent::LaunchFailed(_) => format!("service:{session_id}"),
        _ => format!("thread:{session_id}"),
    }
}
