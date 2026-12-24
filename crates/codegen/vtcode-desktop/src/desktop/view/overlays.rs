//! Overlay and chrome state: focus, full-window routes, palette, file
//! preview, and Zen view-mode toggles.

use super::*;

/// Full-window route. Exactly one is active at a time; transient overlays
/// (palette, pickers, file preview, config editor, shortcut capture) layer
/// above whichever route is active.
mod route;
pub(super) use route::{Route, RouteHistory};

impl DesktopView {
    pub(super) fn global_loading_active(&self) -> bool {
        vtcode_commons::ui_protocol::LoadingActivity {
            blocked: self.interaction_panel.interaction.is_some(),
            turn: self.running,
            thinking: self.turn_awaiting_content(),
            progress: self.ui_progress_active,
            background: self.background_activity_count > 0,
        }
        .is_active()
    }

    /// Every way back to the composer. A pane covering the conversation gives
    /// way first: an unmounted field cannot hold focus.
    pub(super) fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_route() == Route::Workspace {
            self.uncover_conversation(window, cx);
        }
        self.composer_panel.composer.read(cx).focus_handle(cx).focus(window, cx);
    }

    /// Land after a page or dialog closes: in the composer, or in a side pane
    /// that covers it. Unlike [`Self::focus_composer`], leaving a surface asks
    /// for nothing to be uncovered.
    pub(super) fn focus_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side_pane_placement(window) == SidePanePlacement::Full {
            self.focus_side_pane_content(window, cx);
        } else {
            self.focus_composer(window, cx);
        }
    }

    /// Return focus to the target an overlay captured when it opened. An
    /// overlay with no captured target (or one cleared because the target
    /// unmounts, like the About dialog's buttons) lands in the composer.
    pub(super) fn restore_overlay_focus(
        &mut self,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match return_focus {
            Some(focus) => focus.focus(window, cx),
            None => self.focus_workspace(window, cx),
        }
    }

    pub(super) fn activate_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active_route(window, cx);
        if self.palette_panel.palette.is_some() {
            self.close_palette(window, cx);
        }
        if self.about_panel.license_viewer.is_some() {
            self.discard_license_viewer();
            cx.notify();
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Return to the main workspace landing page from any route, clearing the
    /// transient overlays stacked above it and restoring composer focus. Route
    /// exits go through [`Self::request_panel_dismiss`] so staged settings
    /// edits are never silently dropped, and interior layers unwind one step
    /// at a time just as they do for Back/Escape.
    pub(super) fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.disarm_double_escape();
        if std::mem::take(&mut self.pane_layout.navigation_peek) {
            cx.notify();
        }
        if self.current_route() != Route::Workspace {
            self.request_panel_dismiss(window, cx);
        }
        if self.current_route() == Route::Workspace {
            self.activate_composer(window, cx);
        }
    }

    /// Currently visible route: the entry under the history cursor.
    pub(super) fn current_route(&self) -> Route {
        self.routes.route_history.current()
    }

    /// State cleanup for the top route without navigating: opening a
    /// replacement panel tears down the old top while the history cursor and
    /// focus move to the new panel instead of the composer.
    pub(super) fn teardown_current_route(&mut self) {
        match self.current_route() {
            Route::Settings => self.teardown_settings(),
            // The side pane keeps its tabs, open output included.
            Route::Workspace | Route::Browser => {}
        }
    }

    fn teardown_settings(&mut self) {
        if self.palette_panel.palette_kind == PaletteKind::SettingsSearch && self.palette_panel.palette.is_some() {
            self.clear_palette_state();
            self.palette_panel.palette_return_focus = None;
        }
        self.config_page.config_page_open = false;
        // Capture never survives the page, staged edits or not, so reopening never shows an
        // armed pill without focus.
        self.shortcut_editor.shortcut_capture = None;
        if self.shortcut_editor.shortcuts_editing {
            self.shortcut_editor.shortcut_draft = shortcuts::draft_from(&self.preferences.shortcuts);
            self.shortcut_editor.shortcuts_editing = false;
            self.shortcut_editor.shortcut_message = None;
        }
        // A staged custom theme is page-local too; reopening always starts fresh
        // and folded.
        self.theme_picker.theme_editor.draft = None;
        self.theme_picker.theme_editor.expanded = false;
    }

    /// Focus the entry point of a route: the panel focus for panels,
    /// [`Self::focus_workspace`] for the workspace. The browser lands in its session list so
    /// arrows work immediately; header buttons stay one Shift+Tab away.
    pub(super) fn focus_route(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        match route {
            Route::Settings => {
                self.discover_launch_destinations(window, cx);
                self.focus_settings_selection(window, cx);
            }
            Route::Browser => self.focus_browser_list(window, cx),
            Route::Workspace => self.focus_workspace(window, cx),
        }
    }

    /// Focus the browser's actionable list when it renders. The empty
    /// browser shows no list, so focus keeps the panel instead of a handle
    /// with no element.
    fn focus_browser_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_list.sessions.is_empty() {
            self.session_list.browser_focus.focus(window, cx);
        } else {
            self.session_list.browser_list_focus.focus(window, cx);
        }
    }

    /// Close whichever non-workspace route is active, running its teardown
    /// (state cleanup + focus restore). No-op on the workspace route.
    pub(super) fn close_active_route(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_route() == Route::Workspace {
            return;
        }
        self.teardown_current_route();
        self.routes.route_history.dismiss_to_workspace();
        // See close_browser for why no earlier focus is restored.
        self.focus_workspace(window, cx);
        cx.notify();
    }

    /// Staged page state a pointer dismissal must confirm before dropping:
    /// unsaved shortcut edits or an open custom-theme draft. Interior layers
    /// (config editor, capture) unwind first instead — see
    /// [`Self::request_panel_dismiss`].
    fn panel_has_unsaved_changes(&self) -> bool {
        self.shortcut_editor.shortcuts_editing || self.custom_theme_editor_open()
    }

    /// One dismiss step for pointer gestures (dismiss buttons, gutter press,
    /// session rows): unwind one interior layer when one is open, else close
    /// the route — prompting first when staged state would be lost. A config
    /// write in flight pins everything, like [`Self::go_route_back`].
    pub(super) fn request_panel_dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let route = self.current_route();
        if route == Route::Workspace {
            return;
        }
        if self.config_page.config_write_pending {
            return;
        }
        if self.config_page.config_editor.is_some() {
            self.request_config_editor_dismiss(window, cx);
            return;
        }
        if self.shortcut_editor.shortcut_capture.is_some() {
            self.cancel_shortcut_capture(window, cx);
            return;
        }
        if !self.panel_has_unsaved_changes() {
            self.close_active_route(window, cx);
            return;
        }
        // The prompt copy names settings edits: only Settings stages page
        // state today, so any other route reaching this is a future dirt
        // source that needs its own copy.
        self.prompt_discard_changes(DiscardIntent::CloseRoute(route), window, cx);
    }

    /// Native warning prompt guarding staged state, mirroring the delete
    /// confirms. Headless-untestable like them, so the post-confirm step
    /// lives in [`Self::discard_after_confirm`], which tests drive directly.
    pub(super) fn prompt_discard_changes(
        &mut self,
        intent: DiscardIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, detail) = discard_prompt_text(&intent);
        let discard = rust_i18n::t!("app.navigation.discard").to_string();
        let cancel = rust_i18n::t!(i18n::CONFIGURATION_CANCEL).to_string();
        prompt_confirm::spawn_destructive_confirm(
            title,
            detail,
            discard,
            cancel,
            window,
            cx,
            move |view, window, cx| {
                view.discard_after_confirm(intent, window, cx);
            },
        );
    }

    /// Run a confirmed discard. Verifies the context is unchanged first —
    /// the prompt answer arrives async, so the surface may have moved on.
    pub(super) fn discard_after_confirm(&mut self, intent: DiscardIntent, window: &mut Window, cx: &mut Context<Self>) {
        match intent {
            DiscardIntent::CloseRoute(route) if self.current_route() == route => {
                self.close_active_route(window, cx);
            }
            DiscardIntent::CloseConfigEditor(path) => {
                self.discard_config_editor_after_confirm(&path, window, cx);
            }
            _ => {}
        }
    }

    /// Persist the native zoomed state when it changes. Fullscreen is not
    /// maximized: skipping it keeps leaving fullscreen from clobbering the
    /// saved launch state.
    pub(super) fn persist_window_maximized(&mut self, window: &Window) {
        if window.is_fullscreen() {
            return;
        }
        let maximized = window.is_maximized();
        if maximized != self.preferences.window_maximized() {
            self.preferences.set_window_maximized(maximized);
            self.preferences.save();
        }
    }

    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_route() == Route::Settings {
            return;
        }
        self.teardown_current_route();
        if self.palette_panel.palette.is_some() {
            self.close_palette(window, cx);
        }
        // Entries can reach Settings while the viewer is open (settings links, the
        // slash command); the viewer would layer over the page it came from.
        self.discard_license_viewer();
        self.routes.route_history.open(Route::Settings);
        // One native read per open; render and scroll use the cache.
        self.refresh_login_item_status(cx);
        if self.settings_page.settings_tab == settings::SettingsTab::Storage {
            self.maybe_request_storage_summary(cx);
        }
        // The page embeds in the content slot (see root_render), so opening
        // only moves focus; body-level actions stay reachable, unlike the
        // former sheet.
        self.focus_route(Route::Settings, window, cx);
        cx.notify();
    }

    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_route() == Route::Settings {
            self.close_settings(window, cx);
        } else {
            self.open_settings(window, cx);
        }
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_settings_close(window, cx);
    }

    /// Back-button close: an open typed editor closes first (unless a
    /// write is in flight), mirroring `dismiss_overlay` order so a stray
    /// click never discards an edit.
    /// Whether Back has a route-level destination: panel-interior state or
    /// a history entry behind the cursor. The toolbar enables Back when this
    /// or session history can move.
    pub(super) fn route_back_available(&self) -> bool {
        self.current_route() != Route::Workspace
            && (self.config_page.config_editor.is_some()
                || self.shortcut_editor.shortcut_capture.is_some()
                || self.palette_panel.palette.is_some()
                || self.about_panel.license_viewer.is_some()
                || self.config_page.config_page_open
                || self.routes.route_history.can_back())
    }

    /// Back one route step, walking panel-interior layers before the history
    /// cursor: typed editor, shortcut capture, palette, config page to its
    /// parent tab, then the previous history entry. Returns whether anything
    /// moved; a write in flight swallows the press like Escape does.
    pub(super) fn go_route_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.current_route() == Route::Workspace {
            return false;
        }
        if self.about_panel.license_viewer.is_some() {
            self.close_license_viewer(window, cx);
            return true;
        }
        if self.config_page.config_editor.is_some() {
            if self.config_page.config_write_pending {
                return true;
            }
            self.close_cli_config_editor(window, cx);
        } else if self.shortcut_editor.shortcut_capture.is_some() {
            self.cancel_shortcut_capture(window, cx);
        } else if self.custom_theme_editor_open() {
            self.cancel_custom_theme_editor(cx);
        } else if self.palette_panel.palette.is_some() {
            self.close_palette(window, cx);
        } else if self.config_page.config_page_open {
            self.config_page.config_page_open = false;
            let _changed = self.settings_page.settings_motion.update(
                self.settings_page_index(),
                true,
                false,
                cx.background_executor().now(),
            );
            self.focus_route(Route::Settings, window, cx);
            cx.notify();
        } else if self.routes.route_history.can_back() {
            self.teardown_current_route();
            let route = self.routes.route_history.back();
            self.focus_route(route, window, cx);
            cx.notify();
        } else {
            return false;
        }
        true
    }

    /// Forward one history entry, re-showing a backed-out panel. Interior
    /// pages are not history: Forward restores the panel, not its layers.
    /// Returns whether the cursor moved.
    pub(super) fn go_route_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.routes.route_history.can_forward() {
            return false;
        }
        let route = self.routes.route_history.forward();
        self.focus_route(route, window, cx);
        cx.notify();
        true
    }

    fn finish_settings_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_route() != Route::Settings {
            return;
        }
        self.discard_license_viewer();
        self.teardown_settings();
        self.routes.route_history.dismiss_to_workspace();
        // See close_browser for why no earlier focus is restored.
        self.focus_workspace(window, cx);
        cx.notify();
    }

    pub(super) fn toggle_zen_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pane_layout.zen_mode.toggle();
        self.side_pane.zen_revealed = false;
        self.pane_layout.navigation_peek = false;
        if self.pane_layout.zen_mode {
            self.activate_composer(window, cx);
        } else {
            self.focus_composer(window, cx);
        }
        self.save_preferences();
        cx.notify();
    }

    /// Normal-mode reading column: ~80-column code at the UI-16/code-14 defaults
    /// (768 - 64 title inset - 34 code padding/border is ~79 cols at 0.6 mono).
    /// Centered `max_w`, so narrow windows are unaffected.
    const CONTENT_WIDTH: f32 = 768.;
    /// Zen reading column: trades the 80-column fit for focus (~69 cols at code
    /// 14; longer lines wrap, contained). Narrower than normal.
    const ZEN_CONTENT_WIDTH: f32 = 680.;
    /// "Wide" chat-width preset: a roomy ~120-column reading line for code and
    /// wide tables that would otherwise wrap in the comfortable column.
    const WIDE_CONTENT_WIDTH: f32 = 1200.;
    /// "Full extend" chat-width preset: an effectively unbounded `max_w` so the
    /// centered column fills the whole conversation area. Sidebar and
    /// conversation stay flex siblings, so they keep their space. Large
    /// *finite* value (rather
    /// than `f32::MAX`) keeps downstream insets and flex math from overflowing.
    const FULL_EXTEND_CONTENT_WIDTH: f32 = 100_000.;

    /// Centered content width for the transcript and composer. The chat-width
    /// preference selects the cap; in Zen mode the comfortable preset keeps
    /// its narrower column so both stay on one shared spine, while wide and
    /// full extend override it.
    pub(super) fn content_width(&self) -> f32 {
        match self.preferences.chat_width() {
            preferences::ChatWidth::Comfortable => {
                if self.pane_layout.zen_mode {
                    Self::ZEN_CONTENT_WIDTH
                } else {
                    Self::CONTENT_WIDTH
                }
            }
            preferences::ChatWidth::Wide => Self::WIDE_CONTENT_WIDTH,
            preferences::ChatWidth::FullExtend => Self::FULL_EXTEND_CONTENT_WIDTH,
        }
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let return_to_settings = matches!(
            self.palette_panel.palette_kind,
            PaletteKind::ConfigSettings | PaletteKind::Fonts(_) | PaletteKind::SettingsSearch
        ) && self.palette_panel.palette.is_some();
        // Reverse search types the filter into the composer: every dismissal
        // (Esc, Ctrl+G, click-out, Kit cancel, palette switch) restores the
        // pre-search draft. Accept is safe: it inserts after closing, and
        // Enter-with-no-match submits the restored original.
        let restore_history_draft =
            self.palette_panel.palette.is_some() && self.palette_panel.palette_kind == PaletteKind::PromptHistory;
        self.clear_palette_state();
        if restore_history_draft {
            let stash = std::mem::take(&mut self.composer_panel.history_filter_stash);
            self.composer_panel
                .composer
                .update(cx, |input, cx| input.replace_all(stash, window, cx));
            self.move_composer_caret_to_end(window, cx);
        }
        let return_focus = self.palette_panel.palette_return_focus.take();
        self.restore_overlay_focus(return_focus, window, cx);
        if return_to_settings {
            self.open_settings(window, cx);
        }
        cx.notify();
    }

    pub(super) fn clear_palette_state(&mut self) {
        self.palette_panel.palette = None;
        self.palette_panel.palette_query = gpui_kit::SharedString::default();
        self.release_effort_slider();
        self.palette_panel.palette_groups.clear();
    }

    /// Rebuild the native menus when full-screen state flips so the View item
    /// reads Enter or Exit Full Screen (HIG). No-op while unchanged.
    pub(super) fn refresh_full_screen_menus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let full_screen = window.is_fullscreen();
        if full_screen != self.menus_show_exit_full_screen {
            self.menus_show_exit_full_screen = full_screen;
            menu_bar::set_native_menus(cx, full_screen);
        }
    }

    /// An overlay lifecycle event invalidates an armed double-Esc: clearing
    /// requires two consecutive bare presses with nothing opening or
    /// dismissing in between.
    pub(super) fn disarm_double_escape(&mut self) {
        self.composer_panel.last_escape_press = None;
    }

    /// Whether a modal dialog covers the window. Its scrim blocks the pointer
    /// only, so anything that moves focus on a shortcut has to ask.
    pub(super) fn modal_open(&self) -> bool {
        self.about_panel.about_open
            || self.about_panel.changelog_open
            || self.about_panel.license_viewer.is_some()
            || self.tag_panel.tag_manager_open
            || self.trust_panel.workspace_trust_confirm.is_some()
            || self.confirm_dialogs.custom_section_dialog.is_some()
            || self.confirm_dialogs.quit_confirm.is_some()
            || self.confirm_dialogs.running_confirm.is_some()
            || self.confirm_dialogs.full_access_confirm.is_some()
            || self.confirm_dialogs.skills_consent_open
    }

    pub(super) fn dismiss_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // About is the topmost modal: it opens over any route from the
        // application menu, so Escape dismisses it before other layers.
        if self.about_panel.about_open {
            self.disarm_double_escape();
            self.close_about(window, cx);
        } else if self.tag_panel.tag_manager_open {
            self.disarm_double_escape();
            self.close_tag_manager(window, cx);
        } else if self.confirm_dialogs.custom_section_dialog.is_some() {
            self.disarm_double_escape();
            self.cancel_custom_section_dialog(window, cx);
        } else if self.confirm_dialogs.quit_confirm.is_some() {
            self.disarm_double_escape();
            self.cancel_quit_confirm(window, cx);
        } else if self.confirm_dialogs.running_confirm.is_some() {
            self.disarm_double_escape();
            self.cancel_running_confirm(window, cx);
        } else if self.trust_panel.workspace_trust_confirm.is_some() {
            // Painted after the full-access modal, so Escape reaches it first.
            self.disarm_double_escape();
            self.cancel_trust_consent(window, cx);
        } else if self.confirm_dialogs.full_access_confirm.is_some() {
            self.disarm_double_escape();
            self.cancel_full_access_confirm(window, cx);
        } else if self.confirm_dialogs.skills_consent_open {
            self.disarm_double_escape();
            self.dismiss_skills_consent(window, cx);
        } else if self.about_panel.changelog_open {
            // Painted above the license viewer, so Escape reaches it first.
            self.disarm_double_escape();
            self.close_changelog(window, cx);
        } else if self.about_panel.license_viewer.is_some() {
            self.disarm_double_escape();
            self.close_license_viewer(window, cx);
        } else if self.side_pane_go_back(window, cx) {
            self.disarm_double_escape();
        } else if self.go_route_back(window, cx) {
            // Panel-interior layers first (typed editor, capture, palette,
            // config page to its tab), then the previous history entry.
            self.disarm_double_escape();
        } else if self.pane_layout.navigation_peek {
            self.disarm_double_escape();
            self.pane_layout.navigation_peek = false;
            cx.notify();
        } else if self.palette_panel.palette.is_some() {
            self.disarm_double_escape();
            self.close_palette(window, cx);
        } else if self.interaction_panel.interaction.is_some()
            && self.side_pane_placement(window) == SidePanePlacement::Full
        {
            // The pane hides the request: show it before Escape can cancel it.
            self.disarm_double_escape();
            self.show_interaction(window, cx);
        } else if self.interaction_panel.interaction.is_some() {
            // A pending approval is the active surface even without focus:
            // Escape from anywhere cancels it, matching the panel's own
            // Escape handler and the Cancel request row. `submit_interaction`
            // already ignores a repeat press while a response is in flight.
            self.disarm_double_escape();
            self.submit_interaction(Vec::new(), true, window, cx);
        } else if self.composer_panel.composer.read(cx).focus_handle(cx).is_focused(window)
            && !self.composer_panel.composer.read(cx).value().is_empty()
        {
            // CLI `Esc Esc` parity: consecutive presses with nothing to
            // dismiss clear the draft text (attachments keep their own
            // remove controls). Dismissals above never arm the timer and
            // disarm a pending one, and a changed draft re-arms instead
            // of clearing.
            const DOUBLE_ESCAPE_WINDOW: Duration = Duration::from_millis(800);
            let draft = self.composer_panel.composer.read(cx).value();
            let now = Instant::now();
            let consecutive = self
                .composer_panel
                .last_escape_press
                .as_ref()
                .is_some_and(|(at, snapshot)| *snapshot == draft && now.duration_since(*at) < DOUBLE_ESCAPE_WINDOW);
            if consecutive {
                self.composer_panel.last_escape_press = None;
                // Undoable clear: `replace_all` keeps the draft on the undo
                // stack where `set_value` would erase it.
                self.replace_composer_text("", window, cx);
                self.reset_history_recall();
                cx.notify();
            } else {
                self.composer_panel.last_escape_press = Some((now, draft));
                cx.propagate();
            }
        } else if self.transcript_view.transcript_focus.is_focused(window)
            || self.session_list.session_focus.is_focused(window)
            || self.side_pane_contains_focus(window, cx)
        {
            // Leave list navigation and the side pane where they are and
            // return to the composer.
            self.focus_composer(window, cx);
        } else {
            cx.propagate();
        }
    }

    pub(super) fn open_thread_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_route() == Route::Browser {
            self.close_browser(window, cx);
            return;
        }
        self.teardown_current_route();
        if self.palette_panel.palette.is_some() {
            self.close_palette(window, cx);
        }
        self.routes.route_history.open(Route::Browser);
        self.focus_route(Route::Browser, window, cx);
        cx.notify();
    }

    pub(super) fn close_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.teardown_current_route();
        self.routes.route_history.dismiss_to_workspace();
        // Routes unmount the workspace, so Kit keyed focus handles captured
        // at open time go stale; like closing an editor tab, Back always
        // lands focus in the same place.
        self.focus_workspace(window, cx);
        cx.notify();
    }
}

/// What a discard prompt protects: the staged state dropped when the user
/// confirms. Carries enough identity to verify the context is unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DiscardIntent {
    /// Close the route page, dropping staged shortcut/theme edits.
    CloseRoute(Route),
    /// Close the CLI config editor, dropping the typed value.
    CloseConfigEditor(String),
}

/// Localized title/detail for one discard intent. Pure so unit tests pin
/// the interpolation without rendering.
fn discard_prompt_text(intent: &DiscardIntent) -> (String, String) {
    match intent {
        DiscardIntent::CloseRoute(_) => (
            rust_i18n::t!("app.settings.discard_title").to_string(),
            rust_i18n::t!("app.settings.discard_detail").to_string(),
        ),
        DiscardIntent::CloseConfigEditor(path) => (
            rust_i18n::t!("app.configuration.discard_title").to_string(),
            rust_i18n::t!("app.configuration.discard_detail", path = path).to_string(),
        ),
    }
}

/// Route container with gutter dismissal: presses on the padded area around
/// the centered panel dismiss through [`DesktopView::request_panel_dismiss`].
/// Each page stops its own presses, so only true background presses arrive
/// here — toolbar and sidebar chrome never does.
pub(super) fn dismissable_route_page(panel: impl IntoElement, cx: &mut Context<DesktopView>) -> impl IntoElement {
    dismissable_route_page_with_layout(panel, cx, RoutePageLayout::Centered)
}

/// Same gutter dismissal as [`dismissable_route_page`] with an explicit page
/// width. Full-width routes keep the bottom gutter as their pointer-dismiss
/// area because their horizontal gutters are gone.
pub(super) fn dismissable_route_page_with_layout(
    panel: impl IntoElement,
    cx: &mut Context<DesktopView>,
    layout: RoutePageLayout,
) -> impl IntoElement {
    div()
        .id("route-page-gutter")
        .test_support()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .on_mouse_down(MouseButton::Left, cx.listener(|view, _, window, cx| view.request_panel_dismiss(window, cx)))
        .child(route_page_with_layout(panel, layout))
}

/// Where a notification click lands. Stale targets degrade to the workspace.
#[derive(Clone)]
pub(super) enum NotificationTarget {
    Thread { session_id: String },
    Interaction { session_id: String, interaction_id: String },
    Workspace,
    UpdateSettings,
}

/// Click handler routing a notification activation to `open_notification_target`.
pub(super) fn notification_click_handler(
    target: NotificationTarget,
    view: WeakEntity<DesktopView>,
) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
    move |_, window, cx| {
        let _updated = view.update(cx, |view, cx| {
            view.open_notification_target(target.clone(), window, cx);
        });
    }
}

impl DesktopView {
    fn open_route_link(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        match route {
            Route::Workspace => {
                self.close_active_route(window, cx);
                // What the notification is about is in the conversation.
                self.show_conversation(window, cx);
            }
            Route::Settings => self.open_settings(window, cx),
            Route::Browser => self.open_thread_browser(window, cx),
        }
    }

    pub(super) fn open_notification_target(
        &mut self,
        target: NotificationTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            NotificationTarget::Thread { session_id } => {
                self.ensure_notification_session(&session_id, window, cx);
                self.open_route_link(Route::Workspace, window, cx);
            }
            NotificationTarget::Interaction { session_id, interaction_id } => {
                self.ensure_notification_session(&session_id, window, cx);
                self.open_route_link(Route::Workspace, window, cx);
                if self
                    .interaction_panel
                    .interaction
                    .as_ref()
                    .is_some_and(|current| current.interaction_id == interaction_id)
                {
                    self.interaction_panel.interaction_focus.focus(window, cx);
                }
            }
            NotificationTarget::Workspace => self.open_route_link(Route::Workspace, window, cx),
            NotificationTarget::UpdateSettings => {
                self.run_palette_action(PaletteAction::SelectSettingsTab(settings::SettingsTab::About), window, cx);
            }
        }
    }

    fn ensure_notification_session(&mut self, session_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_session_id.as_deref() != Some(session_id) {
            let _loaded = self.load_session_from_ui(session_id.to_string(), window, cx);
        }
    }

    pub(super) fn open_goto_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.toggle_palette_kind(PaletteKind::GoTo, window, cx) {
            return;
        }
        let settings_entry = command(
            rust_i18n::t!(i18n::SETTINGS_TITLE).to_string(),
            PaletteAction::SelectSettingsTab(settings::SettingsTab::Appearance),
        );
        let browser_entry =
            command(rust_i18n::t!(i18n::BROWSER_BROWSE_THREADS).to_string(), PaletteAction::BrowseThreads);
        self.show_palette(
            PaletteKind::GoTo,
            vec![(rust_i18n::t!(i18n::WORKSPACE_SECTION).to_string(), vec![settings_entry, browser_entry])],
            window,
            cx,
        );
    }

    /// Configuration page with an optional deep target. Shared by the
    /// `/config` slash command so both land identically.
    pub(super) fn open_config_link(&mut self, target: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_route() == Route::Settings {
            self.close_settings(window, cx);
        }
        self.config_page.config_page_open = true;
        if let Some(target) = target {
            self.resolve_config_deep_link(&target, window, cx);
        }
        self.open_settings(window, cx);
    }
}

#[cfg(test)]
#[path = "overlays_tests.rs"]
mod tests;
