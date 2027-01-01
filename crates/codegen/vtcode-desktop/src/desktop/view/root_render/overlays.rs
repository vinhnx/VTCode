//! Root overlays: navigation sidebar assembly and the stacked
//! preview, palette, dialog, about, and drop layers above the body.

use super::*;

impl DesktopView {
    pub(super) fn render_root_overlays(
        &mut self,
        mut body: Div,
        main: Div,
        navigation_visible: bool,
        navigation_on_right: bool,
        narrow_panel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if navigation_visible {
            let sidebar_width = self.effective_sidebar_width(window);
            let resizable = self.pane_layout.sidebar_open && !narrow_panel;
            self.pane_layout.sidebar_docked_width = resizable.then_some(sidebar_width);
            let peeking = self.pane_layout.peek_visible(narrow_panel);
            let navigation = self.render_navigation(narrow_panel, sidebar_width, cx);
            let sidebar = div().relative().h_full().flex_shrink_0();
            // An uncolored 1px lane facing the main column. The content frame
            // draws its line there, starting below the title bar.
            let sidebar = if navigation_on_right {
                sidebar.border_l_1()
            } else {
                sidebar.border_r_1()
            };
            // A preview blocks what it covers. The blocker is a sibling behind the
            // navigation, whose own hover state must keep working. On the left it
            // starts below the title bar, whose buttons stay in reach.
            let sidebar = sidebar.when(peeking, |sidebar| {
                let top = if navigation_on_right { 0. } else { TOOLBAR_HEIGHT };
                sidebar.child(div().absolute().top(px(top)).bottom_0().left_0().right_0().occlude())
            });
            let sidebar = if navigation_on_right {
                sidebar
                    .when(resizable, |sidebar| sidebar.child(self.render_resize_handle(ResizeEdge::Sidebar, cx)))
                    .child(navigation)
            } else {
                sidebar
                    .child(navigation)
                    .when(resizable, |sidebar| sidebar.child(self.render_resize_handle(ResizeEdge::Sidebar, cx)))
            };
            if peeking {
                // The preview floats above the conversation while the rail's
                // lane stays reserved, so hovering never reflows the text.
                let rail_lane = div().h_full().flex_shrink_0().w(px(NAVIGATION_LANE_WIDTH));
                let floating = sidebar.absolute().top_0().bottom_0();
                body = if navigation_on_right {
                    body.child(main).child(rail_lane).child(floating.right_0())
                } else {
                    body.child(rail_lane).child(main).child(floating.left_0())
                };
            } else if navigation_on_right {
                body = body.child(main).child(sidebar);
            } else {
                body = body.child(sidebar).child(main);
            }
        } else {
            body = body.child(main);
        }
        if self.current_route() == Route::Settings && self.config_page.config_editor.is_some() {
            body = body.child(self.render_cli_config_editor(cx));
        }
        if self.about_panel.license_viewer.is_some() {
            body = body.child(self.render_license_viewer(cx));
        }
        // The changelog viewer paints above the license viewer (opening it
        // discards that layer) and below the palette popovers.
        if self.about_panel.changelog_open {
            body = body.child(self.render_changelog_viewer(cx));
        }
        if !(self.current_route() == Route::Settings && self.palette_panel.palette_kind == PaletteKind::SettingsSearch)
            && !self.palette_panel.palette_kind.is_composer_popup()
            && let Some(state) = self.palette_panel.palette.clone()
        {
            body = body.child(self.render_command_palette(state, window, cx));
        }
        if self.confirm_dialogs.full_access_confirm.is_some() {
            body = body.child(self.render_full_access_confirm(cx));
        }
        if self.trust_panel.workspace_trust_confirm.is_some() {
            body = body.child(self.render_trust_consent(cx));
        }
        if self.confirm_dialogs.running_confirm.is_some() {
            body = body.child(self.render_running_confirm(cx));
        }
        if self.confirm_dialogs.quit_confirm.is_some() {
            body = body.child(self.render_quit_confirm(cx));
        }
        if self.confirm_dialogs.custom_section_dialog.is_some() {
            body = body.child(self.render_custom_section_dialog(cx));
        }
        if self.confirm_dialogs.skills_consent_open {
            body = body.child(self.render_skills_consent(cx));
        }
        if self.tag_panel.tag_manager_open {
            body = body.child(self.render_tag_manager(cx));
        }
        // About is the topmost modal: it opens from the application menu over
        // any route, so it paints last and Escape dismisses it first.
        if self.about_panel.about_open {
            body = body.child(self.render_about(cx));
        }
        // Drop affordance mounts above content but beneath the modals, and
        // only where a drop can actually attach.
        if self.workspace.is_some() {
            body = body.child(render_drop_overlay(cx));
        }
        body.into_any_element()
    }
}
