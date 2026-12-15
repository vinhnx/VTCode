//! Inspector Files and Output panels.

use super::*;
mod activity;
pub(super) mod tasks;

#[cfg(test)]
pub(super) use tasks::tracker_current_index;

/// A workspace entry being dragged out of the file tree.
struct DragWorkspaceFile {
    rel_path: String,
    is_dir: bool,
}

/// Chip under the cursor while a workspace file drags toward another app.
struct FileDragPreview {
    name: String,
    is_dir: bool,
}

impl Render for FileDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let icon = if self.is_dir {
            IconName::FolderClosed
        } else {
            IconName::FileText
        };
        div()
            .flex()
            .items_center()
            .gap_x_2()
            .rounded_md()
            .bg(colors.popover)
            .border_1()
            .border_color(themes::soft_edge_color(&colors))
            .shadow_md()
            .px_3()
            .py_1()
            .child(Icon::new(icon).small().text_color(colors.muted_foreground))
            .child(div().text_sm().text_color(colors.foreground).child(self.name.clone()))
    }
}

impl DesktopView {
    /// Generation bump after in-place `restored_activity` edits that keep no
    /// helper (output-page appends); all other mutations go through the
    /// helpers below so the inspector caches stay sound.
    pub(super) fn bump_restored_activity_revision(&mut self) {
        self.restored_history.restored_activity_revision =
            self.restored_history.restored_activity_revision.wrapping_add(1);
    }

    pub(super) fn push_restored_activity(&mut self, item: TranscriptItem) {
        self.restored_history.restored_activity.push(item);
        self.bump_restored_activity_revision();
    }

    /// Append a restored session poll/wait row, merging it into the trailing
    /// survivor when the previous restored row polls the same session.
    ///
    /// Restored counterpart of [`Transcript::upsert_session_poll`]: the
    /// inspector's activity list shows one `×N` row per run instead of one
    /// row per round-trip. Returns the surviving row id.
    pub(super) fn push_restored_session_poll(&mut self, mut item: TranscriptItem, key: SessionPollKey) {
        let row_id = self.restored_history.restored_poll_redirects.get(&item.id).unwrap_or(&item.id);
        if let Some(existing) = self.restored_history.restored_activity.iter_mut().find(|row| &row.id == row_id) {
            if existing.canonical_turn_id != item.canonical_turn_id
                || existing.session_poll.as_ref().is_some_and(|run| run.latest_call_id != item.id)
            {
                return;
            }
            // Repeated projection of a known row (started → completed
            // snapshots): refresh status text without growing the run.
            existing.text = item.text;
            self.bump_restored_activity_revision();
            return;
        }
        let run_count = self
            .restored_history
            .restored_activity
            .last()
            .filter(|row| row.is_tool() && row.canonical_turn_id == item.canonical_turn_id)
            .and_then(|row| row.session_poll.as_ref())
            .filter(|run| run.session_id == key.session_id && run.base_title == key.base_title)
            .map(|run| run.count);
        if let Some(count) = run_count
            && self.restored_history.restored_poll_redirects.len() < super::super::transcript::MAX_TRANSCRIPT_ITEMS
        {
            let count = count.saturating_add(1);
            let absorbed_id = item.id.clone();
            if let Some(last) = self.restored_history.restored_activity.last_mut() {
                let survivor_id = last.id.clone();
                last.title = title_with_poll_count(&key.base_title, count).into();
                // The latest status and wait deadline win; output stays: the
                // invocation carries none, and the survivor may already hold a
                // merged capture from its own output event.
                last.text = item.text.clone();
                last.session_poll = Some(SessionPollRun {
                    session_id: key.session_id,
                    base_title: key.base_title,
                    count,
                    latest_call_id: absorbed_id.clone(),
                });
                if absorbed_id != survivor_id {
                    let _previous = self
                        .restored_history
                        .restored_poll_redirects
                        .insert(absorbed_id, survivor_id.clone());
                }
                self.bump_restored_activity_revision();
                return;
            }
        }
        item.title = title_with_poll_count(&key.base_title, 1).into();
        item.session_poll = Some(SessionPollRun {
            session_id: key.session_id,
            base_title: key.base_title,
            count: 1,
            latest_call_id: item.id.clone(),
        });
        self.push_restored_activity(item);
    }

    pub(super) fn retain_restored_activity(&mut self, mut keep: impl FnMut(&TranscriptItem) -> bool) {
        let before = self.restored_history.restored_activity.len();
        self.restored_history.restored_activity.retain(|item| keep(item));
        if self.restored_history.restored_activity.len() != before {
            if !self.restored_history.restored_poll_redirects.is_empty() {
                let remaining: HashSet<&str> = self
                    .restored_history
                    .restored_activity
                    .iter()
                    .map(|row| row.id.as_str())
                    .collect();
                self.restored_history
                    .restored_poll_redirects
                    .retain(|_, survivor| remaining.contains(survivor.as_str()));
            }
            self.bump_restored_activity_revision();
        }
    }

    pub(super) fn clear_restored_activity(&mut self) {
        if !self.restored_history.restored_activity.is_empty() {
            self.restored_history.restored_activity.clear();
            self.bump_restored_activity_revision();
        }
        self.restored_history.restored_poll_redirects.clear();
    }

    /// Toggle the Activity tab's status filter. Selecting the active status
    /// again clears the filter, so filtering stays visible and reversible.
    pub(super) fn toggle_activity_filter(&mut self, state: ActivityState) {
        self.inspector.activity_filter = if self.inspector.activity_filter == Some(state) {
            None
        } else {
            Some(state)
        };
    }

    /// Shared activity projection, rebuilt only when the transcript or the
    /// restored history changed since the last call.
    pub(super) fn cached_activity_projection(&mut self) -> Rc<inspector::ActivityProjection> {
        // Output-text deltas must not invalidate this projection: the
        // activity-only revision ignores them while other consumers (the
        // output tail) still see every change through `revision()`.
        let activity_revision = self.transcript.activity_revision();
        let restored_revision = self.restored_history.restored_activity_revision;
        if let Some(hit) = self
            .inspector
            .activity_projection_cache
            .as_ref()
            .and_then(|cache| cache.get(activity_revision, restored_revision))
        {
            return hit;
        }
        let cache = inspector::ActivityProjectionCache::fresh(
            activity_revision,
            restored_revision,
            inspector::activity_rows(&self.transcript, &self.restored_history.restored_activity),
        );
        let shared = cache.shared();
        self.inspector.activity_projection_cache = Some(cache);
        shared
    }

    /// Shared output resolution plus its bounded tail, rebuilt only when the
    /// transcript, the restored history, or the selection changed.
    pub(super) fn cached_output_view(&mut self) -> (Option<Rc<inspector::OutputView>>, gpui_kit::SharedString) {
        let transcript_revision = self.transcript.revision();
        let restored_revision = self.restored_history.restored_activity_revision;
        if let Some(hit) = self.inspector.output_view_cache.as_ref().and_then(|cache| {
            cache.get(transcript_revision, restored_revision, self.inspector.selected_output_id.as_deref())
        }) {
            return hit;
        }
        let cache = inspector::OutputViewCache::fresh(
            transcript_revision,
            restored_revision,
            self.inspector.selected_output_id.clone(),
            inspector::output_for(
                &self.transcript,
                &self.restored_history.restored_activity,
                self.inspector.selected_output_id.as_deref(),
            ),
        );
        let shared = cache.shared();
        self.inspector.output_view_cache = Some(cache);
        shared
    }

    pub(super) fn render_inspector_files_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut body = inspector_tab_body().id("inspector-files-tab").test_support();
        body = body.child(panel_header(
            desktop_ghost_button("focus-files")
                .label(rust_i18n::t!("app.files.workspace_files").to_string())
                .small()
                .accessibility_label(rust_i18n::t!("app.files.focus_tree").to_string())
                .tooltip_with_action(
                    rust_i18n::t!("app.files.focus_tree").to_string(),
                    &OpenWorkspaceFiles,
                    Some(key_context::DESKTOP),
                )
                .dispatches_desktop_action(OpenWorkspaceFiles, self.focus_handle.clone()),
            desktop_ghost_button("refresh-files")
                .label(rust_i18n::t!("app.files.refresh").to_string())
                .small()
                .accessibility_label(rust_i18n::t!(i18n::FILES_REFRESH_TOOLTIP).to_string())
                .tooltip_with_action(
                    rust_i18n::t!(i18n::FILES_REFRESH_TOOLTIP).to_string(),
                    &RefreshWorkspace,
                    Some(key_context::DESKTOP),
                )
                .dispatches_desktop_action(RefreshWorkspace, self.focus_handle.clone()),
        ));
        let searching = self.workspace_files.file_search_hit_count.is_some();
        let filter_count = self.workspace_files.file_search_hit_count.map(|shown| {
            rust_i18n::t!("app.inspector.filtered_count", shown = shown, total = self.workspace_files.files.len())
                .to_string()
        });
        body = body.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .child(
                    Input::new(&self.workspace_files.file_filter_input)
                        .id("file-list-filter")
                        .flex_1()
                        .min_w_0()
                        .small()
                        .aria_label(files_panel::FILTER_FILES_LABEL.to_string())
                        .prefix(Icon::new(IconName::Search).size_4())
                        .cleanable(true),
                )
                .when_some(filter_count, |row, count| {
                    row.child(
                        div()
                            .id("file-list-filter-count")
                            .test_support()
                            .role(gpui_kit::Role::Label)
                            .aria_label(count.clone())
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(cx.theme().colors.muted_foreground)
                            .child(count),
                    )
                }),
        );
        let directory_paths = self.workspace_files.file_directory_paths.clone();
        let menu_directory_paths = directory_paths.clone();
        let file_tree = self.workspace_files.file_tree.clone();
        let weak_view = cx.entity().downgrade();
        let drag_root = self.workspace.clone();
        if self.workspace_files.files.is_empty() && self.workspace_files.files_scan_cancel.is_some() {
            body = body.child(
                div()
                    .id("file-list-loading")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(rust_i18n::t!("app.files.scanning").to_string())
                    .aria_description(rust_i18n::t!("app.files.scanning_description").to_string())
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_3()
                    .text_sm()
                    .text_color(cx.theme().colors.muted_foreground)
                    .child(loading_marker_row(
                        "file-scan-loading-label",
                        rust_i18n::t!("app.files.scanning").to_string(),
                        cx.theme().colors.muted_foreground,
                        cx,
                    )),
            );
        } else if self.workspace_files.files.is_empty() {
            let (title, description) = if self.workspace.is_some() {
                (
                    rust_i18n::t!("app.files.empty.title").to_string(),
                    rust_i18n::t!("app.files.empty.description").to_string(),
                )
            } else {
                (
                    rust_i18n::t!("app.files.no_workspace.title").to_string(),
                    rust_i18n::t!("app.files.no_workspace.description").to_string(),
                )
            };
            body = body.child(
                div()
                    .id("file-list-empty")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(title.clone())
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(empty_state(title, description, IconName::Folder)),
            );
        } else if searching && self.workspace_files.file_search_hit_count == Some(0) {
            let note = files_panel::NO_MATCHING_FILES_NOTE.to_string();
            body = body.child(
                div()
                    .id("file-list-filter-empty")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(note.clone())
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_3()
                    .text_sm()
                    .text_color(cx.theme().colors.muted_foreground)
                    .child(note),
            );
        } else {
            body = body.child(
                div()
                    .id("file-list")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .on_action(
                        cx.listener(|this, _: &OpenSelectedFile, window, cx| this.open_selected_file(window, cx)),
                    )
                    .on_action(cx.listener(|this, _: &SelectFirstFile, _, cx| this.select_first_file(cx)))
                    .on_action(cx.listener(|this, _: &SelectLastFile, _, cx| this.select_last_file(cx)))
                    .on_action(
                        cx.listener(|this, _: &RenameSelectedFile, window, cx| this.rename_selected_file(window, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &DeleteSelectedFile, window, cx| this.delete_selected_file(window, cx)),
                    )
                    .child(
                        Tree::new(&self.workspace_files.file_tree, move |_index, entry, selected, _window, app| {
                            let rel_path = entry.item().id.to_string();
                            let is_dir = directory_paths.contains(&rel_path);
                            let display_name = files_panel::file_name(&rel_path).to_string();
                            // Ranked hits from different directories share
                            // names; the muted parent keeps them distinct.
                            let search_parent = if searching {
                                rel_path.rsplit_once('/').map(|(dir, _)| dir)
                            } else {
                                None
                            };
                            let icon = files_panel::file_tree_row_icon(is_dir, entry.is_expanded());
                            let tree = file_tree.clone();
                            let view = weak_view.clone();
                            let open_path = rel_path.clone();
                            let drag_root = drag_root.clone();
                            ListItem::new(format!("workspace-file-{rel_path}"))
                                .selected(selected)
                                .cursor_pointer()
                                .accessibility_label(files_panel::file_tree_row_accessibility_label(
                                    &rel_path, is_dir, false,
                                ))
                                .child(files_panel::file_tree_row_label(
                                    format!("workspace-file-label-{rel_path}"),
                                    entry.depth(),
                                    display_name,
                                    search_parent,
                                    icon,
                                    app,
                                ))
                                // Dragging a row out of the window promotes the
                                // drag to a native session, so the file can be
                                // dropped into Finder or an editor.
                                .on_drag(DragWorkspaceFile { rel_path: rel_path.clone(), is_dir }, |drag, _, _, cx| {
                                    cx.new(|_| FileDragPreview {
                                        name: files_panel::file_name(&drag.rel_path).to_string(),
                                        is_dir: drag.is_dir,
                                    })
                                })
                                .external_drag_payload::<DragWorkspaceFile>(move |drag, _, _| {
                                    drag_root.as_ref().and_then(|root| {
                                        files::external_drag_payload(root, &drag.rel_path, drag.is_dir)
                                    })
                                })
                                .on_click(move |_, window, app| {
                                    tree.update(app, |tree, app| tree.focus(window, app));
                                    if is_dir {
                                        return;
                                    }
                                    if let Some(view) = view.upgrade() {
                                        view.update(app, |view, cx| {
                                            view.open_file_preview(open_path.clone(), window, cx);
                                        });
                                    }
                                })
                        })
                        .context_menu({
                            let directory_paths = menu_directory_paths.clone();
                            move |_, entry, menu, _, _| {
                                let rel_path = entry.item().id.to_string();
                                let is_dir = directory_paths.contains(&rel_path);
                                files_panel::file_row_menu(menu, &rel_path, is_dir)
                            }
                        }),
                    ),
            );
            if self.workspace_files.files_truncated {
                // English literal: new user-visible strings stay untranslated
                // until full native-quality coverage ships for every locale.
                let notice = format!("Showing the first {} files", files::SNAPSHOT_MAX_ENTRIES);
                body = body.child(
                    div()
                        .id("file-list-truncated")
                        .test_support()
                        .role(gpui_kit::Role::Label)
                        .aria_label(notice.clone())
                        .w_full()
                        .px_3()
                        .pb_2()
                        .text_xs()
                        .text_color(cx.theme().colors.muted_foreground)
                        .child(notice),
                );
            }
        }
        body.into_any_element()
    }

    /// Show a selected historical capture or the newest command/tool output.
    pub(super) fn render_output_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let colors = theme.colors;
        let mono = theme.mono_font_family.clone();
        let mut pane = inspector_tab_body().id("inspector-output-tab").test_support();
        if self.restored_history.restored_activity_history_incomplete {
            pane = pane.child(div().pt_2().child(warning_alert(
                "activity-history-warning",
                rust_i18n::t!("app.inspector.partial_activity_history").to_string(),
                &colors,
            )));
        }
        let (output, tail) = self.cached_output_view();
        let Some(output) = output else {
            self.inspector.output_tail_seen = None;
            return pane
                .child(empty_state(
                    rust_i18n::t!("app.inspector.empty_output_title").to_string(),
                    rust_i18n::t!("app.inspector.empty_output_description").to_string(),
                    IconName::Terminal,
                ))
                .into_any_element();
        };
        // Follow the live edge while the reader stays pinned: streaming
        // the bounded tail can change even when its length stays constant.
        // A reader who scrolled up keeps
        // their offset; the jump button below resumes following.
        if self.inspector.output_follow_selection != self.inspector.selected_output_id {
            self.inspector.output_scroll.set_offset(point(px(0.), px(0.)));
            self.inspector.output_follow_selection = self.inspector.selected_output_id.clone();
        }
        let changed = self.inspector.output_tail_seen.as_ref() != Some(&tail);
        self.inspector.output_tail_seen = Some(tail.clone());
        if output.running && changed && output_pinned_to_bottom(&self.inspector.output_scroll) {
            self.inspector.output_scroll.scroll_to_bottom();
        }
        let pinned = output_pinned_to_bottom(&self.inspector.output_scroll);
        let is_selected_output = self
            .inspector
            .selected_output_id
            .as_deref()
            .is_some_and(|selected| selected == output.id || selected == output.row_id);
        let has_more_output = self.session_load.restored_output_cursors.contains_key(&output.id);
        let output_page_loading = self
            .session_load
            .output_page_pending
            .as_ref()
            .is_some_and(|pending| pending.item_id == output.id);
        let output_page_error = self
            .session_load
            .output_page_error
            .as_ref()
            .and_then(|(item_id, error)| (item_id == &output.id).then(|| error.clone()));
        let copy_output_id = output.id.clone();
        let copy_output_preview = output.text.clone();
        let copy_output_truncated = output.truncated;
        let viewer_focus = self
            .inspector
            .output_viewer_trigger_focus
            .borrow_mut()
            .entry("inspector".to_string())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let output_header = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_medium()
                    .child(output.title.clone()),
            )
            .when(is_selected_output, |header| {
                header
                    .child(
                        Tag::custom(colors.secondary, colors.muted_foreground, themes::soft_edge_color(&colors))
                            .small_floor()
                            .rounded_full()
                            .child(rust_i18n::t!("app.inspector.history_tag").to_string()),
                    )
                    .child(
                        desktop_ghost_button("output-follow-latest")
                            .icon(IconName::Activity)
                            .small()
                            .accessibility_label(rust_i18n::t!("app.inspector.follow_latest").to_string())
                            .tooltip(rust_i18n::t!("app.inspector.follow_latest_tooltip").to_string())
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.inspector.selected_output_id = None;
                                cx.notify();
                            })),
                    )
            })
            .when(output.running, |header| {
                header.child(
                    Tag::custom(colors.secondary, colors.foreground, themes::soft_edge_color(&colors))
                        .small_floor()
                        .child(rust_i18n::t!("app.inspector.status_running").to_string()),
                )
            })
            .child(
                desktop_ghost_button("open-output-viewer")
                    .label("Open output viewer")
                    .small()
                    .track_focus(&viewer_focus)
                    .on_click({
                        let row_id = output.row_id.clone();
                        cx.listener(move |view, _, window, cx| {
                            view.open_output_viewer_for(row_id.clone(), window, cx);
                        })
                    }),
            )
            .child(
                desktop_ghost_button("copy-output")
                    .icon(IconName::Copy)
                    .accessibility_label(if has_more_output || output.truncated {
                        rust_i18n::t!("app.inspector.copy_loaded").to_string()
                    } else {
                        rust_i18n::t!("app.inspector.copy_output").to_string()
                    })
                    .tooltip(if has_more_output || output.truncated {
                        rust_i18n::t!("app.inspector.copy_loaded_notice").to_string()
                    } else {
                        rust_i18n::t!("app.inspector.copy_captured").to_string()
                    })
                    .small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let text = restored_output_for_copy(
                            &copy_output_id,
                            &copy_output_preview,
                            &view.session_load.restored_output_pages,
                            has_more_output,
                        );
                        let text = inspector::output_with_truncation_notice(&text.into(), copy_output_truncated);
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.to_string()));
                        super::super::notifications::copied_to_clipboard(window, cx);
                    })),
            );
        pane = pane.child(output_header);
        if output.truncated && !has_more_output && !output.running {
            let notice = if self.session_load.live_output_spools.contains_key(&output.row_id) {
                "Earlier output is not shown here; open the output viewer to read the capture."
            } else {
                "Earlier output is not available in this inspector; the capture may be incomplete."
            };
            pane = pane.child(
                div()
                    .id("output-unavailable-notice")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(notice)
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(notice),
            );
        }
        if has_more_output || output_page_loading || output_page_error.is_some() {
            let output_id = output.id.clone();
            let mut recovery = div().w_full().px_3().py_1().flex().items_center().gap_2();
            if has_more_output {
                recovery = recovery.child(
                    desktop_ghost_button("load-more-output")
                        .label(if output_page_loading {
                            rust_i18n::t!("app.inspector.loading_output").to_string()
                        } else {
                            rust_i18n::t!("app.inspector.load_more_output").to_string()
                        })
                        .small()
                        .accessibility_label(if output_page_loading {
                            rust_i18n::t!("app.inspector.loading_more_output").to_string()
                        } else {
                            rust_i18n::t!("app.inspector.load_more_output").to_string()
                        })
                        .desktop_disabled(self.session_load.output_page_pending.is_some())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.request_more_captured_output(&output_id, cx);
                        })),
                );
            }
            if output_page_loading {
                // The Status node must carry the same name it paints: nested
                // shimmer text alone yields no accessible label.
                let message = rust_i18n::t!("app.inspector.reading_next_page").to_string();
                recovery = recovery.child(
                    div()
                        .id("output-page-loading")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(message.clone())
                        .text_xs()
                        .text_color(colors.muted_foreground)
                        .child(shimmer_label("output-page-loading-label", message, colors.muted_foreground, cx)),
                );
            }
            if let Some(error) = output_page_error {
                recovery = recovery.child(warning_alert("output-page-error", error, &colors));
            }
            pane = pane.child(recovery);
        }
        // Line filter over the loaded tail; follow-tracking above keeps using
        // the unfiltered tail so live growth still pins while filtered.
        let filter_query = self.inspector.output_filter_input.read(cx).value().trim().to_string();
        let filtering = !filter_query.is_empty();
        let (shown_text, matched_lines, total_lines) = if filtering {
            let (text, matched, total) = inspector::filter_output_lines(&tail, &filter_query);
            (gpui_kit::SharedString::from(text), matched, total)
        } else {
            (tail.clone(), 0, 0)
        };
        let filter_count = filtering.then(|| {
            rust_i18n::t!("app.inspector.filtered_count", shown = matched_lines, total = total_lines).to_string()
        });
        pane = pane.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .child(
                    Input::new(&self.inspector.output_filter_input)
                        .id("output-filter")
                        .flex_1()
                        .min_w_0()
                        .small()
                        .aria_label(rust_i18n::t!("app.inspector.filter_output_lines").to_string())
                        .prefix(Icon::new(IconName::Search).size_4())
                        .cleanable(true),
                )
                .when_some(filter_count, |row, count| {
                    row.child(
                        div()
                            .id("output-filter-count")
                            .test_support()
                            .role(gpui_kit::Role::Label)
                            .aria_label(count.clone())
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(count),
                    )
                }),
        );
        let body_content = if filtering && matched_lines == 0 {
            let note = rust_i18n::t!("app.inspector.no_matching_output_lines").to_string();
            div()
                .id("output-filter-empty")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(note.clone())
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_3()
                .text_sm()
                .text_color(colors.muted_foreground)
                .child(note)
                .into_any_element()
        } else {
            render_selectable_output_text("output-body-text", &shown_text)
        };
        pane.child(
            div()
                .relative()
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("output-body")
                        .lock_scroll_axis()
                        .test_support()
                        .role(gpui_kit::Role::Label)
                        .aria_label(shown_text.clone())
                        .flex_1()
                        .min_h_0()
                        .track_scroll(&self.inspector.output_scroll)
                        .overflow_y_scroll()
                        .vertical_scrollbar(&self.inspector.output_scroll)
                        .p_3()
                        .text_xs()
                        .font_family(mono)
                        .text_size(theme.mono_font_size)
                        .child(body_content),
                )
                .when(!pinned, |wrap| {
                    // Bottom-centered overlay in the transcript jump-button
                    // shape: icon-only circle, label carried by tooltip and
                    // accessible name.
                    let label = rust_i18n::t!("app.inspector.jump_latest").to_string();
                    wrap.child(
                        div().absolute().left_0().right_0().bottom_2().flex().justify_center().child(
                            desktop_secondary_button("output-jump-latest")
                                .icon(IconName::ArrowDown)
                                .accessibility_label(label.clone())
                                .tooltip(label)
                                .rounded(theme.radius_full())
                                .border_1()
                                .border_color(themes::soft_edge_color(&colors))
                                .text_color(colors.foreground)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.inspector.output_scroll.scroll_to_bottom();
                                    cx.notify();
                                })),
                        ),
                    )
                }),
        )
        .into_any_element()
    }
}

/// Whether the Output pane sits at its live edge. The scroll offset runs
/// from 0 (top) to `-max` (bottom), so the remaining distance fits a pixel.
fn output_pinned_to_bottom(scroll: &ScrollHandle) -> bool {
    scroll.offset().y + scroll.max_offset().y <= px(1.)
}
