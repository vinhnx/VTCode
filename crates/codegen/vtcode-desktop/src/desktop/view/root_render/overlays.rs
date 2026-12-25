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
            let peeking = self.pane_layout.peeking() && !narrow_panel;
            let navigation = self.render_navigation(narrow_panel, sidebar_width, cx);
            let sidebar = div().relative().h_full().flex_shrink_0();
            // Thin container divider on the edge facing the main column.
            // The resize handle paints its pill over this line while active,
            // so the divider and the handle never fight visually.
            // Hairline tone, not the soft border blend: on the near-black
            // canvas the translucent border reads as black-on-black.
            let edge_color = themes::hairline(cx.theme().colors.background, cx.theme().colors.foreground);
            let sidebar = if navigation_on_right {
                sidebar.border_l_1().border_color(edge_color)
            } else {
                sidebar.border_r_1().border_color(edge_color)
            };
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
                // +1 for the container divider on the docked lane's edge, so
                // the peeking layout reserves exactly the docked width.
                let rail_lane = div().h_full().flex_shrink_0().w(px(NAVIGATION_RAIL_WIDTH + 1.));
                let floating = sidebar.absolute().top_0().bottom_0().occlude();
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
