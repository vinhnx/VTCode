use super::*;
use gpui_kit::component::theme::Theme;

fn seed_titled_thread(view: &Entity<DesktopView>, cx: &mut TestAppContext) {
    view.update(cx, |view, cx| {
        view.workspace = Some(std::env::temp_dir());
        view.session_list.sessions = vec![vtcode_desktop_protocol::SessionSummary {
            session_id: "shell-thread".into(),
            title: Some("Fix the login timeout".into()),
            workspace: std::env::temp_dir().display().to_string(),
            completed: false,
            resumable: true,
            size_bytes: 0,
            updated_at: None,
            needs_attention: None,
        }];
        view.selected_session_id = Some("shell-thread".into());
        view.transcript.push(TranscriptItem::new(
            "shell-message".into(),
            "assistant".into(),
            "VT Code".into(),
            "Conversation remains visible.".into(),
        ));
        cx.notify();
    });
}

/// Thread identity and its actions share the title bar's one row, and the
/// conversation starts directly under it with no second header.
#[gpui_kit::test]
fn the_title_bar_is_the_only_header_row(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    seed_titled_thread(&view, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let bar = window.find("title-bar").bounds();
        for id in [
            "thread-title",
            "thread-header-pin",
            "thread-header-new",
            "thread-header-cli",
        ] {
            let bounds = window.find(id).bounds();
            assert!(bar.contains(&bounds.center()), "{id} belongs to the title bar: {bounds:?} in {bar:?}");
        }
        assert!(window.try_find("title-bar-workspace").is_none(), "one identity at a time");
        assert_eq!(window.find("conversation-column").bounds().top(), bar.bottom(), "nothing between");
    })
    .unwrap();
}

/// The title bar, navigation, conversation, and side pane are one blended
/// surface: they meet with no gap, separated only by the thin 1px container
/// divider, and paint no other full fill.
#[gpui_kit::test]
fn the_window_is_one_blended_surface(cx: &mut TestAppContext) {
    for (on_right, navigation) in [(true, true), (false, true), (true, false)] {
        let (window, view) = open_desktop_sized(cx, 1400., 800.);
        seed_titled_thread(&view, cx);
        view.update(cx, |view, _| {
            view.preferences.navigation_on_right = Some(on_right);
            view.preferences.navigation_visible = Some(navigation);
            view.pane_layout.sidebar_open = true;
        });
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.toggle_side_pane(window, cx));
            window.render_frame(cx);
            let case = format!("right={on_right} navigation={navigation}");
            let canvas = window.find("workspace-surface").bounds();
            let pane = window.find("side-pane-body").bounds();
            assert_eq!(canvas.top(), window.find("title-bar").bounds().bottom(), "{case}");
            assert_eq!(canvas.bottom(), window.viewport_size().height, "{case}");
            // The 1px container divider sits on the side pane's edge, inside
            // its lane, so the canvas meets the divider rather than the pane.
            assert_eq!(canvas.right() + px(1.), pane.left(), "{case}");
            assert_eq!((canvas.top(), canvas.bottom()), (pane.top(), pane.bottom()), "{case}");
            for line in [
                "canvas-edge",
                "navigation-divider",
                "toolbar-divider",
                "side-pane-divider",
            ] {
                assert!(window.try_find(line).is_none(), "{case}: {line}");
            }
            // Anything as tall as the page is part of the backdrop, so it must
            // be clear, share the canvas fill, or be a transparent quad that
            // only carries a thin container border.
            let fill = cx.theme().colors.background.into();
            let clear = gpui_kit::transparent_black().into();
            let page = canvas.size.height.as_f32() * window.scale_factor();
            for quad in window.painted_quads() {
                if quad.bounds.size.height.0 >= page {
                    let thin_border_only = quad.background.is_transparent()
                        && quad.border_widths.left.0 <= 1.
                        && quad.border_widths.right.0 <= 1.
                        && quad.border_widths.top.0 <= 1.
                        && quad.border_widths.bottom.0 <= 1.;
                    // GPUI paints a container border as a full-bounds quad
                    // whose content mask clips it to the 1px edge strip, so
                    // judge the divider by its visible region, not its bounds.
                    let visible_width = (quad.bounds.origin.x.0 + quad.bounds.size.width.0)
                        .min(quad.content_mask.bounds.origin.x.0 + quad.content_mask.bounds.size.width.0)
                        - quad.bounds.origin.x.0.max(quad.content_mask.bounds.origin.x.0);
                    let visible_height = (quad.bounds.origin.y.0 + quad.bounds.size.height.0)
                        .min(quad.content_mask.bounds.origin.y.0 + quad.content_mask.bounds.size.height.0)
                        - quad.bounds.origin.y.0.max(quad.content_mask.bounds.origin.y.0);
                    let hairline_strip = visible_width.max(0.) <= window.scale_factor() * 1.5
                        || visible_height.max(0.) <= window.scale_factor() * 1.5;
                    assert!(
                        quad.background == fill || quad.background == clear || thin_border_only || hairline_strip,
                        "{case}: {:?} background={:?} borders={:?}",
                        quad.bounds,
                        quad.background,
                        quad.border_widths
                    );
                }
            }
        })
        .unwrap();
    }
}

/// Over translucent chrome, the pane's header shows the same glass as the
/// title bar beside it, so nothing may paint the whole pane.
#[gpui_kit::test]
fn a_docked_pane_leaves_the_glass_title_bar_clear(cx: &mut TestAppContext) {
    for on_right in [false, true] {
        let (window, view) = open_desktop_sized(cx, 1400., 800.);
        seed_titled_thread(&view, cx);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.preferences.navigation_on_right = Some(on_right);
                view.set_translucent_sidebar(true, window, cx);
                view.toggle_side_pane(window, cx);
            });
            window.render_frame(cx);
            let scale = window.scale_factor();
            let pane = window.find("side-pane").bounds();
            let fill = cx.theme().colors.background.into();
            assert!(
                !window.painted_quads().iter().any(|quad| {
                    quad.background == fill
                        && (quad.bounds.origin.x.0 - pane.left().as_f32() * scale).abs() < 1.
                        && (quad.bounds.size.height.0 - pane.size.height.as_f32() * scale).abs() < 1.
                }),
                "right={on_right}"
            );
        })
        .unwrap();
    }
}

/// Other routes and threadless windows name the workspace instead.
#[gpui_kit::test]
fn the_title_bar_names_the_workspace_without_a_visible_thread(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    seed_titled_thread(&view, cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("thread-header").is_none());
        assert!(window.try_find("title-bar-workspace").is_some());
    })
    .unwrap();
}

/// The reported column width must equal the laid-out one, because popups that
/// cannot size against their parent use it as a hard cap.
#[gpui_kit::test]
fn the_reported_column_width_matches_the_layout(cx: &mut TestAppContext) {
    for (width, sidebar_open) in [(1280., false), (1000., true), (700., false)] {
        let (window, view) = open_desktop_sized(cx, width, 800.);
        seed_titled_thread(&view, cx);
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = sidebar_open;
            view.preferences
                .set_chat_width(crate::desktop::preferences::ChatWidth::FullExtend);
        });
        for base_size in [14., 24.] {
            cx.update(|cx| Theme::update(cx, |theme| theme.font_size = px(base_size)));
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let reported = view.read(cx).conversation_column_width(window);
                let laid_out = window.find("message-composer-frame").bounds().size.width.as_f32();
                // The sidebar footprint includes a documented upper bound for
                // the resize handle, so the report may only err on the small side.
                let slack = if sidebar_open {
                    super::super::SIDEBAR_RESIZE_SLOP
                } else {
                    0.
                };
                assert!(
                    (-1. ..=slack + 1.).contains(&(laid_out - reported)),
                    "{width}px at {base_size}px: reported {reported}, laid out {laid_out}"
                );
            })
            .unwrap();
        }
    }
}

/// A wide saved sidebar yields to the conversation, and comes back untouched
/// once the window has room again.
#[gpui_kit::test]
fn a_wide_sidebar_leaves_the_conversation_its_floor(cx: &mut TestAppContext) {
    let floor = super::super::side_pane_state::CONVERSATION_MIN_WIDTH;
    for (window_width, expected) in [(900., 459.), (1000., 559.), (1400., 560.)] {
        let (window, view) = open_desktop_sized(cx, window_width, 800.);
        seed_titled_thread(&view, cx);
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = true;
            view.pane_layout.sidebar_width = 560.;
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let sidebar = window.find("project-thread-sidebar").bounds().size.width.as_f32();
            let conversation = window.find("conversation-column").bounds().size.width.as_f32();
            assert!((sidebar - expected).abs() < 1., "{window_width}px: sidebar {sidebar}, expected {expected}");
            assert!(conversation >= floor, "{window_width}px: conversation only {conversation}");
            assert_eq!(view.read(cx).pane_layout.sidebar_width, 560., "the preference is untouched");
        })
        .unwrap();
    }
}

/// A splitter step moves the divider the user sees, not a saved width the
/// window cannot show.
#[gpui_kit::test]
fn a_splitter_step_starts_from_the_visible_width(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 900., 800.);
    view.update(cx, |view, _| {
        view.pane_layout.sidebar_open = true;
        view.pane_layout.sidebar_width = 560.;
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let edge = super::super::ResizeEdge::Sidebar;
        view.update(cx, |view, _| assert!(view.step_pane_size(edge, -10., false)));
        window.render_frame(cx);
        assert_eq!(window.find("project-thread-sidebar").bounds().size.width.as_f32(), 449.);
    })
    .unwrap();
}

/// Growing a sidebar the window already limits keeps the saved width for a
/// wider window.
#[gpui_kit::test]
fn growing_a_limited_sidebar_keeps_the_saved_width(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 900., 800.);
    view.update(cx, |view, _| {
        view.pane_layout.sidebar_open = true;
        view.pane_layout.sidebar_width = 560.;
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let edge = super::super::ResizeEdge::Sidebar;
        view.update(cx, |view, _| {
            assert!(!view.step_pane_size(edge, 10., false));
            assert_eq!(view.pane_layout.sidebar_width, 560.);
        });
    })
    .unwrap();
}

/// The shortest window still shows the status line under a full sidebar.
#[gpui_kit::test]
fn a_short_window_keeps_the_sidebar_status_on_screen(cx: &mut TestAppContext) {
    for font_size in [16., 24.] {
        let (window, view) = open_desktop_sized(cx, 900., 560.);
        cx.update(|cx| Theme::update(cx, |theme| theme.font_size = px(font_size)));
        view.update(cx, |view, cx| {
            view.preferences.recent_workspaces = (0..8).map(|index| format!("/ws/{index}")).collect();
            view.preferences.pinned.workspaces = (0..3).map(|index| format!("/ws/{index}")).collect();
            view.workspace = Some("/ws/6".into());
            view.pane_layout.sidebar_open = true;
            cx.notify();
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let status = window.find("sidebar-status").bounds();
            assert!(status.bottom() <= window.viewport_size().height, "{font_size}px font: {status:?}");
        })
        .unwrap();
    }
}

/// Hovering Home previews the sidebar without moving the conversation, on
/// either side of the window.
#[gpui_kit::test]
fn a_hover_peek_floats_over_a_still_conversation(cx: &mut TestAppContext) {
    for on_right in [false, true] {
        let (window, view) = open_desktop(cx);
        seed_titled_thread(&view, cx);
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = false;
            view.preferences.navigation_on_right = Some(on_right);
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let conversation = window.find("conversation-column").bounds();
            let reported = view.read(cx).main_column_width(window);
            window.hover("nav-home", cx);
            window.render_frame(cx);
            let sidebar = window.find("project-thread-sidebar").bounds();
            assert_eq!(window.find("conversation-column").bounds(), conversation, "the peek must not reflow text");
            assert_eq!(view.read(cx).main_column_width(window), reported);
            assert!(sidebar.intersects(&conversation), "the preview floats over the conversation");

            window.hover("new-session", cx);
            window.render_frame(cx);
            assert!(view.read(cx).pane_layout.navigation_peek, "moving into the preview keeps it open");
            window.hover("message-composer-frame", cx);
            window.render_frame(cx);
            assert!(!view.read(cx).pane_layout.navigation_peek, "leaving the preview retires it");
        })
        .unwrap();
    }
}

/// A narrowly pinned sidebar does not shrink the hover preview: the peek
/// scales with the window from the standard sidebar width and leaves the
/// saved width untouched.
#[gpui_kit::test]
fn a_hover_peek_adapts_to_the_window_width(cx: &mut TestAppContext) {
    let share = super::super::PEEK_SIDEBAR_WIDTH_SHARE;
    let default_width = crate::desktop::preferences::DEFAULT_SIDEBAR_WIDTH;
    for (window_width, expected) in [(900., default_width), (1920., 1920. * share)] {
        let (window, view) = open_desktop_sized(cx, window_width, 900.);
        seed_titled_thread(&view, cx);
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = false;
            view.pane_layout.sidebar_width = super::super::MIN_PANE_WIDTH;
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.hover("nav-home", cx);
            window.render_frame(cx);
            let width = window.find("project-thread-sidebar").bounds().size.width.as_f32();
            assert!(
                (width - expected).abs() < 1.,
                "{window_width}px window: peek opened at {width}px, expected {expected}px"
            );
            assert_eq!(
                view.read(cx).pane_layout.sidebar_width.to_bits(),
                super::super::MIN_PANE_WIDTH.to_bits(),
                "the saved width stays untouched"
            );
        })
        .unwrap();
    }
}

/// Leaving Zen puts the rail under a resting pointer. That is not a request
/// for the preview; a real move onto Home still is.
#[gpui_kit::test]
fn leaving_zen_does_not_open_the_peek_under_a_resting_pointer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    seed_titled_thread(&view, cx);
    view.update(cx, |view, _| view.pane_layout.sidebar_open = false);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.hover("nav-home", cx);
        view.update(cx, |view, cx| {
            view.toggle_zen_mode(window, cx);
        });
        window.render_frame(cx);
        view.update(cx, |view, cx| {
            view.toggle_zen_mode(window, cx);
        });
        window.render_frame(cx);
        window.hover("nav-home", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).pane_layout.navigation_peek, "a pointer that did not move opens nothing");
        window.hover("message-composer-frame", cx);
        window.render_frame(cx);
        window.hover("nav-home", cx);
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.navigation_peek, "hovering Home still previews the sidebar");
    })
    .unwrap();
}

/// Many projects never push the threads out of the sidebar, and the open
/// project stays listed even when it ranks low.
#[gpui_kit::test]
fn threads_keep_their_room_beside_many_projects(cx: &mut TestAppContext) {
    for font_size in [16., 24.] {
        let (window, view) = open_desktop_sized(cx, 1280., 900.);
        cx.update(|cx| Theme::update(cx, |theme| theme.font_size = px(font_size)));
        view.update(cx, |view, cx| {
            view.preferences.recent_workspaces = (0..8).map(|index| format!("/ws/{index}")).collect();
            view.workspace = Some("/ws/6".into());
            view.session_list.sessions = (0..5)
                .map(|index| vtcode_desktop_protocol::SessionSummary {
                    session_id: format!("thread-{index}"),
                    title: Some(format!("Thread {index}")),
                    workspace: "/ws/6".into(),
                    completed: false,
                    resumable: true,
                    size_bytes: 0,
                    updated_at: None,
                    needs_attention: None,
                })
                .collect();
            cx.notify();
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let listed = |window: &gpui_kit::Window, index: usize| {
                window
                    .try_find(opaque_path_element_id("workspace", &format!("/ws/{index}")))
                    .is_some()
            };
            assert!(listed(window, 0) && listed(window, 1), "the most recent projects lead");
            assert!(listed(window, 6), "the open project is always listed");
            assert!(!listed(window, 2) && !listed(window, 7), "the rest wait behind the more control");
            let list = window.find("session-list").bounds();
            let row = window.find("session-row-thread-0").bounds();
            assert!(list.size.height >= row.size.height * 3., "{font_size}px font: list {list:?}, row {row:?}");

            window.click("more-projects", cx);
            window.render_frame(cx);
            assert_eq!(
                view.read(cx).workspace_selection.workspace_picker_popover,
                Some(WorkspacePickerSurface::SidebarProjects)
            );
            let hidden = opaque_path_element_id("recent-workspace-popover", "/ws/7");
            assert!(window.try_find(hidden).is_some(), "the picker lists every project");
            window.press("escape", cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, None);
        })
        .unwrap();
    }
}

/// An empty thread list says so, and says something else while it loads.
#[gpui_kit::test]
fn an_empty_thread_list_explains_itself(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        view.workspace = Some(std::env::temp_dir());
        view.backend = Some(BackendHandle { commands });
        view.session_list.sessions.clear();
        view.session_list.session_list_received = false;
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("thread-list-loading").is_some());
        assert!(window.try_find("thread-list-empty").is_none());

        view.update(cx, |view, _| view.session_list.session_list_received = true);
        window.render_frame(cx);
        assert!(window.try_find("thread-list-loading").is_none());
        assert!(window.try_find("thread-list-empty").is_some());

        // A failed or rejected list is neither loading nor known to be empty.
        let invalid =
            serde_json::json!([{"session_id": " ", "workspace": "/ws", "completed": false, "resumable": true}]);
        for (result, error) in [(None, Some("service error".to_owned())), (Some(invalid), None)] {
            view.update(cx, |view, cx| {
                view.session_list.session_list_received = false;
                view.session_list.session_list_failed = false;
                view.handle_backend_event(
                    BackendEvent::Response {
                        method: vtcode_desktop_protocol::method::SESSION_LIST.into(),
                        result,
                        error,
                    },
                    cx,
                );
                assert!(view.error.is_some());
            });
            window.render_frame(cx);
            assert!(window.try_find("thread-list-loading").is_none());
            assert!(window.try_find("thread-list-empty").is_none());
        }
    })
    .unwrap();
}

/// Settings rows stay readable on a wide display, Configuration included: its
/// groups live in the navigation, so its rows need no extra columns.
#[gpui_kit::test]
fn every_settings_page_shares_one_capped_column(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1800., 900.);
    cx.update_window(window, |_, window, cx| {
        let cap = crate::desktop::themes::layout::settings::PAGE_MAX_WIDTH.0 * window.rem_size().as_f32();
        view.update(cx, |view, cx| {
            view.open_settings(window, cx);
            view.select_settings_tab(SettingsTab::Appearance);
        });
        window.render_frame(cx);
        let column = window.find("settings-page-column").bounds();
        let width = column.size.width.as_f32();
        assert!((width - cap).abs() < 1., "capped page is {width}px, cap {cap}px");
        assert!(window.find("settings-panel").bounds().size.width.as_f32() > cap, "the panel stays full width");

        view.update(cx, |view, cx| {
            view.config_page.config_page_open = true;
            cx.notify();
        });
        window.render_frame(cx);
        let configuration = window.find("settings-page-column").bounds();
        assert_eq!(configuration.size.width, column.size.width);
        // The other pages scroll as a whole, so their column centers inside a
        // scrollbar gutter; half of it is the most the two may differ.
        assert!((configuration.left() - column.left()).abs() <= px(8.), "{configuration:?} {column:?}");
    })
    .unwrap();
}
