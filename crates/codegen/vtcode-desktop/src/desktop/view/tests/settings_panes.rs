use super::*;
use crate::desktop::view::settings::SettingsTab;

/// Settings with the configuration page open: asymmetric group names ("Tools"
/// vs "Model & Provider") so alignment assertions compare a short label
/// against a long one instead of two identical fixtures.
fn open_config_panes(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<DesktopView>) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.config_page.cli_config_settings =
                Some(std::rc::Rc::new(vtcode_desktop_protocol::ConfigSettingsSnapshot {
                    settings: vec![
                        config_page_setting("agent.default_model", json!("model-a"), "Model & Provider"),
                        config_page_setting("tools.auto_approve", json!(true), "Tools"),
                    ],
                    target_versions: Vec::new(),
                    omitted_sensitive: 0,
                    omitted_large: 0,
                    omitted_limit: 0,
                }));
            view.config_page.config_page_open = true;
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    (window, view)
}

#[gpui_kit::test]
fn config_rail_entries_share_a_leading_spine_when_wide(cx: &mut TestAppContext) {
    let (window, _view) = open_config_panes(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let curated = window.find("config-category-label-curated").bounds();
        let tools = window.find("config-category-label-Tools").bounds();
        let model = window.find("config-category-label-Model & Provider").bounds();
        assert_eq!(
            tools.origin.x, model.origin.x,
            "short and long rail labels start on one spine: tools={tools:?} model={model:?}"
        );
        assert_eq!(
            curated.origin.x, model.origin.x,
            "the overview entry aligns with catalog groups: curated={curated:?} model={model:?}"
        );
    })
    .unwrap();
}

/// Catalog glyphs and the settings navigation's brand V share one explicit
/// rail box: `nav_entry_content` sizes both from `nav_entry_icon_size`, so a
/// Lucide row and the brand row can never mix the fixed 14px `small` tier
/// with the font-relative 16px app baseline as the UI font size changes.
#[gpui_kit::test]
fn navigation_glyphs_share_one_box(cx: &mut TestAppContext) {
    // The brand V-mark lives in the legacy navigation: narrow keeps it
    // (wide viewports host the Kit sidebar, which takes a Lucide glyph).
    let (window, view) = open_desktop_sized(cx, 600., 700.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        assert_eq!(cx.theme().font_size, px(16.), "default UI font size");
        assert_eq!(
            super::super::nav_entry_icon_size(),
            gpui_kit::AbsoluteLength::Rems(gpui_kit::rems(1.0)),
            "the rail box stays font-relative so it tracks the UI font size"
        );
        let bounds = window.find("settings-nav-icon-vtcode").bounds();
        assert_eq!(bounds.size, size(px(16.), px(16.)), "brand V fills the rail box: {bounds:?}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn config_pane_divider_sits_between_rail_and_content(cx: &mut TestAppContext) {
    let (window, _view) = open_config_panes(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let rail = window.find("config-rail").bounds();
        let divider = window.find("config-pane-divider").bounds();
        let content = window.find("cli-config-page-content").bounds();
        assert_eq!(divider.size.width, px(1.), "wide divider is a 1px vertical line: {divider:?}");
        assert!(divider.size.height > px(0.), "the divider spans the body height: {divider:?}");
        assert!(
            rail.origin.x + rail.size.width <= divider.origin.x + px(1.)
                && divider.origin.x + divider.size.width <= content.origin.x + px(1.),
            "wide viewports put the divider between rail and content: rail={rail:?} divider={divider:?} content={content:?}"
        );
    })
    .unwrap();

    cx.simulate_window_resize(window, size(px(600.), px(700.)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let rail = window.find("config-rail").bounds();
        let divider = window.find("config-pane-divider").bounds();
        let content = window.find("cli-config-page-content").bounds();
        assert_eq!(divider.size.height, px(1.), "stacked divider is a 1px horizontal line: {divider:?}");
        assert!(divider.size.width > px(0.), "the divider spans the body width: {divider:?}");
        assert!(
            rail.origin.y + rail.size.height <= divider.origin.y + px(1.)
                && divider.origin.y + divider.size.height <= content.origin.y + px(1.),
            "narrow viewports stack rail, divider, content: rail={rail:?} divider={divider:?} content={content:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn config_rail_marks_the_selected_group(cx: &mut TestAppContext) {
    let (window, _view) = open_config_panes(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("config-category-curated").checked(), Some(true));
        assert_eq!(window.find("config-category-Tools").checked(), Some(false));
        window.click("config-category-Tools", cx);
        window.render_frame(cx);
        assert_eq!(window.find("config-category-Tools").checked(), Some(true));
        assert_eq!(window.find("config-category-curated").checked(), Some(false));
        assert_eq!(window.find("config-category-Tools").label(), Some("Tools"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_sidebar_sits_beside_content_when_wide_and_stacks_when_narrow(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        // Wide viewports host the Kit container: its sidebar rows sit
        // beside the hosted pane content (no legacy divider involved).
        for ix in 0..9 {
            assert!(
                window.try_find(format!("0-{ix}")).is_some(),
                "Kit sidebar row 0-{ix} missing from settings navigation"
            );
        }
        let sidebar_row = window.find("0-0").bounds();
        let content = window.find("appearance-settings").bounds();
        assert!(
            sidebar_row.origin.x + sidebar_row.size.width <= content.origin.x + px(1.),
            "wide viewports put the Kit sidebar beside content: row={sidebar_row:?} content={content:?}"
        );
    })
    .unwrap();

    cx.simulate_window_resize(window, size(px(600.), px(700.)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let navigation = window.find("settings-navigation").bounds();
        let divider = window.find("settings-pane-divider").bounds();
        let content = window.find("settings-content").bounds();
        assert_eq!(divider.size.height, px(1.), "stacked divider is a 1px horizontal line: {divider:?}");
        assert!(divider.size.width > px(0.), "the divider spans the panel width: {divider:?}");
        assert!(
            navigation.origin.y + navigation.size.height <= divider.origin.y + px(1.)
                && divider.origin.y + divider.size.height <= content.origin.y + px(1.),
            "narrow viewports stack nav, divider, content: navigation={navigation:?} divider={divider:?} content={content:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_navigation_groups_desktop_tabs_and_cli_config(cx: &mut TestAppContext) {
    // Tab grouping lives in the legacy navigation: narrow keeps it (the
    // Kit sidebar stays flat until upstream sidebar sections land).
    let (window, view) = open_desktop_sized(cx, 600., 700.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        let header_settings = window.find("settings-nav-group-settings").bounds();
        let appearance = window.find("settings-nav-appearance").bounds();
        let storage = window.find("settings-nav-storage").bounds();
        let divider = window.find("settings-nav-group-divider").bounds();
        let header_cli = window.find("settings-nav-group-cli-config").bounds();
        let configuration = window.find("settings-nav-configuration").bounds();
        let about = window.find("settings-nav-about").bounds();
        assert!(
            header_settings.origin.y < appearance.origin.y && appearance.origin.y < storage.origin.y,
            "desktop tabs follow their group header: header={header_settings:?} appearance={appearance:?} storage={storage:?}"
        );
        assert!(
            storage.origin.y + storage.size.height <= divider.origin.y + px(1.)
                && divider.origin.y + divider.size.height <= header_cli.origin.y + px(1.)
                && header_cli.origin.y + header_cli.size.height <= configuration.origin.y + px(1.),
            "a divider and header separate the CLI config entry: storage={storage:?} divider={divider:?} header={header_cli:?} configuration={configuration:?}"
        );
        assert!(
            configuration.origin.y + configuration.size.height <= about.origin.y + px(1.),
            "About closes the settings list after CLI configuration: configuration={configuration:?} about={about:?}"
        );
    })
    .unwrap();
}

/// Windowed zen hides the toolbar that otherwise owns the traffic-light
/// zone, so route pages reserve it themselves: settings, browser, and review
/// start below the lights (fixed 40px: the lights end at y = 29) instead of
/// floating the lights over the panel corner and navigation column.
/// Fullscreen hides the lights, so the clearance collapses there.
#[gpui_kit::test]
fn windowed_zen_route_pages_start_below_the_traffic_lights(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    // Normal mode first: the toolbar owns the light zone, so the settings
    // panel starts below it with no extra clearance.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        let back = window.find("navigate-back").bounds();
        let panel = window.find("settings-panel").bounds();
        assert!(
            back.origin.y + back.size.height <= panel.origin.y,
            "toolbar owns the light zone in normal mode: back={back:?} panel={panel:?}"
        );
    })
    .unwrap();
    // Windowed zen: every route page reserves the light zone itself.
    view.update(cx, |view, cx| {
        view.pane_layout.zen_mode = true;
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let panel = window.find("settings-panel").bounds();
        let viewport = window.viewport_size();
        assert_eq!(
            panel.origin.y,
            px(40.),
            "windowed-zen settings starts below the traffic lights (lights end at y = 29): panel={panel:?}"
        );
        assert!(
            panel.origin.y + panel.size.height <= viewport.height,
            "the top clearance must not push the panel out of the viewport: panel={panel:?} viewport={viewport:?}"
        );
        view.update(cx, |view, cx| view.open_thread_browser(window, cx));
        window.render_frame(cx);
        let browser = window.find("thread-browser").bounds();
        assert_eq!(
            browser.origin.y,
            px(40.),
            "windowed-zen browser starts below the traffic lights: browser={browser:?}"
        );
        view.update(cx, |view, cx| view.show_review(window, cx));
        window.render_frame(cx);
        let review = window.find("diff-review-panel").bounds();
        assert_eq!(review.origin.y, px(40.), "windowed-zen review starts below the traffic lights: review={review:?}");
    })
    .unwrap();
    // Narrow windowed zen stacks the settings nav above the content; the
    // clearance is vertical-only, so it must survive the reflow.
    cx.simulate_window_resize(window, size(px(600.), px(700.)));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        let panel = window.find("settings-panel").bounds();
        let viewport = window.viewport_size();
        assert_eq!(panel.origin.y, px(40.), "narrow windowed-zen settings keeps the light clearance: panel={panel:?}");
        assert!(
            panel.origin.x + panel.size.width <= viewport.width
                && panel.origin.y + panel.size.height <= viewport.height,
            "narrow windowed-zen settings stays inside the viewport: panel={panel:?} viewport={viewport:?}"
        );
    })
    .unwrap();
    cx.simulate_window_resize(window, size(px(1280.), px(900.)));
    // Fullscreen hides the lights: the clearance collapses to zero on every
    // route, not just the current one.
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleFullScreen), cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |_, cx| cx.notify());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let settings = window.find("settings-panel").bounds();
        assert_eq!(
            settings.origin.y,
            px(0.),
            "fullscreen hides the lights, so settings reserves nothing: settings={settings:?}"
        );
        view.update(cx, |view, cx| view.open_thread_browser(window, cx));
        window.render_frame(cx);
        let browser = window.find("thread-browser").bounds();
        assert_eq!(
            browser.origin.y,
            px(0.),
            "fullscreen hides the lights, so the browser reserves nothing: browser={browser:?}"
        );
        view.update(cx, |view, cx| view.show_review(window, cx));
        window.render_frame(cx);
        let review = window.find("diff-review-panel").bounds();
        assert_eq!(
            review.origin.y,
            px(0.),
            "fullscreen hides the lights, so review reserves nothing: review={review:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_page_title_tracks_the_selected_tab(cx: &mut TestAppContext) {
    // The per-tab Heading lives in the legacy content: narrow keeps it
    // (Kit pages title themselves without a Heading role).
    let (window, view) = open_desktop_sized(cx, 600., 700.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        // Asymmetric pair: the second and last tabs prove the title follows
        // selection instead of pinning one label.
        select_settings_category(window, 1, cx);
        window.render_frame(cx);
        let title = window.find("settings-page-title");
        assert_eq!(title.role(), Some(gpui_kit::Role::Heading));
        assert_eq!(title.label(), Some("Appearance"));
        select_settings_category(window, SettingsTab::ABOUT_INDEX, cx);
        window.render_frame(cx);
        assert_eq!(window.find("settings-page-title").label(), Some("About"));
    })
    .unwrap();

    // The config page carries its own headers, so the shared title stays out.
    let (config_window, _config_view) = open_config_panes(cx);
    cx.update_window(config_window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-page-title").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn computer_use_tab_reflects_snapshot_and_writes_on_toggle(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    // Hold the receiver: dropping it closes the channel and every request
    // fails. Draining also proves the exact write payload below.
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.workspace = Some(PathBuf::from("/work/demo"));
            view.config_page.cli_config_settings =
                Some(std::rc::Rc::new(vtcode_desktop_protocol::ConfigSettingsSnapshot {
                    settings: vec![
                        config_page_setting("computer_use.enabled", json!(false), "Computer Use"),
                        config_page_setting("computer_use.decisions_review", json!(true), "Computer Use"),
                        config_page_setting("computer_use.browser_build", json!("/tmp/fixture-build"), "Computer Use"),
                        config_page_setting(
                            "computer_use.image",
                            json!("vtcode-computer-use-browser:1.64.1"),
                            "Computer Use",
                        ),
                        config_page_setting("computer_use.max_actions_per_turn", json!(50), "Computer Use"),
                        config_page_setting("computer_use.turn_timeout_secs", json!(300), "Computer Use"),
                    ],
                    target_versions: Vec::new(),
                    omitted_sensitive: 0,
                    omitted_large: 0,
                    omitted_limit: 0,
                }));
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
        // Keyboard-navigate to the Computer Use tab (page index 7):
        // view-driven pushes keep Kit selection in sync.
        window.press("home", cx);
        window.render_frame(cx);
        for _ in 0..7 {
            window.press("right", cx);
            window.render_frame(cx);
        }
        assert!(window.try_find("computer-use-settings").is_some());
        assert_eq!(window.find("computer-use-enabled").checked(), Some(false));
        assert_eq!(window.find("computer-use-decisions").checked(), Some(true));
        assert_eq!(window.find("computer-use-status").label(), Some("Computer use Off"));
        assert_eq!(window.find("computer-use-guide").label(), Some("How to use"));
        assert!(!view.read(cx).computer_use_enabled());
        assert!(view.read(cx).can_edit_cli_settings(), "fixture must satisfy the edit gate");

        // Toggle on: the write fires; the controlled Switch follows the
        // snapshot once the service confirms, so it stays off meanwhile.
        scroll_settings_by(window, px(-3000.), cx);
        window.render_frame(cx);
        window.click("computer-use-enabled", cx);
        window.render_frame(cx);
        assert!(view.read(cx).config_page.config_write_pending);
        assert_eq!(window.find("computer-use-enabled").checked(), Some(false));
    })
    .unwrap();
}

#[gpui_kit::test]
fn computer_use_configure_lands_on_the_browser_target_setting(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.workspace = Some(PathBuf::from("/work/demo"));
            view.config_page.cli_config_settings =
                Some(std::rc::Rc::new(vtcode_desktop_protocol::ConfigSettingsSnapshot {
                    settings: vec![
                        config_page_setting("computer_use.enabled", json!(false), "Computer Use"),
                        config_page_setting("computer_use.browser_build", json!("/tmp/fixture-build"), "Computer Use"),
                    ],
                    target_versions: Vec::new(),
                    omitted_sensitive: 0,
                    omitted_large: 0,
                    omitted_limit: 0,
                }));
            view.open_settings(window, cx);
        });
        window.render_frame(cx);
        // Keyboard-navigate to the Computer Use tab (page index 7):
        // view-driven pushes keep Kit selection in sync.
        window.press("home", cx);
        window.render_frame(cx);
        for _ in 0..7 {
            window.press("right", cx);
            window.render_frame(cx);
        }
        assert!(window.try_find("computer-use-settings").is_some());
        scroll_settings_by(window, px(-3000.), cx);
        window.render_frame(cx);
        window.click("computer-use-open-config", cx);
        window.render_frame(cx);
        assert!(view.read(cx).config_page.config_page_open, "Configure target opens the config page");
        assert_eq!(
            view.read(cx).config_page.config_search_input.read(cx).value().as_str(),
            "computer_use.browser_build",
            "the deep link narrows to the target setting, not the master switch"
        );
        assert!(window.try_find("config-edit-computer_use.browser_build").is_some());
        assert!(window.try_find("config-edit-computer_use.enabled").is_none());
    })
    .unwrap();
}

fn computer_use_snapshot(enabled: bool) -> std::rc::Rc<vtcode_desktop_protocol::ConfigSettingsSnapshot> {
    computer_use_snapshot_with_review(enabled, false)
}

fn computer_use_snapshot_with_review(
    enabled: bool,
    decisions: bool,
) -> std::rc::Rc<vtcode_desktop_protocol::ConfigSettingsSnapshot> {
    std::rc::Rc::new(vtcode_desktop_protocol::ConfigSettingsSnapshot {
        settings: vec![
            config_page_setting("computer_use.enabled", json!(enabled), "Computer Use"),
            config_page_setting("computer_use.decisions_review", json!(decisions), "Computer Use"),
        ],
        target_versions: Vec::new(),
        omitted_sensitive: 0,
        omitted_large: 0,
        omitted_limit: 0,
    })
}

#[gpui_kit::test]
fn computer_use_composer_badge_follows_the_master_switch(cx: &mut TestAppContext) {
    // The premium badge mounts above the input while CUA is on and unmounts
    // when it turns off; clicking it lands on the Computer Use settings tab.
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.config_page.cli_config_settings = Some(computer_use_snapshot(false));
        });
        window.render_frame(cx);
        assert!(window.try_find("computer-use-composer-badge").is_none());
        assert!(window.try_find("computer-use-decisions-badge").is_none());
        assert!(!view.read(cx).computer_use_enabled());

        view.update(cx, |view, _| {
            view.config_page.cli_config_settings = Some(computer_use_snapshot(true));
        });
        window.render_frame(cx);
        assert!(window.try_find("computer-use-composer-badge").is_some());
        assert!(window.try_find("computer-use-decisions-badge").is_none(), "review off hides its badge");
        assert!(view.read(cx).computer_use_enabled());

        window.click("computer-use-composer-badge", cx);
        window.render_frame(cx);
        view.update(cx, |view, _| {
            assert_eq!(view.current_route(), Route::Settings);
            assert_eq!(view.settings_page.settings_tab, SettingsTab::ComputerUse);
        });

        view.update(cx, |view, _| {
            view.config_page.cli_config_settings = Some(computer_use_snapshot(false));
        });
        window.render_frame(cx);
        assert!(window.try_find("computer-use-composer-badge").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn computer_use_decisions_badge_needs_both_switches_and_opens_settings(cx: &mut TestAppContext) {
    // The Decisions badge pairs the review switch with the master switch: it
    // never renders while CUA is off, and it lands on the same settings tab.
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        for (enabled, decisions, computer, review) in [
            (false, true, false, false),
            (true, false, true, false),
            (true, true, true, true),
        ] {
            view.update(cx, |view, _| {
                view.config_page.cli_config_settings = Some(computer_use_snapshot_with_review(enabled, decisions));
            });
            window.render_frame(cx);
            assert_eq!(
                window.try_find("computer-use-composer-badge").is_some(),
                computer,
                "enabled={enabled} decisions={decisions}"
            );
            assert_eq!(
                window.try_find("computer-use-decisions-badge").is_some(),
                review,
                "enabled={enabled} decisions={decisions}"
            );
        }

        window.click("computer-use-decisions-badge", cx);
        window.render_frame(cx);
        view.update(cx, |view, _| {
            assert_eq!(view.current_route(), Route::Settings);
            assert_eq!(view.settings_page.settings_tab, SettingsTab::ComputerUse);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn computer_use_running_tracks_live_computer_rows(cx: &mut TestAppContext) {
    // Only a running row owned by the computer-use tool arms the composer's
    // accent: other tools' rows and settled computer rows keep it idle.
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            assert!(!view.computer_use_running());
            let mut other = TranscriptItem::new(
                "tool-read".into(),
                "tool".into(),
                "Read Cargo.toml".into(),
                "running\nreading".into(),
            );
            other.has_activity_status = true;
            other.tool_name = Some("read_file".into());
            view.transcript.push(other);
            assert!(!view.computer_use_running(), "other tools must not arm the accent");

            let mut settled = TranscriptItem::new(
                "tool-cua-done".into(),
                "tool".into(),
                "Computer use: shot".into(),
                "completed\nretired".into(),
            );
            settled.has_activity_status = true;
            settled.tool_name = Some("computer_use".into());
            view.transcript.push(settled);
            assert!(!view.computer_use_running(), "settled rows must not arm the accent");

            let mut running = TranscriptItem::new(
                "tool-cua-live".into(),
                "tool".into(),
                "Computer use: shot".into(),
                "running\nProposing actions…".into(),
            );
            running.has_activity_status = true;
            running.tool_name = Some("computer_use".into());
            view.transcript.push(running);
            assert!(view.computer_use_running(), "a live computer row arms the accent");
        });
        window.render_frame(cx);
    })
    .unwrap();
}
