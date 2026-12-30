//! Session load completion: session options, load begin/history-page
//! handling, and accepted-session installation.

use super::*;

impl DesktopView {
    /// Borrowed CLI session options, once the service has discovered them.
    pub(in crate::desktop::view) fn session_options(&self) -> Option<&protocol::SessionOptionsSnapshot> {
        self.configuration.as_ref().and_then(|config| config.session_options.as_ref())
    }

    /// Borrowed secret-store info, once the service has discovered it.
    pub(in crate::desktop::view) fn secret_store_info(&self) -> Option<&protocol::SecretStoreInfo> {
        self.configuration.as_ref().and_then(|config| config.secret_store.as_ref())
    }

    /// Re-discover the configuration after a session boundary. The service
    /// restores the loaded session's model route and drops session-only Full
    /// access, so the cached snapshot no longer describes the session.
    pub(in crate::desktop::view) fn refresh_configuration_after_session_change(&self) {
        let _requested = self.request(protocol::method::CONFIG_DISCOVER, json!({}));
    }

    /// Decode and prepare bounded historical content away from the UI thread.
    pub(in crate::desktop::view) fn begin_session_load(&mut self, result: Value, cx: &mut Context<Self>) {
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
                // An accepted load has cleared this.
                view.abandon_opening(cx);
                view.event_tx.wake();
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Decode and prepare one bounded archive-history page off the UI thread.
    pub(in crate::desktop::view) fn begin_session_history_page(&mut self, result: Value, cx: &mut Context<Self>) {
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
        self.restore_plan(&timeline);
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
        self.settle_side_pane_for_loaded_session(cx);
        cx.notify();
    }
}
