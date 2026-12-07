//! Session lifecycle: change guards, load/restore, history and output paging.

use super::super::output_sections::human_output_text;
use super::*;

/// First page of the recent-thread list; "show more" grows by the same step.
pub(super) const SESSION_LIST_PAGE_SIZE: usize = 50;

/// Retain the exact submitted content until the service accepts it.
#[derive(Debug)]
pub(super) struct SubmissionDraft {
    pub(super) prompt: String,
    pub(super) attachments: Vec<protocol::TurnAttachment>,
    pub(super) echo_id: String,
    pub(super) delivery_uncertain: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PendingOutputPage {
    pub(super) request_id: String,
    pub(super) session_id: String,
    pub(super) item_id: String,
    pub(super) offset: u64,
}

pub(super) fn valid_session_output_page(
    page: &SessionOutputPage,
    pending: &PendingOutputPage,
    cursor: &SessionOutputCursor,
) -> bool {
    let Some(byte_delta) = page.next_offset.checked_sub(page.offset) else {
        return false;
    };
    page.session_id == pending.session_id
        && page.request_id == pending.request_id
        && page.item_id == pending.item_id
        && page.offset == pending.offset
        && page.total_bytes == cursor.total_bytes
        && page.offset == cursor.next_offset
        && page.next_offset > page.offset
        && page.next_offset <= page.total_bytes
        && byte_delta <= protocol::MAX_SESSION_OUTPUT_PAGE_BYTES as u64
        && page.text.len() <= protocol::MAX_SESSION_OUTPUT_PAGE_BYTES
        && page.has_more == (page.next_offset < page.total_bytes)
        && byte_delta == page.text.len() as u64
}

pub(super) fn append_restored_output_page(
    item: &mut TranscriptItem,
    pages_by_item: &mut HashMap<String, Vec<gpui_kit::SharedString>>,
    page: &mut SessionOutputPage,
) -> bool {
    let Some(current_output) = item.output.as_ref() else {
        return false;
    };
    let current_preview = current_output
        .strip_suffix(protocol::RESTORED_OUTPUT_TRUNCATION_SUFFIX)
        .unwrap_or(current_output.as_ref());
    let pages = pages_by_item
        .entry(item.output_item_id.clone().unwrap_or_else(|| item.id.clone()))
        .or_insert_with(|| vec![current_preview.into()]);

    let mut next_preview = String::with_capacity(
        current_preview
            .len()
            .saturating_add(page.text.len())
            .saturating_add(protocol::RESTORED_OUTPUT_TRUNCATION_SUFFIX.len()),
    );
    next_preview.push_str(current_preview);
    next_preview.push_str(&page.text);
    // Pages arrive raw from the service and are stored raw below; the join is
    // stripped here so the preview stays human (a block straddling the page
    // boundary only completes in the join). Cursor offsets are service bytes
    // and never derive from this display text. Idempotent.
    let joined: gpui_kit::SharedString = human_output_text(&next_preview).into();
    let mut next_preview = inspector::output_tail(&joined).to_string();
    if page.has_more {
        next_preview.push_str(protocol::RESTORED_OUTPUT_TRUNCATION_SUFFIX);
    }
    item.output = Some(next_preview.into());
    pages.push(std::mem::take(&mut page.text).into());
    true
}

pub(super) fn restored_output_for_copy(
    item_id: &str,
    preview: &gpui_kit::SharedString,
    pages_by_item: &HashMap<String, Vec<gpui_kit::SharedString>>,
    has_more: bool,
) -> String {
    let Some(pages) = pages_by_item.get(item_id) else {
        return preview.to_string();
    };
    let capacity = pages.iter().fold(0usize, |length, page| length.saturating_add(page.len()));
    let mut output = String::with_capacity(capacity);
    for page in pages {
        output.push_str(page);
    }
    if has_more {
        output.push_str(protocol::RESTORED_OUTPUT_TRUNCATION_SUFFIX);
    }
    // Boundary-spanning metadata blocks only complete in the join; the strip
    // is idempotent so already-human joins pass through unchanged.
    human_output_text(&output)
}

pub(super) struct ActivePrimaryAgentDisplay {
    pub(super) session_id: String,
    pub(super) display_name: String,
}

impl DesktopView {
    pub(super) fn session_change_idle(&self) -> bool {
        self.workspace_switch_idle() && self.backend.is_some() && self.interaction_panel.interaction.is_none()
    }

    /// Whether a prompt may be submitted right now. Unlike
    /// `session_change_idle`, a running turn does not block: the prompt
    /// queues behind it. True session transitions still block.
    pub(super) fn submit_allowed(&self) -> bool {
        self.workspace_transition_idle() && self.backend.is_some() && self.interaction_panel.interaction.is_none()
    }

    pub(super) fn session_change_allowed(&self, reload_session_id: Option<&str>) -> bool {
        self.session_change_idle()
            && (self.submissions.retained_submission.is_none()
                || reload_session_id.is_some_and(|id| self.selected_session_id.as_deref() == Some(id)))
    }

    /// Whether the model button and its compact-panel effort/speed controls may
    /// be changed right now. Both surfaces share this gate so the effort rows
    /// can never stay bright while the model button is disabled (and vice versa).
    pub(super) fn model_selection_allowed(&self) -> bool {
        self.session_change_allowed(None) && !self.attachment_panel.attachments_picker_open
    }

    /// Whether a stop-then-proceed flow owns the session-change funnel: an
    /// unanswered modal or an armed wait. While set, every New/Switch/Close
    /// entry stays dark so intents can neither swap nor double.
    pub(super) fn running_switch_pending(&self) -> bool {
        self.confirm_dialogs.running_confirm.is_some() || self.armed_running_switch.is_some()
    }

    /// Whether a session change may proceed via the stop-then-proceed
    /// confirm: a turn is running, but nothing else blocks the deferred send
    /// once the turn stops (same transition gate as `submit_allowed`, plus
    /// the retained-draft guard the deferred send inherits).
    pub(super) fn running_switch_available(&self) -> bool {
        self.running
            && !self.running_switch_pending()
            && self.workspace_transition_idle()
            && self.backend.is_some()
            && self.interaction_panel.interaction.is_none()
            && self.submissions.retained_submission.is_none()
    }

    /// Whether the New-thread action is reachable: idle sends immediately,
    /// a running turn opens the stop-then-proceed confirm instead.
    pub(super) fn new_thread_available(&self) -> bool {
        (self.session_change_allowed(None) || self.running_switch_available()) && !self.running_switch_pending()
    }

    /// Whether loading `session_id` is reachable. The already-selected
    /// session never routes through the confirm: reloading it mid-turn is a
    /// no-op the modal copy cannot describe.
    pub(super) fn load_session_available(&self, session_id: &str) -> bool {
        if self.running_switch_pending() {
            return false;
        }
        if self.selected_session_id.as_deref() == Some(session_id) {
            return self.session_change_allowed(Some(session_id));
        }
        self.session_change_allowed(Some(session_id)) || self.running_switch_available()
    }

    /// Whether `session_id` owns the live turn. The service runs a single
    /// session, so only the selected session can read as running.
    pub(super) fn is_session_running(&self, session_id: &str) -> bool {
        self.running && self.selected_session_id.as_deref() == Some(session_id)
    }

    pub(super) fn request_session_change(
        &mut self,
        method: &'static str,
        params: Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let reload_session_id = (method == protocol::method::SESSION_LOAD)
            .then(|| params.get(keys::SESSION_ID).and_then(Value::as_str))
            .flatten();
        if !self.session_change_allowed(reload_session_id) {
            if self.submissions.retained_submission.is_some() && self.session_change_idle() {
                self.error = Some(rust_i18n::t!("app.session.unsent_blocks_change").to_string());
                cx.notify();
            }
            return false;
        }
        self.clear_error();
        let sent = self.request(method, params);
        if sent {
            self.session_load.session_request = Some(method);
            self.status = rust_i18n::t!("app.session.updating_session").to_string();
        } else {
            self.error = Some(rust_i18n::t!(i18n::QUEUE_FULL).to_string());
        }
        cx.notify();
        sent
    }

    pub(super) fn begin_new_thread(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.session_change_allowed(None) {
            if self.submissions.retained_submission.is_some() && self.session_change_idle() {
                self.error = Some(rust_i18n::t!("app.session.unsent_blocks_change").to_string());
                cx.notify();
            }
            return false;
        }
        if let Some(session_id) = self.selected_session_id.clone() {
            if !self.request_session_change(
                protocol::method::SESSION_CLOSE,
                json!({ keys::SESSION_ID: session_id }),
                cx,
            ) {
                return false;
            }
            self.session_load.pending_new_thread = true;
        } else {
            self.reset_preserving_composer_attachments();
            self.clear_error();
            self.record_current_navigation();
        }
        self.status = if self.session_load.pending_new_thread {
            rust_i18n::t!(i18n::SESSION_PREPARING_NEW_THREAD).to_string()
        } else {
            rust_i18n::t!(i18n::SESSION_THREAD_READY).to_string()
        };
        cx.notify();
        true
    }

    /// UI entry for New thread: idle sends immediately, a running turn opens
    /// the stop-then-proceed confirm, anything else falls through to the raw
    /// path (which reports the retained-draft block itself). Returns whether
    /// the intent was accepted (sent or confirming).
    pub(super) fn create_session_from_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.running_switch_pending() {
            return false;
        }
        if !self.session_change_allowed(None) && self.running_switch_available() {
            self.open_running_confirm(RunningSwitchIntent::NewThread, window, cx);
            true
        } else {
            let started = self.begin_new_thread(cx);
            if started {
                self.focus_composer(window, cx);
            }
            started
        }
    }

    pub(super) fn load_session(&mut self, session_id: String, cx: &mut Context<Self>) -> bool {
        self.request_session_change(protocol::method::SESSION_LOAD, json!({ keys::SESSION_ID: session_id }), cx)
    }

    /// UI entry for thread switching. Returns true only when the load request
    /// was actually sent: opening the confirm returns false so panels stay
    /// open behind the modal.
    pub(super) fn load_session_from_ui(
        &mut self,
        session_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.running_switch_pending() {
            return false;
        }
        if !self.session_change_allowed(Some(&session_id))
            && self.selected_session_id.as_deref() != Some(session_id.as_str())
            && self.running_switch_available()
        {
            self.open_running_confirm(
                RunningSwitchIntent::LoadSession { target: session_id, untab: Vec::new() },
                window,
                cx,
            );
            false
        } else {
            self.load_session(session_id, cx)
        }
    }

    /// Open a thread from any navigation row (sidebar, Pinned section). Anchors
    /// the keyboard highlight first so the next arrow press continues from the
    /// row the user just clicked, and only dismisses panels when a load was
    /// actually sent — a running-confirm must keep its backdrop.
    pub(super) fn open_session_row(&mut self, session_id: String, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.session_list.keyboard_focused_session = Some(session_id.clone());
        if !self.load_session_from_ui(session_id, window, cx) {
            return false;
        }
        self.request_panel_dismiss(window, cx);
        true
    }

    pub(super) fn request_earlier_history(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        if !self.session_load.history_has_earlier || self.running || self.session_load.history_page_loading {
            return;
        }
        let limit = self
            .transcript
            .remaining_capacity()
            .min(protocol::MAX_SESSION_HISTORY_PAGE_MESSAGES);
        if limit == 0 {
            return;
        }
        let request_id = uuid_like_id();
        if self.request(
            protocol::method::SESSION_HISTORY,
            json!({
                keys::SESSION_ID: session_id,
                keys::REQUEST_ID: request_id,
                keys::BEFORE_INDEX: self.session_load.history_start_index,
                keys::LIMIT: limit,
            }),
        ) {
            self.session_load.history_page_generation = self.session_load.history_page_generation.wrapping_add(1);
            self.session_load.history_page_request_id = Some(request_id);
            self.session_load.history_page_limit = limit;
            self.session_load.history_page_loading = true;
            self.session_load.history_page_error = None;
        } else {
            self.session_load.history_page_error = Some(rust_i18n::t!(i18n::QUEUE_FULL).to_string());
        }
        cx.notify();
    }

    pub(super) fn fail_history_page(&mut self, error: String, cx: &mut Context<Self>) {
        self.session_load.history_page_generation = self.session_load.history_page_generation.wrapping_add(1);
        self.session_load.history_page_request_id = None;
        self.session_load.history_page_limit = 0;
        self.session_load.history_page_task = None;
        self.session_load.history_page_loading = false;
        self.session_load.history_page_error = Some(error);
        cx.notify();
    }

    pub(super) fn request_more_captured_output(&mut self, item_id: &str, cx: &mut Context<Self>) {
        if self.session_load.output_page_pending.is_some() {
            return;
        }
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        let Some(cursor) = self.session_load.restored_output_cursors.get(item_id) else {
            return;
        };
        let pending = PendingOutputPage {
            request_id: uuid_like_id(),
            session_id,
            item_id: item_id.to_string(),
            offset: cursor.next_offset,
        };
        if self.request(
            protocol::method::SESSION_OUTPUT_READ,
            json!({
                keys::SESSION_ID: pending.session_id,
                keys::REQUEST_ID: pending.request_id,
                keys::ITEM_ID: pending.item_id,
                keys::OFFSET: pending.offset,
            }),
        ) {
            self.session_load.output_page_pending = Some(pending);
            self.session_load.output_page_error = None;
        } else {
            self.session_load.output_page_error =
                Some((item_id.to_string(), rust_i18n::t!(i18n::QUEUE_FULL).to_string()));
        }
        cx.notify();
    }

    pub(super) fn fail_output_page(&mut self, cx: &mut Context<Self>) {
        let item_id = self.session_load.output_page_pending.take().map(|pending| pending.item_id);
        self.session_load.output_page_task = None;
        if let Some(item_id) = item_id.as_deref() {
            self.stop_output_viewer_advance(item_id);
        }
        self.session_load.output_page_error =
            item_id.map(|item_id| (item_id, rust_i18n::t!("app.session.load_more_failed").to_string()));
        cx.notify();
    }

    pub(super) fn begin_session_output_page(&mut self, result: Value, cx: &mut Context<Self>) {
        let Some(pending) = self.session_load.output_page_pending.clone() else {
            return;
        };
        self.session_load.output_page_task = Some(cx.spawn(async move |view, cx| {
            let page = cx
                .background_spawn(async move { serde_json::from_value::<SessionOutputPage>(result) })
                .await;
            let _updated = view.update(cx, |view, cx| {
                if view.session_load.output_page_pending.as_ref() != Some(&pending) {
                    return;
                }
                detach_task_slot(&mut view.session_load.output_page_task);
                let Ok(mut page) = page else {
                    view.fail_output_page(cx);
                    return;
                };
                let Some(cursor) = view.session_load.restored_output_cursors.get(&pending.item_id).cloned() else {
                    view.fail_output_page(cx);
                    return;
                };
                if view.selected_session_id.as_deref() != Some(pending.session_id.as_str())
                    || !valid_session_output_page(&page, &pending, &cursor)
                {
                    view.fail_output_page(cx);
                    return;
                }

                let Some(item) = view.restored_history.restored_activity.iter_mut().find(|item| {
                    item.id == pending.item_id || item.output_item_id.as_deref() == Some(pending.item_id.as_str())
                }) else {
                    view.fail_output_page(cx);
                    return;
                };
                let updated_output =
                    append_restored_output_page(item, &mut view.session_load.restored_output_pages, &mut page);
                if !updated_output {
                    view.fail_output_page(cx);
                    return;
                }
                view.bump_restored_activity_revision();

                view.session_load.output_page_pending = None;
                view.session_load.output_page_error = None;
                if page.has_more {
                    let _previous = view.session_load.restored_output_cursors.insert(
                        pending.item_id.clone(),
                        SessionOutputCursor {
                            item_id: page.item_id,
                            next_offset: page.next_offset,
                            total_bytes: page.total_bytes,
                        },
                    );
                } else {
                    let _previous = view.session_load.restored_output_cursors.remove(&pending.item_id);
                }
                view.refresh_output_viewer_after_restored_page(&pending.item_id, cx);
                view.refresh_conversation_search(&pending.session_id);
                cx.notify();
            });
        }));
    }

    /// Borrowed CLI session options, once the service has discovered them.
    pub(super) fn session_options(&self) -> Option<&protocol::SessionOptionsSnapshot> {
        self.configuration.as_ref().and_then(|config| config.session_options.as_ref())
    }

    /// Borrowed secret-store info, once the service has discovered it.
    pub(super) fn secret_store_info(&self) -> Option<&protocol::SecretStoreInfo> {
        self.configuration.as_ref().and_then(|config| config.secret_store.as_ref())
    }

    /// Refresh the cached session options after a session boundary while Full
    /// access was active. The mode is session-only: the service restores the
    /// prior mode, so the client re-discovers to stay in sync.
    pub(super) fn refresh_session_options_after_full_access(&self) {
        if self
            .session_options()
            .is_some_and(|options| options.permission_mode == protocol::PermissionMode::FullAccess)
        {
            let _requested = self.request(protocol::method::CONFIG_DISCOVER, json!({}));
        }
    }

    /// Decode and prepare bounded historical content away from the UI thread.
    pub(super) fn begin_session_load(&mut self, result: Value, cx: &mut Context<Self>) {
        if self.session_load.session_request != Some(protocol::method::SESSION_LOAD) {
            return;
        }
        self.session_load.session_load_generation = self.session_load.session_load_generation.wrapping_add(1);
        let generation = self.session_load.session_load_generation;
        self.status = rust_i18n::t!("app.session.restoring").to_string();
        let decode_phase = vtcode_commons::startup_trace::phase_started();
        self.session_load.session_load_task = Some(cx.spawn(async move |view, cx| {
            let loaded = cx
                .background_spawn(async move {
                    serde_json::from_value::<SessionLoadResult>(result).map(|mut loaded| {
                        let history =
                            prepare_session_history(&loaded.session.session_id, std::mem::take(&mut loaded.messages));
                        (loaded, history)
                    })
                })
                .await;
            vtcode_commons::startup_trace::record_phase("desktop_session_decode", decode_phase);
            let _updated = view.update(cx, |view, cx| {
                if view.session_load.session_load_generation != generation
                    || view.session_load.session_request != Some(protocol::method::SESSION_LOAD)
                {
                    return;
                }
                detach_task_slot(&mut view.session_load.session_load_task);
                view.session_load.session_request = None;
                match loaded {
                    Ok((loaded, history)) => view.accept_loaded_session(loaded, history, cx),
                    Err(_) => {
                        view.fail_pending_navigation();
                        view.status = rust_i18n::t!("app.session.load_failed").to_string();
                        view.error = Some(rust_i18n::t!("app.session.invalid_load_result").to_string());
                    }
                }
                view.event_tx.wake();
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Decode and prepare one bounded archive-history page off the UI thread.
    pub(super) fn begin_session_history_page(&mut self, result: Value, cx: &mut Context<Self>) {
        let Some(request_id) = self.session_load.history_page_request_id.clone() else {
            return;
        };
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        let generation = self.session_load.history_page_generation;
        let before_index = self.session_load.history_start_index;
        let limit = self.session_load.history_page_limit;
        self.session_load.history_page_task = Some(cx.spawn(async move |view, cx| {
            let page = cx
                .background_spawn(async move {
                    serde_json::from_value::<SessionHistoryPage>(result).map(|mut page| {
                        let valid_indices = page
                            .messages
                            .iter()
                            .enumerate()
                            .all(|(offset, message)| page.start_index.checked_add(offset) == message.archive_index);
                        let valid = !page.messages.is_empty()
                            && page.messages.len() <= limit
                            && page.start_index < before_index
                            && valid_indices
                            && page.start_index.checked_add(page.messages.len()) == Some(before_index)
                            && page.has_earlier == (page.start_index > 0);
                        valid.then(|| {
                            let history = prepare_session_history(&page.session_id, std::mem::take(&mut page.messages));
                            (page, history)
                        })
                    })
                })
                .await;
            let _updated = view.update(cx, |view, cx| {
                if view.session_load.history_page_generation != generation
                    || view.session_load.history_page_request_id.as_deref() != Some(request_id.as_str())
                {
                    return;
                }
                detach_task_slot(&mut view.session_load.history_page_task);
                view.session_load.history_page_request_id = None;
                view.session_load.history_page_limit = 0;
                view.session_load.history_page_loading = false;
                match page {
                    Ok(Some((page, history)))
                        if page.request_id == request_id
                            && page.session_id == session_id
                            && view.selected_session_id.as_deref() == Some(session_id.as_str()) =>
                    {
                        let visible_count = history.len();
                        let inserted = view.transcript.prepend_prepared(history);
                        if inserted > 0 {
                            view.transcript.group_archived_prefix(inserted);
                            view.transcript.group_archived_boundary(inserted);
                            let timeline = Arc::clone(&view.restored_history.restored_timeline);
                            view.restore_completion_times(&timeline);
                            view.restore_review_summaries(&timeline);
                        }
                        if visible_count > 0 && inserted == 0 {
                            view.session_load.history_page_error =
                                Some(rust_i18n::t!("app.session.transcript_limit").to_string());
                        } else {
                            view.session_load.history_start_index = page.start_index;
                            view.session_load.history_has_earlier = page.has_earlier;
                            view.session_load.history_page_error = None;
                        }
                    }
                    Ok(_) => {
                        view.session_load.history_page_error =
                            Some(rust_i18n::t!("app.session.invalid_history_page").to_string());
                    }
                    Err(_) => {
                        view.session_load.history_page_error =
                            Some(rust_i18n::t!("app.session.invalid_history_page").to_string());
                    }
                }
                view.refresh_conversation_search(&session_id);
                cx.notify();
            });
        }));
    }

    fn accept_loaded_session(
        &mut self,
        loaded: SessionLoadResult,
        history: Vec<TranscriptItem>,
        cx: &mut Context<Self>,
    ) {
        if loaded.session.session_id.trim().is_empty() {
            self.fail_pending_navigation();
            self.status = rust_i18n::t!("app.session.load_failed").to_string();
            self.error = Some(rust_i18n::t!("app.session.invalid_load_result").to_string());
            return;
        }
        if let Some(pending) = self.pending_navigation
            && self
                .navigation_history
                .location(pending.target_index)
                .and_then(|location| location.session_id.as_deref())
                != Some(loaded.session.session_id.as_str())
        {
            self.error = Some(rust_i18n::t!("app.session.wrong_thread").to_string());
            self.fail_pending_navigation();
            return;
        }
        if self.submissions.retained_submission.is_some()
            && self.selected_session_id.as_deref() != Some(loaded.session.session_id.as_str())
        {
            self.error = Some(rust_i18n::t!("app.session.wrong_session_retained").to_string());
            return;
        }

        // The retained draft rides out the load in a local: keep its
        // thumbnails alive across the reset inside `load_history`.
        let retained_submission = self.submissions.retained_submission.take();
        let thumbnails = std::mem::take(&mut self.attachment_panel.attachment_thumbnails);
        self.load_history(history);
        self.restored_history.restored_timeline = Arc::new(loaded.timeline_events);
        let timeline = Arc::clone(&self.restored_history.restored_timeline);
        self.restore_completion_times(&timeline);
        self.session_load.history_start_index = loaded.history_start_index;
        self.session_load.history_has_earlier = loaded.history_has_earlier && loaded.history_start_index > 0;
        self.restored_history.restored_review_history_incomplete = loaded.review_history_incomplete;
        self.restored_history.restored_activity_history_incomplete = loaded.activity_history_incomplete;
        let output_item_ids = loaded
            .activity_items
            .iter()
            .filter(|item| matches!(&item.details, vtcode_exec_events::ThreadItemDetails::ToolOutput(_)))
            .map(|item| item.id.as_str())
            .collect::<HashSet<_>>();
        self.session_load.restored_output_cursors.clear();
        self.session_load.restored_output_pages.clear();
        for cursor in loaded.activity_output_cursors {
            if !cursor.item_id.is_empty()
                && cursor.item_id.len() <= 512
                && cursor.next_offset > 0
                && cursor.next_offset <= protocol::MAX_SESSION_OUTPUT_PAGE_BYTES as u64
                && cursor.next_offset < cursor.total_bytes
                && output_item_ids.contains(cursor.item_id.as_str())
            {
                let _previous = self.session_load.restored_output_cursors.insert(cursor.item_id.clone(), cursor);
            }
        }
        self.session_load.output_page_pending = None;
        self.session_load.output_page_task = None;
        self.session_load.output_page_error = None;
        self.project_restored_review(&loaded.review_items);
        let timeline = Arc::clone(&self.restored_history.restored_timeline);
        self.restore_review_summaries(&timeline);
        self.restore_tracker_snapshot(&timeline);
        self.restore_goal_snapshot(&timeline);
        for item in &loaded.activity_items {
            use vtcode_exec_events::ThreadItemDetails;
            if !matches!(
                item.details,
                ThreadItemDetails::AgentMessage(_)
                    | ThreadItemDetails::UserMessage(_)
                    | ThreadItemDetails::Plan(_)
                    | ThreadItemDetails::Reasoning(_)
                    | ThreadItemDetails::Decision(_)
                    | ThreadItemDetails::FileChange(_)
            ) {
                self.project_runtime_item(item, true);
            }
        }
        self.submissions.retained_submission = retained_submission;
        self.attachment_panel.attachment_thumbnails = thumbnails;
        self.prune_attachment_thumbnails();
        self.selected_session_id = Some(loaded.session.session_id.clone());
        self.ensure_tab(loaded.session.session_id.clone());
        self.background_activity_count = 0;
        if let Some(pending) = self.pending_navigation.take() {
            let _moved = self.navigation_history.navigate_to(pending.target_index);
        } else {
            self.record_current_navigation();
        }
        self.status = if loaded.review_history_incomplete || loaded.activity_history_incomplete {
            rust_i18n::t!("app.session.loaded_partial").to_string()
        } else {
            rust_i18n::t!("app.session.loaded_prompt").to_string()
        };
        vtcode_commons::startup_trace::record_milestone("desktop_session_ready");
        cx.notify();
    }

    pub(super) fn close_session(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        let _sent =
            self.request_session_change(protocol::method::SESSION_CLOSE, json!({ keys::SESSION_ID: session_id }), cx);
    }

    /// UI entry for Close thread, with the same idle/running/blocked routing
    /// as [`Self::create_session_from_ui`]. Returns whether the intent was
    /// accepted (sent or confirming).
    pub(super) fn close_session_from_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.running_switch_pending() {
            return false;
        }
        if self.selected_session_id.is_some() && !self.session_change_allowed(None) && self.running_switch_available() {
            self.open_running_confirm(RunningSwitchIntent::CloseSession, window, cx);
            true
        } else {
            let already_closing = self.session_load.session_request == Some(protocol::method::SESSION_CLOSE);
            self.close_session(cx);
            !already_closing && self.session_load.session_request == Some(protocol::method::SESSION_CLOSE)
        }
    }

    /// Switch the service to another catalog model. The service restarts the
    /// runtime under the same session id; the thread keeps its history and
    /// the new route applies to subsequent turns.
    pub(super) fn select_model(&mut self, provider: String, model: String, cx: &mut Context<Self>) {
        if self.attachment_panel.attachments_picker_open {
            return;
        }
        if self.request_session_change(
            protocol::method::CONFIG_SELECT,
            json!({ "provider": provider, "model": model }),
            cx,
        ) {
            self.status = rust_i18n::t!("app.session.switching_model").to_string();
        }
    }

    /// Drain one bounded event batch. A full batch asks the async waiter to schedule
    /// another foreground update without returning to a periodic polling loop.
    pub(super) fn cancel_session_load_task(&mut self) {
        self.session_load.session_load_generation = self.session_load.session_load_generation.wrapping_add(1);
        if self.session_load.session_load_task.take().is_some() {
            self.event_tx.wake();
        }
        self.session_load.history_page_generation = self.session_load.history_page_generation.wrapping_add(1);
        self.session_load.history_page_request_id = None;
        self.session_load.history_page_limit = 0;
        self.session_load.history_page_task = None;
        self.session_load.history_page_loading = false;
        self.session_load.history_page_error = None;
    }

    /// Clear session-owned projections together so another conversation cannot inherit them.
    ///
    /// Zen is app-level, not session-owned: a thread creation or switch must
    /// keep the user's choice in both directions. The only legitimate writers
    /// are `toggle_zen_mode` and the inspector CTAs, never this reset.
    pub(super) fn reset_session_state(&mut self) {
        let zen_mode = self.pane_layout.zen_mode;
        let zen_inspector_revealed = self.pane_layout.zen_inspector_revealed;
        self.ui_progress_active = false;
        self.cancel_session_load_task();
        self.active_primary_agent_display = None;
        self.transcript_view.keyboard_focused_message = None;
        self.transcript_view.transcript_flash = None;
        self.transcript_view.transcript_flash_generation =
            self.transcript_view.transcript_flash_generation.wrapping_add(1);
        self.transcript_view.hovered_message = None;
        self.transcript_view.command_output_scrolls.clear();
        self.tool_tail_cache.clear();
        self.transcript_view.transcript_layout_settled = false;
        self.transcript_view.filter_matches = None;
        self.transcript.clear();
        // A monitor is bound to a transcript row that no longer exists.
        self.terminal_panel.terminal_monitor = None;
        self.terminal_panel.terminal_monitor_row = None;
        self.clear_restored_activity();
        self.session_load.history_start_index = 0;
        self.session_load.history_has_earlier = false;
        self.session_load.restored_output_cursors.clear();
        self.session_load.restored_output_pages.clear();
        self.session_load.live_output_spools.clear();
        self.inspector.output_viewer = None;
        self.inspector.output_viewer_trigger_focus.borrow_mut().clear();
        self.inspector.subagents.reset();
        self.session_load.output_page_pending = None;
        self.session_load.output_page_task = None;
        self.session_load.output_page_error = None;
        self.inspector.selected_output_id = None;
        self.inspector.activity_scroll = VirtualListScrollHandle::new();
        self.inspector.activity_filter = None;
        self.inspector.activity_follow_filter = None;
        self.inspector.activity_seen_head = None;
        self.inspector.change_list_scroll = VirtualListScrollHandle::new();
        self.inspector.tasks_scroll = VirtualListScrollHandle::new();
        self.restored_history.restored_review_history_incomplete = false;
        self.restored_history.restored_activity_history_incomplete = false;
        self.restored_history.restored_timeline = Arc::new(Vec::new());
        self.tracker_snapshot = None;
        self.set_goal_snapshot(None);
        self.goal_bar.goal_expanded = false;
        self.goal_bar.goal_notified = None;
        self.reset_hidden_inspector_tab_if_stranded();
        self.inspector.changes = ChangesProjection::default();
        self.inspector.selected_change = None;
        self.inspector.selected_change_source = None;
        self.inspector.change_kind_filter = None;
        self.inspector.change_viewer = None;
        self.inspector.change_viewer_dirty = false;
        if self.current_route() == Route::Review {
            self.teardown_current_route();
            self.routes.route_history.dismiss_to_workspace();
        }
        self.review_screen.workspace_review = None;
        self.last_usage = None;
        self.turn_lifecycle.finished_turn_id = None;
        self.clear_pending_interaction();
        self.turn_lifecycle.active_turn_id = None;
        self.turn_lifecycle.active_turn_started_at = None;
        self.turn_lifecycle.turn_undos.clear();
        self.turn_lifecycle.cancel_requested = false;
        self.turn_lifecycle.cancel_request_sent = false;
        self.attachment_panel.attachments_task = None;
        self.attachment_panel.attachments_picker_open = false;
        self.attachment_panel.attachments.clear();
        self.submissions.pending_submission = None;
        self.submissions.pending_first_submission = false;
        self.submissions.first_submission = None;
        self.clear_queue_state();
        self.session_load.session_request = None;
        self.session_load.pending_new_thread = false;
        self.interrupt_armed_running_switch();
        self.submissions.retained_submission = None;
        self.prune_attachment_thumbnails();
        self.resource_previews.mcp_app_pending.clear();
        self.resource_previews.mcp_app_bodies.clear();
        self.resource_previews.mcp_app_errors.clear();
        self.resource_previews.computer_preview_pending.clear();
        self.resource_previews.computer_preview_bodies.clear();
        self.resource_previews.computer_preview_errors.clear();
        self.resource_previews.computer_preview_expired.clear();
        // Guard the invariant at the one reset every session transition shares:
        // no step above may silently change the user's Zen choice or a
        // Zen-scoped inspector reveal while swapping thread-owned state.
        self.pane_layout.zen_mode = zen_mode;
        self.pane_layout.zen_inspector_revealed = zen_inspector_revealed;
    }

    /// Reset session state while preserving the composer's attached sources
    /// (and their thumbnails): model, permission, and theme switches keep the
    /// editable draft's files while the reset drops everything else, including
    /// thumbnails for drafts that do not survive.
    pub(super) fn reset_preserving_composer_attachments(&mut self) {
        let attachments = std::mem::take(&mut self.attachment_panel.attachments);
        let thumbnails = std::mem::take(&mut self.attachment_panel.attachment_thumbnails);
        self.reset_session_state();
        self.attachment_panel.attachments = attachments;
        self.attachment_panel.attachment_thumbnails = thumbnails;
        self.prune_attachment_thumbnails();
    }

    /// Mirror a genuine service-side session discard (secret-store rotation
    /// that reports `session_reset`): drop the selection and turn state, keep
    /// attachments for reuse. Provider/model switches and runtime option
    /// changes preserve the thread and must not call this.
    pub(super) fn clear_session_after_service_reset(&mut self) {
        self.selected_session_id = None;
        self.reset_preserving_composer_attachments();
        self.record_current_navigation();
    }

    pub(super) fn request(&self, method: &str, params: Value) -> bool {
        self.backend.as_ref().is_some_and(|backend| {
            backend
                .commands
                .try_send(BackendCommand::Request { method: method.to_string(), params })
                .is_ok()
        })
    }

    /// Request the recent-thread list with an explicit page limit, newest
    /// first. Records the limit only when the request queues, so a failed
    /// send never desynchronizes the "show more" affordance.
    pub(super) fn request_session_list(&mut self, limit: usize) -> bool {
        if self.request(protocol::method::SESSION_LIST, json!({ keys::LIMIT: limit })) {
            self.session_list.session_list_limit = limit;
            true
        } else {
            false
        }
    }

    /// Grow the thread list by one page. The service answers requests in
    /// arrival order, so rapid clicks apply in limit order and never shrink
    /// the list.
    pub(super) fn show_more_sessions(&mut self, cx: &mut Context<Self>) {
        let limit = self
            .session_list
            .session_list_limit
            .saturating_add(SESSION_LIST_PAGE_SIZE)
            .min(protocol::MAX_SESSION_LIST_LIMIT);
        let _queued = self.request_session_list(limit);
        cx.notify();
    }

    /// Apply a `session/list` page, replacing the cached rows. Titles the
    /// archive has not persisted yet survive from the previous page.
    pub(super) fn apply_session_list(&mut self, result: Value, cx: &mut Context<Self>) {
        match serde_json::from_value::<Vec<SessionSummary>>(result) {
            Ok(mut refreshed) => {
                self.session_list.session_list_received = true;
                let mut session_ids = HashSet::with_capacity(refreshed.len());
                let has_invalid_session_id = refreshed.iter().any(|session| {
                    session.session_id.trim().is_empty() || !session_ids.insert(session.session_id.as_str())
                });
                if has_invalid_session_id {
                    self.fail_pending_navigation();
                    self.error = Some(rust_i18n::t!("app.service.invalid_session_list").to_string());
                } else {
                    // Keep a locally derived title when the archive has
                    // not persisted its own preview yet.
                    for session in &mut refreshed {
                        if session.title.as_deref().is_none_or(str::is_empty) {
                            session.title = self
                                .session_list
                                .sessions
                                .iter()
                                .find(|existing| existing.session_id == session.session_id)
                                .and_then(|existing| existing.title.clone());
                        }
                    }
                    self.session_list.sessions = refreshed;
                    // An exact-limit hit below the maximum may hide older
                    // threads. An exact multiple costs one empty refetch;
                    // over-limit answers (older servers ignore the limit)
                    // read as complete.
                    self.session_list.session_list_has_older = self.session_list.sessions.len()
                        == self.session_list.session_list_limit
                        && self.session_list.session_list_limit < protocol::MAX_SESSION_LIST_LIMIT;
                    self.prune_tabs();
                    self.continue_pending_workspace_navigation(cx);
                }
            }
            Err(_) => {
                self.fail_pending_navigation();
                self.error = Some(rust_i18n::t!("app.service.invalid_session_list").to_string());
            }
        }
    }

    /// Shared "show more threads" footer for the sidebar list and the thread
    /// browser. English literal: no catalog key covers thread paging, and the
    /// tab/session-row menus set the literal precedent for new chrome.
    pub(super) fn render_session_list_more(&self, id: &'static str, cx: &Context<Self>) -> AnyElement {
        div()
            .w_full()
            .flex()
            .justify_center()
            .py_1()
            .child(
                desktop_ghost_button(id)
                    .label("Show more threads")
                    .small()
                    .w_full()
                    .on_click(cx.listener(|view, _, _, cx| view.show_more_sessions(cx))),
            )
            .into_any_element()
    }

    pub(super) fn clear_error(&mut self) {
        self.error = None;
    }
}

mod history;
#[cfg(test)]
pub(super) use history::restored_history_element_id;
pub(super) use history::{prepare_session_history, session_title_from_prompt};
