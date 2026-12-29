//! Root layout: navigation sidebar, conversation workspace, and overlays.
use std::cell::RefCell;

use super::sidebar_organization_ui::SidebarChange;
use super::*;
use gpui_kit::Div;

mod body;
mod head;
mod main_column;
mod overlays;
mod pane;

/// Record `title` as applied to the native window and report whether a call is
/// needed. Keeping the guard in one place means a frame rendered for any other
/// reason (a backend event, a fade, a resize) cannot re-issue the native call.
fn title_needs_update(applied: &RefCell<Option<String>>, title: &str) -> bool {
    let unchanged = applied.borrow().as_deref() == Some(title);
    if unchanged {
        return false;
    }
    *applied.borrow_mut() = Some(title.to_owned());
    true
}

impl DesktopView {
    /// Display title for a session id: the stored title when present and
    /// non-blank. Shared by the native window title and thread rows.
    pub(super) fn session_title(&self, session_id: &str) -> Option<&str> {
        self.session_list
            .sessions
            .iter()
            .find(|session| session.session_id.as_str() == session_id)
            .and_then(|session| session.title.as_deref())
            .filter(|title| !title.trim().is_empty())
    }

    /// Native window title: the selected thread title, or the app name when
    /// no thread is selected or its title is blank.
    pub(super) fn window_title(&self) -> &str {
        self.selected_session_id
            .as_deref()
            .and_then(|id| self.session_title(id))
            .unwrap_or(app::NAME)
    }

    /// Several open tabs get the switch strip above the conversation.
    pub(super) fn thread_tabs_visible(&self) -> bool {
        self.session_list.open_tabs.len() > 1 && !self.pane_layout.zen_mode
    }

    /// Whether the title bar names the thread. The strip already does while it
    /// is visible, and a thread with neither content nor a selection stays on
    /// the welcome or pending states, which own their own calls to action.
    pub(super) fn thread_header_visible(&self) -> bool {
        self.current_route() == Route::Workspace
            && !self.thread_tabs_visible()
            && !self.pane_layout.zen_mode
            && (!self.transcript.is_empty() || self.selected_session_id.is_some())
            && !self.pending_blank_transition()
    }

    /// Use one horizontal inset and width cap for the composer and its empty state.
    pub(super) fn conversation_content_column(&self, content: Div) -> Div {
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(themes::layout::conversation::GUTTER)
            .child(content.w_full().min_w_0().max_w(px(self.content_width())))
    }

    /// Pixel width of the conversation column, mirroring the flex footprint
    /// this module lays out below. A control that a Kit `Popover` wraps cannot
    /// rely on percentage `max_w` (the popup container has no definite width),
    /// so the welcome chip uses this value as an explicit cap.
    pub(super) fn conversation_column_width(&self, window: &Window) -> f32 {
        // All Kit spacing here is rem-based; fixed pixels would drift with
        // the user's text-size setting.
        let gutters = themes::layout::conversation::GUTTER.0 * 2. * window.rem_size().as_f32();

        (self.conversation_width(window) - gutters).min(self.content_width())
    }

    /// The saved sidebar width, capped at half the viewport and narrowed so the
    /// conversation keeps its floor. Compact hover previews float over the
    /// conversation and may use 90% of the viewport. The preference is untouched.
    pub(super) fn effective_sidebar_width(&self, window: &Window) -> f32 {
        let viewport = window.viewport_size().width.as_f32();
        let compact = compact_viewport(window);
        let peeking = self.pane_layout.peek_visible(compact);
        let room = viewport - NAVIGATION_LANE_WIDTH - SIDEBAR_RESIZE_SLOP - side_pane_state::CONVERSATION_MIN_WIDTH;
        let docked_cap = viewport * SIDEBAR_MAX_VIEWPORT_SHARE;
        let width = self.pane_layout.sidebar_width.min(room).min(docked_cap).max(MIN_PANE_WIDTH);
        if !peeking {
            return width;
        }
        let available = (viewport - NAVIGATION_LANE_WIDTH - SIDEBAR_RESIZE_SLOP).max(MIN_PANE_WIDTH);
        if compact {
            return (viewport * COMPACT_SIDEBAR_PEEK_VIEWPORT_SHARE)
                .min(available)
                .max(MIN_PANE_WIDTH);
        }
        let adaptive = (viewport * PEEK_SIDEBAR_WIDTH_SHARE).clamp(preferences::DEFAULT_SIDEBAR_WIDTH, MAX_PANE_WIDTH);
        width.max(adaptive).min(docked_cap).min(available)
    }

    /// Whether the rail, and the sidebar when open, takes room beside the content.
    pub(super) fn navigation_lane_visible(&self) -> bool {
        self.preferences.navigation_visible() && !self.pane_layout.zen_hides_sidebar()
    }

    /// Window width left for the main column beside the navigation. A hover
    /// peek floats over the conversation, so it never counts here.
    pub(super) fn main_column_width(&self, window: &Window) -> f32 {
        let navigation_footprint = if !self.navigation_lane_visible() {
            0.
        } else if self.pane_layout.sidebar_open && !compact_viewport(window) {
            self.effective_sidebar_width(window) + NAVIGATION_LANE_WIDTH + SIDEBAR_RESIZE_SLOP
        } else {
            NAVIGATION_LANE_WIDTH
        };
        window.viewport_size().width.as_f32() - navigation_footprint
    }

    /// Width left for the conversation once the side pane has taken its
    /// share.
    pub(super) fn conversation_width(&self, window: &Window) -> f32 {
        let docked = match self.side_pane_placement(window) {
            SidePanePlacement::Beside(width) => width,
            SidePanePlacement::Hidden | SidePanePlacement::Full => 0.,
        };
        self.main_column_width(window) - docked
    }

    /// The forced trust wizard on the same centred column as the banner above
    /// it. It takes only the room that is left, so a waiting request stays in
    /// view.
    fn render_forced_trust_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("workspace-trust-panel")
            .test_support()
            .w_full()
            .min_h_0()
            .flex()
            .justify_center()
            .overflow_hidden()
            .px(themes::layout::conversation::GUTTER)
            .child(
                div()
                    .w_full()
                    .max_w(px(self.content_width()))
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.render_trust_wizard(true, cx)),
            )
            .into_any_element()
    }

    fn render_workspace_route(
        &mut self,
        window: &mut Window,
        route_changed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let conversation = div()
            .id("conversation-column")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when(self.thread_tabs_visible(), |column| column.child(self.render_thread_tabs(cx)))
            .when(self.release_notes_banner_visible(), |column| column.child(self.render_release_notes_banner(cx)))
            .when(self.should_show_trust_banner(), |column| column.child(self.render_trust_banner(cx)))
            .when(self.should_render_forced_trust_panel(), |column| column.child(self.render_forced_trust_panel(cx)))
            .when(self.pending_navigation.is_some() && !self.pending_blank_transition(), |column| {
                column.child(self.render_navigation_loading(cx))
            })
            .child(self.render_transcript(route_changed, window, cx))
            .child(self.render_composer_mark(cx))
            .child(self.render_composer(window, cx));
        // The conversation, the chrome, and the side pane share one fill. Only
        // the content frame's hairline runs between them.
        let surface = div()
            .id("workspace-surface")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.navigation.conversation_workspace").to_string())
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .pb(themes::layout::conversation::BOTTOM_INSET)
            .bg(colors.background)
            .child(conversation);
        self.round_content_corner(surface, cx).into_any_element()
    }
}

impl Render for DesktopView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The native title is window state, not render work: on macOS
        // `set_title` rebuilds the Window-menu entry and relocates the traffic
        // lights, so calling it on every redraw is continuous native work even
        // when the title has not changed. Keyed state is window-scoped and
        // keeps the cache out of the already-large DesktopView struct.
        self.settle_auto_opened_tab(window, cx);
        let layout = self.prepare_root_layout(window, cx);
        let _ended = self.end_stale_web_control();

        let colors = cx.theme().colors;
        let content = self.render_pane_root(layout.center);
        let main = self.render_main_column(content, window, cx);
        let body = self.root_body(window, cx, layout.navigation_visible, colors);
        self.render_root_overlays(
            body,
            main,
            layout.navigation_visible,
            layout.navigation_on_right,
            layout.narrow_panel,
            window,
            cx,
        )
    }
}

/// Full-window drop affordance: fully transparent while idle, and while
/// external files hover the window the kit's `drag_over` refinement lifts it
/// to a scrim with an accent ring and a labeled pill, so the target is
/// explicit. Pure style — no state or listeners — and transparent hitboxes do
/// not block the body drop listener or button hover beneath it.
fn render_drop_overlay(cx: &Context<DesktopView>) -> AnyElement {
    let colors = cx.theme().colors;
    let scrim = colors.background.opacity(0.45);
    div()
        .id("drop-overlay")
        .test_support()
        .absolute()
        .inset_0()
        .opacity(0.)
        .drag_over::<ExternalPaths>(move |style, _, _, _| style.opacity(1.).bg(scrim))
        .flex()
        .items_center()
        .justify_center()
        .child(div().absolute().inset_2().rounded_lg().border_2().border_color(colors.primary))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .bg(colors.popover)
                .border_1()
                .border_color(themes::soft_edge_color(&colors))
                .shadow_md()
                .px_4()
                .py_2()
                .child(Icon::new(IconName::FileUp).small().text_color(colors.primary))
                .child(
                    div()
                        .text_sm()
                        .text_color(colors.foreground)
                        .child(rust_i18n::t!("app.files.drop_to_attach").to_string()),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_title_is_applied_once_until_it_changes() {
        let applied = RefCell::new(None::<String>);
        assert!(title_needs_update(&applied, "VT Code"), "first render applies the title");
        assert!(!title_needs_update(&applied, "VT Code"), "an unchanged title is a native no-op");
        assert!(title_needs_update(&applied, "Fix the login timeout"), "selecting a thread changes the title");
        assert!(!title_needs_update(&applied, "Fix the login timeout"));
        assert!(title_needs_update(&applied, "VT Code"), "returning to the app name is a change too");
        assert!(!title_needs_update(&applied, "VT Code"), "subsequent frames stay silent");
    }
}
