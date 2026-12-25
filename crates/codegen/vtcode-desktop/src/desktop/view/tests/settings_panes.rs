use super::*;
use gpui_kit::component::theme::Theme;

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
        // Nested rows carry no glyph; their labels hang under the parent's.
        for base_size in [16., 24.] {
            Theme::update(cx, |theme| theme.font_size = px(base_size));
            window.render_frame(cx);
            let parent = window.find("settings-nav-label-configuration").bounds();
            let child = window.find("config-category-label-Tools").bounds();
            assert!(
                (parent.left() - child.left()).abs() <= px(1.),
                "group labels leave the page label's edge at {base_size}px: {parent:?} {child:?}"
            );
        }
    })
    .unwrap();
}

/// Catalog glyphs and the settings navigation's brand V share one explicit
/// rail box: `nav_entry_content` sizes both from `nav_entry_icon_size`, so a
/// Lucide row and the brand row can never mix the fixed 14px `small` tier
/// with the font-relative 16px app baseline as the UI font size changes.
#[gpui_kit::test]
fn navigation_glyphs_share_one_box(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        assert_eq!(cx.theme().font_size, px(16.), "default UI font size");
        assert_eq!(
            super::super::nav_entry_icon_size(),
            gpui_kit::AbsoluteLength::Rems(gpui_kit::rems(1.0)),
            "the rail box stays font-relative so it tracks the UI font size"
        );
    })
    .unwrap();
    for base_size in [14., 16., 24.] {
        cx.update(|cx| Theme::update(cx, |theme| theme.font_size = px(base_size)));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let brand = window.find("settings-nav-icon-vtcode").bounds();
            let catalog = window.find("settings-nav-icon-storage").bounds();
            assert_eq!(brand.size, size(px(base_size), px(base_size)), "brand V fills the box at {base_size}px");
            assert_eq!(catalog.size, brand.size, "catalog glyphs match it at {base_size}px");
            assert_eq!(catalog.left(), brand.left(), "glyphs share one spine at {base_size}px");
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn config_groups_nest_under_the_configuration_row_only_while_it_is_open(cx: &mut TestAppContext) {
    let (window, view) = open_config_panes(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let parent = window.find("settings-nav-configuration").bounds();
        let rail = window.find("config-rail").bounds();
        let about = window.find("settings-nav-about").bounds();
        let content = window.find("cli-config-page-content").bounds();
        assert!(rail.top() >= parent.bottom() && rail.bottom() <= about.top(), "{parent:?} {rail:?} {about:?}");
        assert!(rail.right() <= content.left(), "the rows get one uninterrupted column");

        // Leaving the page folds the groups away.
        window.click("settings-nav-about", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).config_page.config_page_open);
        assert!(window.try_find("config-rail").is_none());
        let about_selected = window.find("settings-nav-about").checked();
        assert_eq!(about_selected, Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_config_group_opens_at_its_first_row(cx: &mut TestAppContext) {
    let (window, view) = open_config_panes(cx);
    cx.update_window(window, |_, window, cx| {
        let scroll = view.read(cx).settings_page.settings_scroll.clone();
        scroll.set_offset(point(px(0.), px(-40.)));
        window.click("config-category-Tools", cx);
        assert_eq!(scroll.offset().y, px(0.), "a new group must not open partway down");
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
        let navigation = window.find("settings-navigation").bounds();
        let divider = window.find("settings-pane-divider").bounds();
        let content = window.find("settings-content").bounds();
        assert_eq!(divider.size.width, px(1.), "the divider is a 1px vertical line: {divider:?}");
        assert!(
            navigation.right() <= divider.left() + px(1.) && divider.right() <= content.left() + px(1.),
            "navigation, divider, page: navigation={navigation:?} divider={divider:?} content={content:?}"
        );
        assert_eq!(navigation.size.width, px(288.), "the navigation is 18rem at the default size");
        // Title, search, headings, and rows share one leading edge.
        let glyph = window.find("settings-nav-icon-vtcode").bounds();
        let title = window.find("settings-title").bounds();
        assert!((title.left() - glyph.left()).abs() <= px(1.), "title={title:?} glyph={glyph:?}");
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

/// The navigation never takes more than a third of the window, so large text
/// cannot squeeze the page out.
#[gpui_kit::test]
fn settings_navigation_leaves_room_for_the_page_at_large_text(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 920., 800.);
    cx.update(|cx| Theme::update(cx, |theme| theme.font_size = px(24.)));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        let panel = window.find("settings-panel").bounds();
        let navigation = window.find("settings-navigation").bounds();
        let share = navigation.size.width.as_f32() / panel.size.width.as_f32();
        assert!((0.30..=0.34).contains(&share), "navigation takes {share} of the panel");
    })
    .unwrap();
}

/// Stacked in a short window, large text must still leave page rows in view.
#[gpui_kit::test]
fn stacked_navigation_shows_pages_in_a_short_window_at_large_text(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 760., 620.);
    cx.update(|cx| Theme::update(cx, |theme| theme.font_size = px(24.)));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        let list = window.find("settings-nav-list").bounds();
        for page in ["settings-nav-vtcode", "settings-nav-appearance"] {
            let row = window.find(page).bounds();
            assert!(row.bottom() <= list.bottom(), "{page} is cut off: row={row:?} list={list:?}");
        }
        let panel = window.find("settings-panel").bounds();
        let content = window.find("settings-content").bounds();
        assert!(content.bottom() <= panel.bottom(), "content={content:?} panel={panel:?}");
        // Five lines of the 24px interface text.
        assert!(content.size.height >= px(120.), "the page keeps usable room: {content:?}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_navigation_groups_app_and_agent_pages(cx: &mut TestAppContext) {
    for width in [600., 1280.] {
        let (window, view) = open_desktop_sized(cx, width, 900.);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.open_settings(window, cx));
            window.render_frame(cx);
            let order = [
                "settings-nav-group-app",
                "settings-nav-vtcode",
                "settings-nav-appearance",
                "settings-nav-storage",
                "settings-nav-group-agent",
                "settings-nav-connections",
                "settings-nav-configuration",
                "settings-nav-group-divider",
                "settings-nav-about",
            ];
            for pair in order.windows(2) {
                let (upper, lower) = (window.find(pair[0]).bounds(), window.find(pair[1]).bounds());
                assert!(
                    upper.bottom() <= lower.top() + px(1.),
                    "{} comes before {} at {width}px: {upper:?} {lower:?}",
                    pair[0],
                    pair[1]
                );
            }
        })
        .unwrap();
    }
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
    // Windowed zen: the 40px drag strip owns the light zone, and every route
    // page keeps its 8px gap below that.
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
            px(48.),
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
            px(48.),
            "windowed-zen browser starts below the traffic lights: browser={browser:?}"
        );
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
        assert_eq!(panel.origin.y, px(48.), "narrow windowed-zen settings keeps the light clearance: panel={panel:?}");
        assert!(
            panel.origin.x + panel.size.width <= viewport.width
                && panel.origin.y + panel.size.height <= viewport.height,
            "narrow windowed-zen settings stays inside the viewport: panel={panel:?} viewport={viewport:?}"
        );
    })
    .unwrap();
    cx.simulate_window_resize(window, size(px(1280.), px(900.)));
    // Fullscreen hides the lights: only the 8px gap is left on every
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
            px(8.),
            "fullscreen hides the lights, so settings keeps only its gap: settings={settings:?}"
        );
        view.update(cx, |view, cx| view.open_thread_browser(window, cx));
        window.render_frame(cx);
        let browser = window.find("thread-browser").bounds();
        assert_eq!(
            browser.origin.y,
            px(8.),
            "fullscreen hides the lights, so the browser keeps only its gap: browser={browser:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_page_title_tracks_the_selected_tab(cx: &mut TestAppContext) {
    for width in [600., 1280.] {
        let (window, view) = open_desktop_sized(cx, width, 700.);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.open_settings(window, cx));
            window.render_frame(cx);
            // Asymmetric pair: the second and last tabs prove the title follows
            // selection instead of pinning one label.
            select_settings_category(window, SettingsTab::Appearance, cx);
            window.render_frame(cx);
            let title = window.find("settings-page-title");
            assert_eq!(title.role(), Some(gpui_kit::Role::Heading));
            assert_eq!(title.label(), Some("Appearance"));
            select_settings_category(window, SettingsTab::About, cx);
            window.render_frame(cx);
            assert_eq!(window.find("settings-page-title").label(), Some("About"));
        })
        .unwrap();
    }

    let (config_window, _config_view) = open_config_panes(cx);
    cx.update_window(config_window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("settings-page-title").label(), Some("Configuration"));
    })
    .unwrap();
    // Stacked, the configuration page needs the height more than a title.
    cx.simulate_window_resize(config_window, size(px(600.), px(700.)));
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
    // The badge mounts above the input while CUA is on and unmounts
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
