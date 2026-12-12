//! Root layout: navigation sidebar, conversation workspace, inspector, and overlays.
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

    /// Use one horizontal inset and width cap for the composer and its empty state.
    pub(super) fn conversation_content_column(&self, content: Div) -> Div {
        div()
            .w_full()
            .flex()
            .justify_center()
            .px_3()
            .child(content.w_full().min_w_0().max_w(px(self.content_width())))
    }

    /// Pixel width of the conversation column, mirroring the flex footprint
    /// this module lays out below. A control that a Kit `Popover` wraps cannot
    /// rely on percentage `max_w` (the popup container has no definite width),
    /// so the welcome chip uses this value as an explicit cap.
    pub(super) fn conversation_column_width(&self, window: &Window) -> f32 {
        // All Kit spacing here is rem-based; fixed pixels would drift with
        // the user's text-size setting.
        let rem = window.rem_size().as_f32();
        let workspace_padding = 2. * rem; // workspace-surface `p_4`
        let pane_padding = if self.pane_layout.zen_mode { 0. } else { 1.5 * rem }; // pane-root `p_3` (Zen uses `p_0`)
        let content_padding = 1.5 * rem; // centering wrapper `px_3`
        let gap = 0.75 * rem; // root row `gap_3` and terminal dock's content-side `px_3`

        let navigation_visible = self.preferences.navigation_visible() && !self.pane_layout.zen_mode;
        let navigation_footprint = if !navigation_visible {
            0.
        } else if (self.pane_layout.sidebar_open || self.pane_layout.navigation_peek) && !compact_viewport(window) {
            self.pane_layout.sidebar_width + NAVIGATION_RAIL_WIDTH + SIDEBAR_RESIZE_SLOP
        } else {
            NAVIGATION_RAIL_WIDTH
        };
        let inspector_visible = self.inspector.inspector_open
            && self.workspace.is_some()
            && (!self.pane_layout.zen_mode || self.pane_layout.zen_inspector_revealed);
        let inspector_footprint = if inspector_visible {
            self.pane_layout.inspector_width + gap
        } else {
            0.
        };
        let terminal_position = self.preferences.terminal_position();
        let side_terminal = self.terminal_panel.terminal_visible
            && matches!(terminal_position, preferences::TerminalPosition::Left | preferences::TerminalPosition::Right);
        let terminal_footprint = if side_terminal {
            self.preferences.terminal_panel_width() + if self.pane_layout.zen_mode { 0. } else { gap }
        } else {
            0.
        };
        let pane = window.viewport_size().width
            - px(navigation_footprint)
            - px(inspector_footprint)
            - px(terminal_footprint)
            - px(workspace_padding)
            - px(pane_padding);
        (pane - px(content_padding)).min(px(self.content_width())).as_f32()
    }

    fn render_workspace_route(
        &mut self,
        window: &mut Window,
        route_changed: bool,
        inspector_visible: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        // One identity row: several tabs get the switch strip, while zero or one
        // tab gets the compact header for a thread with content or a selection
        // (a lone tab would only repeat the window title). The header carries
        // the conversation-column new-thread action the hidden strip would
        // otherwise take with it. Threads with neither stay on the welcome or
        // pending states, which own their own calls to action.
        let multi_tab = self.session_list.open_tabs.len() > 1;
        let conversation = div()
            .id("conversation-column")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when(multi_tab && !self.pane_layout.zen_mode, |column| column.child(self.render_thread_tabs(cx)))
            .when(
                !multi_tab
                    && (!self.transcript.is_empty() || self.selected_session_id.is_some())
                    && !self.pane_layout.zen_mode
                    && !self.pending_blank_transition(),
                |column| column.child(self.render_thread_header(cx.theme())),
            )
            .when(self.release_notes_banner_visible(), |column| column.child(self.render_release_notes_banner(cx)))
            .when(self.should_show_trust_banner(), |column| column.child(self.render_trust_banner(cx)))
            .when(self.should_render_forced_trust_panel(), |column| column.child(self.render_trust_wizard(cx)))
            .when(self.pending_navigation.is_some() && !self.pending_blank_transition(), |column| {
                column.child(self.render_navigation_loading(cx))
            })
            .child(self.render_transcript(route_changed, window, cx))
            .child(self.render_composer(window, cx));
        let workspace = workspace_surface("workspace-surface", colors.background)
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(rust_i18n::t!("app.navigation.conversation_workspace").to_string())
            .relative()
            .flex_1()
            .rounded_xl()
            // Zen is the distraction-free surface: the card runs edge to edge,
            // so square corners meet the title bar and window sides flush.
            .when(self.pane_layout.zen_mode, |card| card.rounded_none())
            .child(conversation);
        // The inspector is a separated card beside the workspace surface,
        // not nested in it: the row gap matches the pane padding so the
        // two cards float on the chrome with one even rhythm.
        let inspector = inspector_visible.then(|| {
            div()
                .relative()
                .h_full()
                .flex_shrink_0()
                .child(self.render_inspector(window, cx))
                .child(self.render_resize_handle(ResizeEdge::Inspector, cx))
        });
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .gap_3()
            .child(workspace)
            .children(inspector)
            .into_any_element()
    }

    /// Chrome dock framing the terminal card. The relative wrapper anchors
    /// the absolute drag handle (kit `inside()` edges hug the wrapper, like
    /// the sidebar/inspector docks), and the pads float the card on the
    /// chrome with the workspace rhythm: the bottom dock leaves its top pad
    /// to the pane-root, side docks leave the content-side pad to it, so the
    /// card keeps 12px chrome on every side. Zen drops the pads for a flush
    /// band. Only one dock mounts at a time, so the shared id stays unique.
    fn render_terminal_dock(
        &mut self,
        position: preferences::TerminalPosition,
        navigation_visible: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = cx.theme().colors;
        let zen = self.pane_layout.zen_mode;
        let dock = div()
            .id("terminal-dock")
            .test_support()
            .relative()
            .when(!self.effective_translucent_sidebar() || !navigation_visible, |dock| {
                dock.bg(chrome_background(&colors))
            });
        match position {
            preferences::TerminalPosition::Bottom => dock
                .px_3()
                .pb_3()
                .flex_shrink_0()
                // Handle last in every arm: the absolute edge paints and
                // hit-tests above the opaque panel, like the other docks.
                .child(self.render_terminal_panel(cx))
                .child(self.render_resize_handle(ResizeEdge::Terminal, cx)),
            preferences::TerminalPosition::Left => dock
                .pl_3()
                .py_3()
                .h_full()
                .flex_shrink_0()
                .child(self.render_terminal_panel(cx))
                .child(self.render_resize_handle(ResizeEdge::TerminalLeft, cx)),
            preferences::TerminalPosition::Right => dock
                .pr_3()
                .py_3()
                .h_full()
                .flex_shrink_0()
                .child(self.render_terminal_panel(cx))
                .child(self.render_resize_handle(ResizeEdge::TerminalRight, cx)),
        }
        .when(zen, |dock| dock.p_0())
        // The dock mounts through ToggleTerminal (and remounts when the
        // position preference moves it between slots), so a stable id
        // replays the fade exactly on those appearances.
        .navigation_fade("terminal-dock-fade", true, false, cx.theme())
    }
}

impl Render for DesktopView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The native title is window state, not render work: on macOS
        // `set_title` rebuilds the Window-menu entry and relocates the traffic
        // lights, so calling it on every redraw is continuous native work even
        // when the title has not changed. Keyed state is window-scoped and
        // keeps the cache out of the already-large DesktopView struct.
        let layout = self.prepare_root_layout(window, cx);

        let colors = cx.theme().colors;
        let content = self.render_pane_root(layout.center, layout.navigation_visible, colors, window);
        let main = self.render_main_column(content, layout.navigation_visible, window, cx);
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
