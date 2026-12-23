//! Side pane host: secondary work docked beside a conversation that stays
//! mounted. This module owns placement, the tab strip, and focus; each tab's
//! content lives in its own submodule or feature module.
//!
//! The pane is not modal. Escape keeps its conversation meaning, and hiding
//! the pane returns focus to the composer.

use super::output_viewer::OutputViewer;
use super::*;
use gpui_kit::component::menu::PopupMenuItem;

mod activity;
mod changes;
mod files;
mod launcher;
mod overview;
mod terminal;

pub(super) use terminal::PendingCommand;

impl DesktopView {
    /// Resolve where the pane goes for this window. Settings and the thread
    /// browser own the whole slot, so the pane waits behind them.
    pub(super) fn side_pane_placement(&self, window: &Window) -> SidePanePlacement {
        if self.current_route() == Route::Workspace {
            self.workspace_pane_placement(window)
        } else {
            SidePanePlacement::Hidden
        }
    }

    /// Where the pane goes once the workspace is the route.
    fn workspace_pane_placement(&self, window: &Window) -> SidePanePlacement {
        let visible = self.side_pane.visible(self.pane_layout.zen_mode);
        self.side_pane
            .placement(visible, self.main_column_width(window), compact_viewport(window))
    }

    /// Whether `tab` is what the user sees in the pane right now.
    pub(super) fn side_pane_shows(&self, tab: SidePaneTab) -> bool {
        self.current_route() == Route::Workspace
            && self.side_pane.visible(self.pane_layout.zen_mode)
            && self.side_pane.active == Some(tab)
    }

    pub(super) fn toggle_side_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open() {
            return;
        }
        let showing = self.current_route() == Route::Workspace && self.side_pane.visible(self.pane_layout.zen_mode);
        if showing {
            self.side_pane.hide();
            self.focus_composer(window, cx);
        } else {
            self.reveal_side_pane(window, cx);
            self.focus_side_pane(window, cx);
        }
        self.save_preferences();
        cx.notify();
    }

    /// Open `tab`, or bring it forward when it is already open.
    pub(super) fn open_side_pane_tab(&mut self, tab: SidePaneTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open() {
            return;
        }
        self.reveal_side_pane(window, cx);
        self.side_pane.select(tab);
        if tab == SidePaneTab::Changes {
            self.ensure_workspace_review(window, cx);
        }
        self.focus_side_pane(window, cx);
        self.save_preferences();
        cx.notify();
    }

    pub(super) fn close_side_pane_tab(&mut self, tab: SidePaneTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.side_pane.close(tab) {
            return;
        }
        match tab {
            SidePaneTab::Activity => self.output_viewer = None,
            SidePaneTab::Changes => self.review_screen.clear(),
            SidePaneTab::Files => {
                self.files_pane.open_file = None;
                let _discarded = self.files_pane.rename.take_if(|rename| !rename.pending);
            }
            SidePaneTab::Terminal => self.terminal_pane.close(),
            SidePaneTab::Overview => {}
        }
        self.focus_side_pane(window, cx);
        self.save_preferences();
        cx.notify();
    }

    fn reveal_side_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active_route(window, cx);
        self.side_pane.reveal();
    }

    fn focus_side_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Only here, on a user's way in: a tab restored at launch or left open
        // across a workspace change starts no process by itself.
        if self.side_pane.active == Some(SidePaneTab::Terminal) {
            self.ensure_terminal(cx);
        }
        self.focus_side_pane_content(window, cx);
    }

    /// Focus what the active tab shows, starting nothing.
    pub(super) fn focus_side_pane_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.side_pane.active {
            Some(SidePaneTab::Terminal) if self.terminal_pane.tab.is_some() => &self.terminal_pane.focus,
            Some(SidePaneTab::Files) => return self.focus_files_pane(window, cx),
            Some(SidePaneTab::Changes) => &self.review_screen.review_focus,
            Some(SidePaneTab::Activity) => self
                .output_viewer
                .as_ref()
                .map_or(&self.side_pane.content_focus, OutputViewer::focus),
            Some(SidePaneTab::Overview | SidePaneTab::Terminal) | None => &self.side_pane.content_focus,
        }
        .focus(window, cx);
    }

    pub(super) fn side_pane_contains_focus(&self, window: &Window, cx: &App) -> bool {
        [
            &self.side_pane.content_focus,
            &self.side_pane.strip_focus,
            &self.side_pane.resize_focus,
            &self.review_screen.review_focus,
            &self.review_screen.source_focus,
            &self.files_pane.preview_focus,
            &self.files_pane.tree.focus_handle(cx),
            &self.terminal_pane.focus,
        ]
        .into_iter()
        .chain(self.output_viewer.as_ref().map(OutputViewer::focus))
        .any(|focus| focus.contains_focused(window, cx))
    }

    /// Show the conversation again when the pane covers it: a maximized pane
    /// goes back to its docked size, and one with no room to dock hides. Also
    /// from a page over the workspace, for what is there when it closes.
    pub(super) fn uncover_conversation(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.workspace_pane_placement(window) != SidePanePlacement::Full {
            return;
        }
        self.side_pane.maximized = false;
        if self.workspace_pane_placement(window) == SidePanePlacement::Full {
            self.side_pane.hide();
            self.save_preferences();
        }
        cx.notify();
    }

    /// Uncover the conversation for something about to appear in it. Focus
    /// leaves a covering pane, which may have no room to stay on screen.
    pub(super) fn show_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side_pane_placement(window) == SidePanePlacement::Full {
            self.focus_composer(window, cx);
        }
    }

    fn toggle_side_pane_maximized(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side_pane.maximized = !self.side_pane.maximized;
        if self.side_pane.maximized && !self.side_pane_contains_focus(window, cx) {
            self.focus_side_pane(window, cx);
        }
        cx.notify();
    }

    /// Title-bar and Zen toggle. The accessible name says what a press does.
    pub(super) fn render_side_pane_toggle(&self) -> Button {
        let shown = self.current_route() == Route::Workspace && self.side_pane.visible(self.pane_layout.zen_mode);
        let label = rust_i18n::t!("app.side_pane.toggle_label").to_string();
        desktop_ghost_button("side-pane-toggle")
            .icon(IconName::PanelRight)
            .small()
            .toggled(shown)
            .accessibility_label(label.clone())
            .tooltip_with_action(label, &ToggleSidePane, Some(key_context::DESKTOP))
            .dispatches_desktop_action(ToggleSidePane, self.focus_handle.clone())
    }

    /// The docked pane with its divider, sized by [`Self::side_pane_placement`].
    pub(super) fn render_docked_side_pane(
        &mut self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.side_pane.docked_width = Some(width);
        div()
            .relative()
            .flex_shrink_0()
            .w(px(width))
            .h_full()
            .flex()
            .child(pane_divider("side-pane-divider", true, &cx.theme().colors))
            .child(self.render_side_pane(window, cx))
            .child(self.render_resize_handle(ResizeEdge::SidePane, cx))
            .into_any_element()
    }

    pub(super) fn render_side_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // A restored tab, or one kept across a workspace or session change,
        // has no review yet. The service may only just have connected.
        if self.side_pane.active == Some(SidePaneTab::Changes) {
            self.ensure_workspace_review(window, cx);
            self.default_changes_source(window, cx);
        }
        let content = match self.side_pane.active {
            None => self.render_side_pane_launcher(cx),
            Some(SidePaneTab::Overview) => self.render_overview_pane(cx),
            Some(SidePaneTab::Activity) => self.render_activity_pane(cx),
            Some(SidePaneTab::Changes) => self.render_changes_pane(cx),
            Some(SidePaneTab::Files) => self.render_files_pane(cx),
            Some(SidePaneTab::Terminal) => self.render_terminal_pane(window, cx),
        };
        let colors = cx.theme().colors;
        div()
            .id("side-pane")
            .test_support()
            .role(gpui_kit::Role::Complementary)
            .aria_label(rust_i18n::t!("app.side_pane.pane_label").to_string())
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .child(self.render_side_pane_header(window, cx))
            .child(pane_divider("side-pane-header-divider", false, &colors))
            .children(self.render_covered_interaction(window, cx))
            .child(div().flex_1().min_h_0().w_full().flex().flex_col().child(content))
            .into_any_element()
    }

    /// A request waiting under a pane that covers the conversation. Focus stays
    /// with whoever is typing here, so this row is how they learn of it.
    fn render_covered_interaction(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let interaction = self.interaction_panel.interaction.as_ref()?;
        if self.side_pane_placement(window) != SidePanePlacement::Full {
            return None;
        }
        let message = if interaction.kind == protocol::InteractionKind::Question {
            rust_i18n::t!("app.notifications.input_waiting")
        } else {
            rust_i18n::t!("app.notifications.approval_waiting")
        };
        Some(
            div()
                .p_2()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(warning_alert(
                    "side-pane-request-waiting",
                    message.to_string(),
                    &cx.theme().colors,
                )))
                .child(
                    desktop_secondary_button("side-pane-show-request")
                        .label(rust_i18n::t!("app.side_pane.show_request").to_string())
                        .small()
                        .on_click(cx.listener(|view, _, window, cx| view.show_interaction(window, cx))),
                )
                .into_any_element(),
        )
    }

    fn render_side_pane_header(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let header = div()
            .id("side-pane-header")
            .h(px(TOOLBAR_HEIGHT))
            .bg(self.toolbar_surface(cx))
            .flex_shrink_0()
            .w_full()
            .flex()
            .items_center()
            .gap_1()
            .pr_2();
        self.window_drag_region(header, cx)
            .child(div().flex_1().min_w_0().h_full().flex().items_center().map(|strip| {
                if self.side_pane.tabs.is_empty() {
                    strip
                } else {
                    strip.child(self.render_side_pane_strip(window, cx))
                }
            }))
            .child(self.render_side_pane_add_menu(cx))
            .when(self.side_pane_can_dock(window), |header| {
                let label = if self.side_pane.maximized {
                    rust_i18n::t!("app.side_pane.restore").to_string()
                } else {
                    rust_i18n::t!("app.side_pane.maximize").to_string()
                };
                header.child(
                    desktop_ghost_button("side-pane-maximize")
                        .icon(if self.side_pane.maximized {
                            IconName::Minimize2
                        } else {
                            IconName::Maximize2
                        })
                        .small()
                        .toggled(self.side_pane.maximized)
                        .accessibility_label(label.clone())
                        .tooltip(label)
                        .on_click(cx.listener(|view, _, window, cx| view.toggle_side_pane_maximized(window, cx))),
                )
            })
            .into_any_element()
    }

    /// Maximize only means something when the window could dock the pane.
    fn side_pane_can_dock(&self, window: &Window) -> bool {
        !compact_viewport(window)
            && self.main_column_width(window)
                >= side_pane_state::CONVERSATION_MIN_WIDTH + side_pane_state::SIDE_PANE_MIN_WIDTH
    }

    fn render_side_pane_add_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let unopened: Vec<SidePaneTab> = SidePaneTab::ALL
            .into_iter()
            .filter(|tab| !self.side_pane.tabs.contains(tab))
            .collect();
        let label = rust_i18n::t!("app.side_pane.add_tab").to_string();
        let view = cx.entity().downgrade();
        desktop_ghost_button("side-pane-add")
            .icon(IconName::Plus)
            .small()
            .accessibility_label(label.clone())
            .tooltip(label)
            .desktop_disabled(unopened.is_empty())
            .dropdown_menu(move |menu, _, _| {
                unopened.iter().fold(menu, |menu, tab| {
                    let tab = *tab;
                    let view = view.clone();
                    menu.item(PopupMenuItem::new(tab.label()).icon(tab.icon()).on_click(move |_, window, cx| {
                        if let Some(view) = view.upgrade() {
                            view.update(cx, |view, cx| view.open_side_pane_tab(tab, window, cx));
                        }
                    }))
                })
            })
            .anchor(Anchor::TopRight)
            .into_any_element()
    }

    /// One tab stop, like the thread strip: arrows move a highlight and Enter
    /// opens it, so passing over a tab never starts its work.
    fn render_side_pane_strip(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        // The marker answers "what would Enter open", so it needs the keyboard here.
        let keyboard_here = self.side_pane.strip_focus.is_focused(window);
        let mut bar = div()
            .id("side-pane-tabs-bar")
            .role(gpui_kit::Role::TabList)
            .w_full()
            .flex()
            .items_center()
            .gap_1()
            .pl_2()
            .overflow_x_scroll()
            .track_scroll(&self.side_pane.strip_scroll);
        for tab in self.side_pane.tabs.iter().copied() {
            let label = tab.label();
            let active = self.side_pane.active == Some(tab);
            let highlighted = self.side_pane.highlighted == Some(tab);
            bar = bar.child(
                div()
                    .id(format!("side-pane-tab-{}", tab.as_str()))
                    .test_support()
                    .role(gpui_kit::Role::Tab)
                    .aria_label(label.clone())
                    .aria_selected(active)
                    .when(highlighted, |tab| tab.aria_active_descendant())
                    .flex_shrink_0()
                    .h(gpui_kit::rems(1.75))
                    .px_1()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .rounded(cx.theme().radius)
                    .text_sm()
                    .cursor_pointer()
                    .map(|chip| {
                        if active {
                            chip.bg(colors.tab_active).text_color(colors.tab_active_foreground)
                        } else {
                            chip.text_color(colors.tab_foreground).hover(|chip| chip.bg(colors.secondary))
                        }
                    })
                    // Constant width, so moving the highlight never reflows the strip.
                    .child(
                        div()
                            .w(px(2.))
                            .h(gpui_kit::rems(1.))
                            .rounded_full()
                            .when(highlighted && keyboard_here, |rail| rail.bg(colors.tab_active_foreground)),
                    )
                    .child(Icon::new(tab.icon()).small())
                    .child(label.clone())
                    .child(
                        desktop_ghost_button(format!("side-pane-close-{}", tab.as_str()))
                            .icon(IconName::X)
                            .xsmall()
                            .accessibility_label(rust_i18n::t!("app.side_pane.close_tab", tab = label).to_string())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                // Nested in the tab: a bubbling click would reopen it.
                                cx.stop_propagation();
                                view.close_side_pane_tab(tab, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| view.open_side_pane_tab(tab, window, cx))),
            );
        }
        div()
            .id("side-pane-tabs")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.side_pane.tabs_label").to_string())
            .aria_description(rust_i18n::t!("app.side_pane.tabs_hint").to_string())
            .track_focus(&self.side_pane.strip_focus)
            // Shares the thread strip's bindings, including the vim layer.
            .key_context(key_context::THREAD_TABS)
            .on_action(cx.listener(|view, _: &PreviousThreadTab, _, cx| {
                view.side_pane.move_highlight(false);
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &NextThreadTab, _, cx| {
                view.side_pane.move_highlight(true);
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &FirstThreadTab, _, cx| {
                view.side_pane.move_highlight_edge(true);
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &LastThreadTab, _, cx| {
                view.side_pane.move_highlight_edge(false);
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &OpenSelectedThreadTab, window, cx| {
                if let Some(tab) = view.side_pane.highlighted {
                    view.open_side_pane_tab(tab, window, cx);
                }
            }))
            .w_full()
            .child(bar)
            .into_any_element()
    }
}
