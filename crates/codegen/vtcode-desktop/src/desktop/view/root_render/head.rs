//! Root-layout preparation: native title application, visibility flags,
//! picker-popover retirement, route motion, and center-route selection.

use super::*;

pub(super) struct RootLayout {
    pub center: AnyElement,
    pub navigation_visible: bool,
    pub navigation_on_right: bool,
    pub narrow_panel: bool,
}

impl DesktopView {
    pub(super) fn prepare_root_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) -> RootLayout {
        let applied_title = window.use_keyed_state("native-window-title", cx, |_, _| RefCell::new(None::<String>));
        let title = self.window_title();
        if title_needs_update(applied_title.read(cx), title) {
            window.set_window_title(title);
        }
        let navigation_visible = self.preferences.navigation_visible() && !self.pane_layout.zen_hides_sidebar();
        let navigation_on_right = self.preferences.navigation_on_right();
        // Compact layout: a narrow viewport yields the sidebar to its rail
        // on every route so the main column (and its title bar) stays
        // usable. The preference is untouched, so the sidebar returns when
        // the panel closes or the window widens.
        let narrow_panel = compact_viewport(window);
        if !narrow_panel && self.pane_layout.sidebar_open {
            // A compact peek becomes a docked sidebar on widen. Retire the
            // transient flag so pin state and the next toggle stay coherent.
            self.pane_layout.navigation_peek = false;
        }
        let route = self.current_route();
        // A trigger can disappear while its popover is open (route change,
        // sidebar collapse, Zen toggle, workspace switch, session load). Kit
        // drops the unmounted popover without announcing the close, so retire
        // the flag here or the picker springs back open when the trigger
        // mounts again. The conditions are deliberately coarse: they only
        // clear on definite unmount, never on a transient render state.
        if let Some(surface) = self.workspace_selection.workspace_picker_popover {
            let mounted = match surface {
                // The sidebar mounts beside every route, so the picker must
                // work there too; only a hidden sidebar retires its flag.
                WorkspacePickerSurface::Sidebar | WorkspacePickerSurface::SidebarProjects => {
                    navigation_visible
                        && ((self.pane_layout.sidebar_open && !narrow_panel) || self.pane_layout.navigation_peek)
                        && (surface == WorkspacePickerSurface::Sidebar
                            || self.sidebar_projects().len() > MAX_INLINE_PROJECT_ROWS)
                }
                WorkspacePickerSurface::Welcome => route == Route::Workspace && self.welcome_workspace_chip_visible(),
                WorkspacePickerSurface::Composer => {
                    route == Route::Workspace
                        && self.pane_layout.zen_mode
                        && self.workspace.is_none()
                        && !self.workspace_selection.workspace_selection_pending
                }
            };
            if !mounted {
                self.workspace_selection.workspace_picker_popover = None;
            }
        }
        let route_changed =
            self.routes
                .route_motion
                .update(route, route == Route::Workspace, false, cx.background_executor().now());
        if route_changed && route == Route::Settings {
            self.settings_page.settings_motion = NavigationMotion::default();
        }
        // Route panels embed in the content slot beneath the persistent
        // toolbar: chrome stays mounted and the panel inherits the pane
        // rhythm instead of taking over the window.
        let center: AnyElement = match route {
            Route::Workspace => self.render_workspace_route(window, route_changed, cx),
            Route::Settings => self.render_settings_page(window, cx),
            Route::Browser => self.render_thread_browser(window, cx),
        };
        let center = if route == Route::Workspace {
            center
        } else {
            self.routes
                .route_motion
                .fade(div().flex_1().min_w_0().min_h_0().h_full().flex().child(center), false, window, cx)
                .into_any_element()
        };
        RootLayout {
            center,
            navigation_visible,
            navigation_on_right,
            narrow_panel,
        }
    }
}
