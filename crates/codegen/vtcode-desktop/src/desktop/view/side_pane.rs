//! Side pane host: secondary work docked beside a conversation that stays
//! mounted. This module owns placement, the tab strip, and focus; each tab's
//! content lives in its own submodule or feature module.
//!
//! The pane is not modal. Escape keeps its conversation meaning, and hiding
//! the pane returns focus to the composer.

use super::output_viewer::OutputViewer;
use super::side_pane_state::CloseTabs;
use super::*;
use gpui_kit::component::menu::PopupMenuItem;

mod activity;
mod changes;
mod files;
mod goal;
mod launcher;
mod overview;
mod plan;
mod subagent;
mod tab_strip;
mod tasks;
mod terminal;
mod web;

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

    /// Whether the user sees the pane right now.
    fn side_pane_shown(&self) -> bool {
        self.current_route() == Route::Workspace && self.side_pane.visible(self.pane_layout.zen_mode)
    }

    /// Whether `tab` is what the user sees in the pane right now.
    pub(super) fn side_pane_shows(&self, tab: &SidePaneTab) -> bool {
        self.side_pane_shown() && self.side_pane.active.as_ref() == Some(tab)
    }

    pub(super) fn toggle_side_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open() {
            return;
        }
        // Placement, not `open`: a pane without room to dock can be open but hidden.
        if self.side_pane_placement(window) != SidePanePlacement::Hidden {
            self.side_pane.hide();
            self.focus_composer(window, cx);
        } else {
            self.reveal_side_pane(window, cx);
            if self.empty_session_has_no_changes() && self.side_pane.active.is_none() {
                self.side_pane.show_launcher();
            }
            // The launcher may not cover the conversation, so without room for it
            // the toggle opens the first destination instead of nothing.
            if self.side_pane_placement(window) == SidePanePlacement::Hidden {
                self.side_pane.select(SidePaneTab::Overview);
            }
            self.focus_side_pane(window, cx);
        }
        self.save_preferences();
        cx.notify();
    }

    /// Whether the active session has no conversation or edits to show.
    fn empty_session_has_no_changes(&self) -> bool {
        self.empty_conversation()
            && !self.transcript.has_recorded_edits()
            && self
                .review_screen
                .workspace_review
                .as_ref()
                .and_then(|review| review.snapshot.as_ref())
                .is_none_or(|snapshot| snapshot.files.is_empty())
    }

    /// Open the pane for an empty session without taking focus or overriding
    /// Zen visibility. An already selected utility stays selected; otherwise
    /// the welcome destinations are the default.
    pub(super) fn open_side_pane_for_empty_session(&mut self, cx: &mut Context<Self>) {
        if !self.empty_session_has_no_changes() {
            return;
        }
        self.side_pane.open_automatically();
        if self.side_pane.active.is_none() {
            self.side_pane.show_launcher();
        }
        self.save_preferences();
        cx.notify();
    }

    /// Open the pane for an empty thread, or close one that only an empty view
    /// opened when the loaded thread has messages.
    pub(super) fn settle_side_pane_for_loaded_session(&mut self, cx: &mut Context<Self>) {
        if self.empty_session_has_no_changes() {
            self.open_side_pane_for_empty_session(cx);
        } else if self.side_pane.auto_opened {
            self.side_pane.hide();
            cx.notify();
        }
    }

    /// Settle a tab that opened by itself where it has no room to dock: close it,
    /// so nothing reports a hidden tab as shown, unless someone works in it.
    pub(super) fn settle_auto_opened_tab(&mut self, window: &Window, cx: &App) {
        if !self.side_pane.auto_opened
            || self.side_pane.active.is_none()
            || !self.side_pane.visible(self.pane_layout.zen_mode)
            || self.workspace_pane_placement(window) != SidePanePlacement::Hidden
        {
            return;
        }
        if self.side_pane_contains_focus(window, cx) {
            self.side_pane.auto_opened = false;
        } else {
            self.side_pane.hide();
        }
    }

    /// Open `tab`, or bring it forward when it is already open.
    pub(super) fn open_side_pane_tab(&mut self, tab: SidePaneTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open() {
            return;
        }
        self.reveal_side_pane(window, cx);
        if tab == SidePaneTab::Changes {
            self.ensure_workspace_review(window, cx);
        }
        self.side_pane.select(tab);
        self.follow_active_file(cx);
        self.focus_side_pane(window, cx);
        self.save_preferences();
        cx.notify();
    }

    pub(super) fn close_side_pane_tab(&mut self, tab: &SidePaneTab, window: &mut Window, cx: &mut Context<Self>) {
        self.close_side_pane_tabs(tab, CloseTabs::This, window, cx);
    }

    /// Take `tab` out of the strip and drop what it held.
    fn release_side_pane_tab(&mut self, tab: &SidePaneTab) {
        if !self.side_pane.close(tab) {
            return;
        }
        match tab {
            SidePaneTab::Activity => {
                self.output_viewer = None;
                self.activity.agent = None;
            }
            SidePaneTab::Changes => self.review_screen.clear(),
            SidePaneTab::Files => {
                let _discarded = self.files_pane.rename.take_if(|rename| !rename.pending);
            }
            SidePaneTab::File(path) => {
                let _content = self.files_pane.open_files.remove(path);
                let _preview = self.files_pane.preview.take_if(|preview| preview == path);
            }
            SidePaneTab::Terminal => self.terminal_pane.close(),
            SidePaneTab::Browser => {
                self.take_web_page_back();
                self.web_pane.close();
            }
            SidePaneTab::Plan => self.plan_pane.picked = None,
            SidePaneTab::Overview | SidePaneTab::Goal | SidePaneTab::Tasks => {}
        }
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
        match &self.side_pane.active {
            Some(SidePaneTab::Terminal) if self.terminal_pane.tab.is_some() => &self.terminal_pane.focus,
            Some(SidePaneTab::Browser) => return self.focus_web_pane(window, cx),
            Some(SidePaneTab::Files | SidePaneTab::File(_)) => return self.focus_files_pane(window, cx),
            Some(SidePaneTab::Changes) => &self.review_screen.review_focus,
            Some(SidePaneTab::Activity) => self
                .output_viewer
                .as_ref()
                .map(OutputViewer::focus)
                .or_else(|| self.activity.agent.as_ref().map(|agent| &agent.focus))
                .unwrap_or(&self.side_pane.content_focus),
            Some(
                SidePaneTab::Overview
                | SidePaneTab::Plan
                | SidePaneTab::Goal
                | SidePaneTab::Tasks
                | SidePaneTab::Terminal,
            )
            | None => &self.side_pane.content_focus,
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
            &self.web_pane.address.focus_handle(cx),
        ]
        .into_iter()
        .chain(self.web_pane.page_focus(cx).as_ref())
        .chain(self.output_viewer.as_ref().map(OutputViewer::focus))
        .chain(self.activity.agent.as_ref().map(|agent| &agent.focus))
        .any(|focus| focus.contains_focused(window, cx))
    }

    /// Show the conversation again when the pane covers it: a maximized pane
    /// goes back to its docked size, and one with no room to dock hides. Also
    /// from a page over the workspace, for what is there when it closes. A
    /// compact navigation peek covers most of the window, so it closes too.
    pub(super) fn uncover_conversation(&mut self, window: &Window, cx: &mut Context<Self>) {
        if compact_viewport(window) && std::mem::take(&mut self.pane_layout.navigation_peek) {
            cx.notify();
        }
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
        if self.side_pane.active.is_none() {
            self.side_pane.maximized = false;
            return;
        }
        self.side_pane.maximized = !self.side_pane.maximized;
        if self.side_pane.maximized && !self.side_pane_contains_focus(window, cx) {
            self.focus_side_pane(window, cx);
        }
        cx.notify();
    }

    /// Title-bar and Zen toggle. The accessible name says what a press does.
    pub(super) fn render_side_pane_toggle(&self, window: &Window) -> Button {
        let shown = self.side_pane_placement(window) != SidePanePlacement::Hidden;
        let label = rust_i18n::t!("app.side_pane.toggle_label").to_string();
        desktop_ghost_button("side-pane-toggle")
            .icon(IconName::PanelRight)
            .small()
            .toggled(shown)
            .accessibility_label(label.clone())
            .tooltip_with_action(label, &ToggleSidePane, Some(key_context::DESKTOP))
            .dispatches_desktop_action(ToggleSidePane, self.focus_handle.clone())
    }

    /// The docked pane with its resize handle, sized by [`Self::side_pane_placement`].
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
            // An uncolored 1px lane facing the conversation. Its line starts below
            // the header, where the content frame's top line meets it, and the
            // resize handle paints its pill over it while active.
            .border_l_1()
            .child(self.render_side_pane(window, cx))
            .child(
                div()
                    .id("side-pane-edge")
                    .test_support()
                    .absolute()
                    .left(px(-1.))
                    .top(px(TOOLBAR_HEIGHT))
                    .bottom_0()
                    .w(px(1.))
                    .bg(themes::hairline(cx.theme().colors.background, cx.theme().colors.foreground)),
            )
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
        let content = match self.side_pane.active.clone() {
            None => self.render_side_pane_launcher(cx),
            Some(SidePaneTab::Overview) => self.render_overview_pane(cx),
            Some(SidePaneTab::Plan) => self.render_plan_pane(cx),
            Some(SidePaneTab::Goal) => self.render_goal_pane(cx),
            Some(SidePaneTab::Tasks) => self.render_tasks_pane(cx),
            Some(SidePaneTab::Activity) => self.render_activity_pane(cx),
            Some(SidePaneTab::Changes) => self.render_changes_pane(cx),
            Some(SidePaneTab::Files) => self.render_files_pane(window, cx),
            Some(SidePaneTab::File(path)) => self.render_file_pane(&path, window, cx),
            Some(SidePaneTab::Terminal) => self.render_terminal_pane(window, cx),
            Some(SidePaneTab::Browser) => self.render_web_pane(cx),
        };
        let colors = cx.theme().colors;
        let body = div()
            .id("side-pane-body")
            .test_support()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .children(self.render_covered_interaction(window, cx))
            .child(div().flex_1().min_h_0().w_full().flex().flex_col().child(content));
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
            .child(self.render_side_pane_header(window, cx))
            .child(body)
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
            .when(self.side_pane.active.is_some() && self.side_pane_can_dock(window), |header| {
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
                    let tab = tab.clone();
                    let view = view.clone();
                    menu.item(PopupMenuItem::new(tab.label()).icon(tab.icon()).on_click(move |_, window, cx| {
                        if let Some(view) = view.upgrade() {
                            view.update(cx, |view, cx| view.open_side_pane_tab(tab.clone(), window, cx));
                        }
                    }))
                })
            })
            .anchor(Anchor::TopRight)
            .into_any_element()
    }
}
