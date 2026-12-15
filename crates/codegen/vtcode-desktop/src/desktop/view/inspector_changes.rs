//! Inspector frame: tab state, dispatch, and the Changes panel with review.

use super::*;
mod kinds;
pub(super) use kinds::*;

impl DesktopView {
    /// Entry indexes matching the active kind filter, newest first.
    pub(super) fn visible_change_indexes(&self) -> Vec<usize> {
        let filter = self.inspector.change_kind_filter;
        self.inspector
            .changes
            .entries()
            .iter()
            .enumerate()
            .filter(|(_, entry)| filter.is_none_or(|kind| kind == entry.kind))
            .map(|(index, _)| index)
            .collect()
    }

    /// Toggle the Changes list kind filter; selecting the active kind clears it.
    pub(super) fn toggle_change_kind_filter(&mut self, kind: DiffFileKind) {
        self.inspector.change_kind_filter = if self.inspector.change_kind_filter == Some(kind) {
            None
        } else {
            Some(kind)
        };
    }

    fn select_inspector_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.update_inspector_tab(index, false, Some(window), cx);
    }

    fn select_inspector_tab_from_keyboard(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.update_inspector_tab(index, true, Some(window), cx);
    }

    /// Tabs on the inspector rail. Plan joins only while a plan approval
    /// carries viewable markdown and Tasks joins only with tracker activity,
    /// so the five persistent tabs keep their no-scroll fit at default width.
    pub(super) fn visible_inspector_tabs(&self) -> Vec<InspectorTab> {
        InspectorTab::ALL
            .into_iter()
            .filter(|tab| *tab != InspectorTab::Plan || self.has_pending_plan_proposal())
            .filter(|tab| *tab != InspectorTab::Tasks || self.tracker_snapshot.is_some())
            .collect()
    }

    /// Whether a plan approval with viewable markdown currently waits. The
    /// Plan tab's rail membership and selection fallback both key off this.
    fn has_pending_plan_proposal(&self) -> bool {
        has_viewable_plan_markdown(
            self.interaction_panel
                .interaction
                .as_ref()
                .and_then(|interaction| interaction.plan_markdown.as_deref()),
        )
    }

    /// Drop a stranded conditional-tab selection when its content leaves.
    /// Call after every interaction replacement or clear (Plan) and every
    /// tracker snapshot clear (Tasks).
    pub(super) fn reset_hidden_inspector_tab_if_stranded(&mut self) {
        if self.inspector.inspector_tab == InspectorTab::Plan && !self.has_pending_plan_proposal() {
            self.inspector.inspector_tab = InspectorTab::Changes;
        }
        if self.inspector.inspector_tab == InspectorTab::Tasks && self.tracker_snapshot.is_none() {
            self.inspector.inspector_tab = InspectorTab::Changes;
        }
    }

    pub(super) fn set_inspector_tab(&mut self, tab: InspectorTab, cx: &mut Context<Self>) {
        if let Some(index) = self.visible_inspector_tabs().iter().position(|candidate| *candidate == tab) {
            self.update_inspector_tab(index, true, None, cx);
        }
    }

    /// Reveal the inspector on one tab without moving focus, for transcript
    /// CTAs that navigate beside the reading position. These CTAs leave Zen:
    /// the dock is a normal-mode panel and the user did not ask to keep Zen.
    /// Postcondition: `inspector_open` holds, `inspector_tab == tab`, and
    /// `zen_mode` is off.
    pub(super) fn open_inspector_tab(&mut self, tab: InspectorTab, cx: &mut Context<Self>) {
        self.pane_layout.zen_mode = false;
        self.pane_layout.zen_inspector_revealed = false;
        self.reveal_inspector_tab(tab, cx);
    }

    /// Reveal the inspector on one tab while honoring an active Zen choice.
    /// In Zen the dock is hidden until explicitly requested; the reveal flag
    /// keeps it visible for this Zen session without persisting a mode change.
    pub(super) fn reveal_inspector_tab(&mut self, tab: InspectorTab, cx: &mut Context<Self>) {
        if self.pane_layout.zen_mode {
            self.pane_layout.zen_inspector_revealed = true;
        }
        self.inspector.inspector_open = true;
        self.set_inspector_tab(tab, cx);
    }

    fn update_inspector_tab(&mut self, index: usize, reveal: bool, focus: Option<&mut Window>, cx: &mut Context<Self>) {
        let visible = self.visible_inspector_tabs();
        if let Some(tab) = visible.get(index) {
            self.inspector.inspector_tab = *tab;
            if self.inspector.inspector_tab == InspectorTab::Files {
                self.ensure_file_tree(cx);
            }
            if reveal {
                self.inspector.inspector_tabs_scroll.scroll_to_item(index);
            }
            if let Some(window) = focus {
                self.inspector.inspector_focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    fn cycle_inspector_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_inspector_tabs();
        let count = visible.len();
        let current = visible
            .iter()
            .position(|tab| *tab == self.inspector.inspector_tab)
            .unwrap_or_default();
        let index = if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        };
        self.select_inspector_tab_from_keyboard(index, window, cx);
    }

    /// Right-hand context inspector: derived Changes, Files, Activity,
    /// Output, Utilities, and Plan views over the same transcript the
    /// conversation renders. The panel is a separated card beside the
    /// workspace surface,
    /// so it carries the main-container canvas fill at the side-panel radius
    /// tier while every tab body shares [`inspector_tab_body`].
    pub(super) fn render_inspector(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let goal_pin = self.render_inspector_goal_pin(cx);
        let tasks_pin = inspector_panels::tasks::render_inspector_tasks_pin(self, cx);
        let panel = div()
            .id("inspector-panel")
            .test_support()
            .w(px(self.pane_layout.inspector_width))
            .min_w(px(MIN_PANE_WIDTH))
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(colors.background)
            // Fullscreen Zen has no drag strip above the floating chrome, so
            // a revealed dock clears the same header band as the browser page.
            .when(
                self.pane_layout.zen_mode && self.pane_layout.zen_inspector_revealed && window.is_fullscreen(),
                |panel| panel.pt_10(),
            )
            .when_some(goal_pin, |panel, pin| panel.child(pin))
            .when_some(tasks_pin, |panel, pin| panel.child(pin))
            .child(self.render_inspector_tab_bar(cx));

        let content = match self.inspector.inspector_tab {
            InspectorTab::Changes => self.render_changes_tab(&colors, cx),
            InspectorTab::Files => self.render_inspector_files_tab(cx),
            InspectorTab::Activity => self.render_activity_tab(&colors, cx),
            InspectorTab::Tasks => self.render_tasks_tab(&colors, cx),
            InspectorTab::Output => self.render_output_tab(cx),
            InspectorTab::Utilities => self.render_utilities(cx),
            InspectorTab::Plan => self.render_plan_tab(cx),
        };
        let _changed = self.routes.inspector_motion.update(
            self.inspector.inspector_tab,
            false,
            false,
            cx.background_executor().now(),
        );
        let content = self.routes.inspector_motion.fade(
            div().flex_1().min_h_0().min_w_0().flex().flex_col().child(content),
            true,
            window,
            cx,
        );
        panel
            .child(content)
            .when(self.inspector.inspector_tab == InspectorTab::Changes, |panel| {
                panel
                    .key_context(key_context::DIFF_REVIEW)
                    .on_action(cx.listener(|view, _: &NextReviewFile, _, cx| view.navigate_change_file(true, cx)))
                    .on_action(cx.listener(|view, _: &PreviousReviewFile, _, cx| view.navigate_change_file(false, cx)))
            })
            .navigation_fade("inspector-fade", true, false, cx.theme())
            .into_any_element()
    }

    /// Plan-approval proposal: the shared viewer over the pending
    /// interaction's markdown. The tab only joins the rail while a plan
    /// waits; the empty branch below is unreachable-by-construction
    /// insurance so a stranded selection degrades gracefully, never blank.
    fn render_plan_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let pane = inspector_tab_body().id("inspector-plan-tab").test_support();
        let markdown = self
            .interaction_panel
            .interaction
            .as_ref()
            .and_then(|interaction| interaction.plan_markdown.as_deref())
            .unwrap_or_default();
        if !has_viewable_plan_markdown(Some(markdown)) {
            return pane
                .child(
                    div()
                        .id("inspector-plan-empty")
                        .test_support()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(empty_state(
                            rust_i18n::t!("app.inspector.empty_plan_title").to_string(),
                            rust_i18n::t!("app.inspector.empty_plan_description").to_string(),
                            IconName::ListChecks,
                        )),
                )
                .into_any_element();
        }
        pane.child(render_markdown_view(
            "inspector-plan-proposal".to_string(),
            markdown.into(),
            MarkdownViewHeight::Fill,
            cx,
        ))
        .into_any_element()
    }

    /// Tab rail header: folder tabs at the shared medium size with tracked
    /// reveal for keyboard and programmatic selection, an overflow menu for
    /// narrowed rails, and the close control in the bar suffix. The rail
    /// shares the `px_3` content spine with no bottom gap, so the selected
    /// tab joins the panel below it.
    fn render_inspector_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let inspector_view = cx.entity().downgrade();
        let selected_tab = self.inspector.inspector_tab;
        let visible_tabs = self.visible_inspector_tabs();
        let overflow_label = rust_i18n::t!("app.inspector.inspector_tabs").to_string();
        let overflow = desktop_ghost_button("inspector-tabs-menu")
            .small()
            .dropdown_caret(true)
            .accessibility_label(overflow_label.clone())
            .tooltip(overflow_label)
            .dropdown_menu(move |mut menu, _, _| {
                for (index, tab) in visible_tabs.iter().enumerate() {
                    let view = inspector_view.clone();
                    menu = menu.item(
                        gpui_kit::component::menu::PopupMenuItem::new(tab.label())
                            .checked(*tab == selected_tab)
                            .on_click(move |_, window, cx| {
                                if let Some(view) = view.upgrade() {
                                    view.update(cx, |view, cx| {
                                        view.select_inspector_tab_from_keyboard(index, window, cx)
                                    });
                                }
                            }),
                    );
                }
                menu
            })
            // Right-edge trigger: keep the TopRight anchor Kit's menu button
            // used so the popup opens leftward instead of past the panel.
            .anchor(Anchor::TopRight);
        div()
            .id("inspector-navigation")
            .test_support()
            .key_context(key_context::INSPECTOR)
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.inspector.inspector_tabs").to_string())
            .aria_description(rust_i18n::t!("app.inspector.tabs_hint").to_string())
            .border_1()
            .border_color(colors.border.opacity(0.))
            .focus_visible(|style| style.border_color(colors.ring))
            .px_3()
            .pt_3()
            .on_action(cx.listener(|view, _: &NextInspectorTab, window, cx| view.cycle_inspector_tab(true, window, cx)))
            .on_action(
                cx.listener(|view, _: &PreviousInspectorTab, window, cx| view.cycle_inspector_tab(false, window, cx)),
            )
            .on_action(cx.listener(|view, _: &FirstInspectorTab, window, cx| {
                view.select_inspector_tab_from_keyboard(0, window, cx)
            }))
            .on_action(cx.listener(|view, _: &LastInspectorTab, window, cx| {
                let last = view.visible_inspector_tabs().len().saturating_sub(1);
                view.select_inspector_tab_from_keyboard(last, window, cx)
            }))
            .child(
                div()
                    .id("inspector-tabs-focus")
                    .test_support()
                    .track_focus(&self.inspector.inspector_focus)
                    .child(
                        desktop_folder_tab_bar("inspector-tabs")
                            .track_scroll(&self.inspector.inspector_tabs_scroll)
                            .suffix(
                                div().flex().items_center().child(overflow).child(
                                    desktop_ghost_button("close-inspector")
                                        .icon(IconName::X)
                                        .small()
                                        .accessibility_label(rust_i18n::t!("app.navigation.hide_panel").to_string())
                                        .tooltip_with_action(
                                            rust_i18n::t!(i18n::NAVIGATION_TOGGLE_INSPECTOR).to_string(),
                                            &ToggleInspector,
                                            Some(key_context::DESKTOP),
                                        )
                                        .dispatches_desktop_action(ToggleInspector, self.focus_handle.clone()),
                                ),
                            )
                            .selected_index(
                                self.visible_inspector_tabs()
                                    .iter()
                                    .position(|tab| *tab == self.inspector.inspector_tab)
                                    .unwrap_or_default(),
                            )
                            .on_click(cx.listener(|view, index: &usize, window, cx| {
                                view.select_inspector_tab(*index, window, cx)
                            }))
                            .children(
                                self.visible_inspector_tabs()
                                    .into_iter()
                                    .map(|tab| Tab::new().label(tab.label())),
                            ),
                    ),
            )
    }

    fn render_changes_tab(
        &mut self,
        colors: &gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.current_route() == Route::Review {
            return div()
                .p_4()
                .text_sm()
                .when(self.restored_history.restored_review_history_incomplete, |container| {
                    container.child(warning_alert(
                        "review-history-warning",
                        rust_i18n::t!("app.inspector.partial_review_history").to_string(),
                        colors,
                    ))
                })
                .child(rust_i18n::t!("app.workspace_review.expanded_in_inspector").to_string())
                .into_any_element();
        }
        let content = self.render_changes_content(false, colors, cx);
        let mut content_panel = div().w_full().flex_1().min_h_0().flex().flex_col();
        if self.restored_history.restored_review_history_incomplete {
            content_panel = content_panel.child(div().pt_2().child(warning_alert(
                "review-history-warning",
                rust_i18n::t!("app.inspector.partial_review_history").to_string(),
                colors,
            )));
        }
        inspector_tab_body()
            .id("inspector-changes-tab")
            .child(
                div().px_3().py_2().child(
                    desktop_ghost_button("review-working-tree")
                        .label(rust_i18n::t!("app.workspace_review.review_working_tree").to_string())
                        .icon(IconName::GitCompare)
                        .tooltip_with_action(
                            rust_i18n::t!("app.workspace_review.review_working_tree").to_string(),
                            &OpenWorkspaceReview,
                            Some(key_context::DESKTOP),
                        )
                        .small()
                        .desktop_disabled(self.backend.is_none() || self.service_info.is_none())
                        .dispatches_desktop_action(OpenWorkspaceReview, self.focus_handle.clone()),
                ),
            )
            .child(content_panel.child(content))
            .test_support()
            .into_any_element()
    }

    fn render_changes_content(
        &mut self,
        expanded: bool,
        colors: &gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let diff_foreground =
            themes::diff_text_foreground(colors.background, colors.foreground, colors.success, colors.danger);
        let mut body = div().w_full().flex_1().min_h_0().flex().flex_col();

        if self.inspector.changes.is_empty() {
            return empty_state(
                rust_i18n::t!("app.inspector.empty_changes_title").to_string(),
                rust_i18n::t!("app.inspector.empty_changes_description").to_string(),
                IconName::GitCompare,
            )
            .into_any_element();
        }

        let filter = self.inspector.change_kind_filter;
        let visible: Rc<Vec<usize>> = Rc::new(self.visible_change_indexes());
        let mut kinds_present = Vec::with_capacity(3);
        for kind in [DiffFileKind::Add, DiffFileKind::Delete, DiffFileKind::Update] {
            // The active filter stays rendered even at zero so it never
            // strands: the toggle that set it is always the toggle that clears it.
            if filter == Some(kind) || self.inspector.changes.entries().iter().any(|entry| entry.kind == kind) {
                kinds_present.push(kind);
            }
        }
        let files_count = if filter.is_some() {
            rust_i18n::t!(
                "app.inspector.filtered_count",
                shown = visible.len(),
                total = self.inspector.changes.entries().len()
            )
            .to_string()
        } else {
            rust_i18n::t!("app.inspector.files_count", count = self.inspector.changes.entries().len()).to_string()
        };
        let filtered_preview_count = self.inspector.changes.filtered_preview_count(filter);
        let totals = self.inspector.changes.totals();
        let files_header = panel_header(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .text_xs()
                .child(
                    div()
                        .id("change-files-count")
                        .test_support()
                        .role(gpui_kit::Role::Label)
                        .aria_label(files_count.clone())
                        .child(files_count),
                )
                .when_some(totals, |summary, (additions, deletions)| {
                    summary
                        .child(div().text_color(colors.success).child(format!("+{additions}")))
                        .child(div().text_color(colors.danger).child(format!("−{deletions}")))
                })
                .when(totals.is_none(), |summary| {
                    summary.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(colors.muted_foreground)
                            .child(rust_i18n::t!("app.inspector.partial_totals").to_string()),
                    )
                }),
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .child(
                    desktop_ghost_button("previous-change-file")
                        .icon(IconName::ChevronLeft)
                        .accessibility_label(rust_i18n::t!("app.inspector.previous_file").to_string())
                        .tooltip_with_action(
                            rust_i18n::t!("app.inspector.previous_file").to_string(),
                            &PreviousReviewFile,
                            Some(key_context::DIFF_REVIEW),
                        )
                        .small()
                        .desktop_disabled(filtered_preview_count < 2)
                        .on_click(cx.listener(|view, _, _, cx| view.navigate_change_file(false, cx))),
                )
                .child(
                    desktop_ghost_button("next-change-file")
                        .icon(IconName::ChevronRight)
                        .accessibility_label(rust_i18n::t!("app.inspector.next_file").to_string())
                        .tooltip_with_action(
                            rust_i18n::t!("app.inspector.next_file").to_string(),
                            &NextReviewFile,
                            Some(key_context::DIFF_REVIEW),
                        )
                        .small()
                        .desktop_disabled(filtered_preview_count < 2)
                        .on_click(cx.listener(|view, _, _, cx| view.navigate_change_file(true, cx))),
                ),
        );

        let change_row_height = scale_row_height_for_ui_font(CHANGE_ROW_HEIGHT, cx.theme().font_size);
        let change_sizes = self.inspector.change_row_sizes.get(visible.len(), change_row_height);
        let max_height = if expanded { 220. } else { 112. };
        let mut visible_rows = 0;
        let mut list_height = 0.;
        while visible_rows < visible.len() && list_height + change_row_height <= max_height {
            visible_rows += 1;
            list_height += change_row_height;
        }
        if visible_rows == 0 {
            list_height = change_row_height;
        }
        let change_row_colors = *colors;
        let change_list = div()
            .id("change-list")
            .test_support()
            .role(gpui_kit::Role::List)
            .aria_label(rust_i18n::t!("app.inspector.changed_files").to_string())
            .relative()
            .w_full()
            .h(px(list_height))
            .max_h(px(max_height))
            .min_h_0()
            .overflow_hidden()
            .child(
                v_virtual_list(cx.entity(), "change-virtual-list", change_sizes, move |view, visible_range, _, cx| {
                    visible_range
                        .filter_map(|index| {
                            let entry_index = visible.get(index)?;
                            let entry = view.inspector.changes.entries().get(*entry_index)?;
                            let path = entry.path.clone();
                            let selected = view.inspector.selected_change.as_deref() == Some(entry.path.as_str());
                            let preview_available = view.inspector.changes.has_preview(&path);
                            let file_summary = match (entry.additions, entry.deletions) {
                                (Some(additions), Some(deletions)) => format!("+{additions} −{deletions}"),
                                _ if entry.preview_incomplete => {
                                    rust_i18n::t!("app.inspector.partial_diff").to_string()
                                }
                                _ => rust_i18n::t!("app.inspector.preview_unavailable").to_string(),
                            };
                            let kind_label = change_kind_badge(entry.kind, &change_row_colors);
                            let kind_name = change_kind_name(entry.kind);
                            let row_accessibility_label = format!("{kind_name} {path}, {file_summary}");
                            Some(
                                div()
                                    .id(opaque_path_element_id("change-list-item", &path))
                                    .test_support()
                                    .role(gpui_kit::Role::ListItem)
                                    .aria_label(row_accessibility_label)
                                    .aria_position_in_set(index + 1)
                                    .aria_size_of_set(visible.len())
                                    .aria_selected(selected)
                                    .h(px(change_row_height))
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .rounded_md()
                                    .when(selected, |row| row.bg(change_row_colors.secondary))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .w(px(14.))
                                            .text_color(kind_label.1)
                                            .child(kind_label.0),
                                    )
                                    .child(div().flex_1().min_w_0().text_sm().truncate().child(path.clone()))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(change_row_colors.muted_foreground)
                                            .child(file_summary),
                                    )
                                    .child(
                                        desktop_ghost_button(opaque_path_element_id("change-row", &path))
                                            .icon(IconName::ChevronRight)
                                            .accessibility_label({
                                                let suffix = if selected {
                                                    rust_i18n::t!("app.inspector.selected_suffix").to_string()
                                                } else {
                                                    String::new()
                                                };
                                                if preview_available {
                                                    rust_i18n::t!(
                                                        "app.inspector.review_file",
                                                        path = path.as_str(),
                                                        suffix = suffix.as_str()
                                                    )
                                                    .to_string()
                                                } else {
                                                    rust_i18n::t!(
                                                        "app.inspector.preview_unavailable_for",
                                                        path = path.as_str(),
                                                        suffix = suffix.as_str()
                                                    )
                                                    .to_string()
                                                }
                                            })
                                            .tooltip(if preview_available {
                                                path.clone()
                                            } else {
                                                rust_i18n::t!(
                                                    "app.inspector.preview_unavailable_for",
                                                    path = path.as_str(),
                                                    suffix = ""
                                                )
                                                .to_string()
                                            })
                                            .small()
                                            .desktop_disabled(!preview_available)
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| this.select_change(path.clone(), cx)),
                                            ),
                                    )
                                    .into_any_element(),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .track_scroll(&self.inspector.change_list_scroll),
            )
            .child(Scrollbar::vertical(&self.inspector.change_list_scroll));
        let mut file_column = div().w_full().flex().flex_col().child(files_header);
        // The filter only earns its row when kinds actually differ, but the row
        // always stays while a filter is active so the toggle can clear it.
        // Each button stays fully labeled so the row needs no group chrome.
        if kinds_present.len() > 1 || filter.is_some() {
            file_column = file_column.child(
                div()
                    .id("change-kind-filter")
                    .test_support()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .py_1()
                    .children(kinds_present.iter().map(|kind| {
                        let kind = *kind;
                        let active = filter == Some(kind);
                        let name = change_kind_name(kind);
                        let (letter, tone) = change_kind_badge(kind, colors);
                        let tooltip = if active {
                            rust_i18n::t!("app.inspector.show_all_files").to_string()
                        } else {
                            rust_i18n::t!("app.inspector.filter_by_status", status = name.as_str()).to_string()
                        };
                        desktop_ghost_button(format!("change-filter-{}", change_kind_slug(kind)))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(div().text_xs().font_semibold().text_color(tone).child(letter))
                                    .child(div().text_sm().child(name.clone())),
                            )
                            .accessibility_label(name)
                            .tooltip(tooltip)
                            .toggled(active)
                            .selected(active)
                            .small()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.toggle_change_kind_filter(kind);
                                cx.notify();
                            }))
                    })),
            );
        }
        body = body.child(diff_pane_group(file_column.child(change_list), colors));

        // Full syntax-highlighted diff of the selected file.
        if let (Some(path), Some(viewer)) =
            (self.inspector.selected_change.clone(), self.inspector.change_viewer.clone())
        {
            let patch = self.inspector.changes.patch_for(&self.transcript, &path);
            let rel_path = path.clone();
            let mut viewer_panel = div().w_full().flex_1().min_h_0().flex().flex_col();
            let mut header = div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py_2()
                .child(div().flex_1().min_w_0().truncate().text_sm().font_medium().child(path));
            if expanded {
                let mode = viewer.read(cx).mode();
                for (id, label, target) in [
                    ("review-unified", rust_i18n::t!(i18n::WORKSPACE_REVIEW_UNIFIED).to_string(), DiffMode::Unified),
                    ("review-split", rust_i18n::t!(i18n::WORKSPACE_REVIEW_SPLIT).to_string(), DiffMode::Split),
                ] {
                    let selected_suffix = if mode == target {
                        rust_i18n::t!("app.inspector.selected_suffix").to_string()
                    } else {
                        String::new()
                    };
                    let accessible_label = rust_i18n::t!(
                        "app.inspector.diff_view_label",
                        label = label.as_str(),
                        suffix = selected_suffix.as_str()
                    )
                    .to_string();
                    header = header.child(
                        desktop_ghost_button(id)
                            .label(label)
                            .accessibility_label(accessible_label)
                            .small()
                            .when(mode == target, |button| button.bg(colors.secondary))
                            .on_click(cx.listener(move |view, _, _, cx| view.set_inspector_diff_mode(target, cx))),
                    );
                }
                header = header
                    .child(
                        desktop_ghost_button("review-previous-change")
                            .icon(IconName::ArrowUp)
                            .accessibility_label(rust_i18n::t!("app.inspector.previous_change").to_string())
                            .tooltip_with_action(
                                rust_i18n::t!("app.inspector.previous_change").to_string(),
                                &PreviousReviewChange,
                                Some(key_context::DIFF_REVIEW),
                            )
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| view.navigate_review_change(false, cx))),
                    )
                    .child(
                        desktop_ghost_button("review-next-change")
                            .icon(IconName::ArrowDown)
                            .accessibility_label(rust_i18n::t!("app.inspector.next_change").to_string())
                            .tooltip_with_action(
                                rust_i18n::t!("app.inspector.next_change").to_string(),
                                &NextReviewChange,
                                Some(key_context::DIFF_REVIEW),
                            )
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| view.navigate_review_change(true, cx))),
                    );
            } else {
                header = header.child(
                    desktop_ghost_button("expand-change-review")
                        .icon(IconName::Maximize2)
                        .accessibility_label(rust_i18n::t!("app.inspector.expand_review").to_string())
                        .tooltip(rust_i18n::t!("app.inspector.expand_review").to_string())
                        .small()
                        .on_click(cx.listener(|view, _, window, cx| view.open_review(window, cx))),
                );
            }
            if let Some(patch) = patch {
                header = header.child(
                    desktop_ghost_button("copy-change-patch")
                        .icon(IconName::Copy)
                        .accessibility_label(rust_i18n::t!("app.inspector.copy_patch").to_string())
                        .tooltip(rust_i18n::t!("app.inspector.copy_patch").to_string())
                        .small()
                        .on_click(move |_, window, app| {
                            app.write_to_clipboard(gpui_kit::ClipboardItem::new_string(patch.to_string()));
                            super::super::notifications::copied_to_clipboard(window, app);
                        }),
                );
            }
            header = header.child(
                desktop_ghost_button("open-change-file")
                    .icon(IconName::ExternalLink)
                    .accessibility_label(rust_i18n::t!("app.inspector.open_file").to_string())
                    .tooltip(rust_i18n::t!("app.inspector.open_file").to_string())
                    .small()
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_file_preview(rel_path.clone(), window, cx)),
                    ),
            );
            viewer_panel = viewer_panel.child(header).child(
                div()
                    .id("change-diff-view")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        diff_preferences::apply_diff_appearance(
                            Diff::new(&viewer),
                            &self.preferences.diff,
                            expanded || self.preferences.diff.soft_wrap(),
                        )
                        .text_color(diff_foreground),
                    ),
            );
            body = body
                .child(row_divider(colors))
                .child(diff_pane_group(viewer_panel, colors).flex_1());
        }
        body.into_any_element()
    }

    pub(super) fn render_change_review(&mut self, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let workspace_review = self.review_screen.workspace_review.is_some();
        let content = if workspace_review {
            self.render_workspace_review_content(cx)
        } else {
            self.render_changes_content(true, &colors, cx)
        };
        let title = if workspace_review {
            rust_i18n::t!("app.workspace_review.title").to_string()
        } else {
            rust_i18n::t!("app.workspace_review.session_title").to_string()
        };
        let description = if workspace_review {
            rust_i18n::t!("app.workspace_review.description").to_string()
        } else {
            rust_i18n::t!("app.workspace_review.session_description").to_string()
        };
        dismissable_route_page(
            div()
                .id("diff-review-panel")
                .test_support()
                .track_focus(&self.review_screen.review_focus)
                .role(gpui_kit::Role::Dialog)
                .aria_label(title.clone())
                .key_context(key_context::DIFF_REVIEW)
                .size_full()
                .flex()
                .flex_col()
                .rounded_xl()
                .bg(colors.secondary)
                // Inner presses stop here so the gutter only sees true
                // background presses.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|view, _: &NextReviewChange, _, cx| view.navigate_review_change(true, cx)))
                .on_action(cx.listener(|view, _: &PreviousReviewChange, _, cx| view.navigate_review_change(false, cx)))
                .on_action(cx.listener(|view, _: &NextReviewFile, _, cx| view.navigate_workspace_review_file(true, cx)))
                .on_action(
                    cx.listener(|view, _: &PreviousReviewFile, _, cx| view.navigate_workspace_review_file(false, cx)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_4()
                        .py_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(panel_title(title, &colors))
                                .child(div().text_xs().text_color(colors.muted_foreground).child(description)),
                        )
                        .child(
                            desktop_dismiss_button(
                                "close-diff-review",
                                rust_i18n::t!("app.workspace_review.close_review").to_string(),
                            )
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.request_panel_dismiss(window, cx);
                            })),
                        ),
                )
                .child(content),
            cx,
        )
        .into_any_element()
    }

    fn navigate_review_change(&self, next: bool, cx: &mut Context<Self>) {
        let viewer = match &self.review_screen.workspace_review {
            Some(review) => review.viewer.as_ref(),
            None => self.inspector.change_viewer.as_ref(),
        };
        if let Some(viewer) = viewer {
            viewer.update(cx, |viewer, cx| {
                if next {
                    viewer.next_change(cx);
                } else {
                    viewer.previous_change(cx);
                }
            });
        }
    }
}
