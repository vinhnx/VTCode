//! Process entry: startup sequencing and main-window activation.

use super::*;

pub(crate) fn run(startup_link: Option<protocol::handoff_url::HandoffLink>) {
    let prefs_phase = vtcode_commons::startup_trace::phase_started();
    let preferences = preferences::Preferences::load();
    // GPUI caches AppleFontSmoothing on first paint, so write it before any window.
    preferences::apply_font_smoothing(&preferences);
    crate::desktop::localization::initialize(preferences.ui_language());
    vtcode_commons::startup_trace::record_phase("desktop_preferences_and_localization", prefs_phase);
    let inbox: SharedUrlInbox = Rc::new(RefCell::new(UrlInbox::default()));
    let inbox_events = inbox.clone();
    let application = gpui_kit::application().with_assets(crate::desktop::assets::DesktopAssets);
    // `vtcode://` delivery to the running app (CLI `/desktop` fast path).
    // The callback runs on the main thread without app access, so it only
    // touches the inbox; dispatch happens through `AsyncApp` once init ran.
    let _application = application.on_reopen(show_main_window).on_open_urls(move |urls| {
        let ready = {
            let mut inbox = inbox_events.borrow_mut();
            for url in &urls {
                inbox.push_url(url);
            }
            inbox.take_ready()
        };
        if let Some((app, links, settings_links)) = ready {
            app.update(|cx| {
                dispatch_handoff_links(cx, links);
                dispatch_settings_links(cx, settings_links);
            });
        }
    });
    application.run(move |cx: &mut App| {
        #[cfg(feature = "frame-metrics")]
        crate::desktop::frame_metrics::initialize();
        let kit_phase = vtcode_commons::startup_trace::phase_started();
        gpui_kit::init(cx);
        vtcode_commons::startup_trace::record_phase("desktop_kit_init", kit_phase);
        let chrome_phase = vtcode_commons::startup_trace::phase_started();
        crate::desktop::notifications::initialize(cx);
        init_keybindings(cx, &preferences);
        menu_bar::init_native_menus(cx);
        if preferences.show_in_menu_bar && !menu_bar::set_enabled(true, cx) {
            vtcode_commons::diagnostics::stderr(format_args!("failed to create the macOS menu bar item"));
        }
        vtcode_commons::startup_trace::record_phase("desktop_chrome", chrome_phase);
        inbox.borrow_mut().set_app(cx.to_async());
        let window_phase = vtcode_commons::startup_trace::phase_started();
        let inbox_drain = inbox.clone();
        open_or_activate_main_window(cx, Some(preferences), startup_link, move |result, cx| {
            match result {
                Ok(_) => {
                    // The window (and its global) exists now: drain URLs that
                    // arrived before init finished on a cold launch.
                    let (links, settings_links) = inbox_drain.borrow_mut().take_pending();
                    if !links.is_empty() {
                        dispatch_handoff_links(cx, links);
                    }
                    if !settings_links.is_empty() {
                        dispatch_settings_links(cx, settings_links);
                    }
                }
                Err(error) => {
                    vtcode_commons::diagnostics::stderr(format_args!("failed to open VT Code Desktop window: {error}"));
                }
            }
        });
        vtcode_commons::startup_trace::record_phase("desktop_window_open", window_phase);
        // Async milestones print individually; welcome launches may never reach session-ready.
        vtcode_commons::startup_trace::emit_summary();
    });
}

/// In-flight cold-open coordination. Kit 1.0 window creation is async, so
/// two calls before the first lands (a dock reopen racing a `vtcode://`
/// handoff on cold launch) would otherwise open duplicate windows; later
/// callers queue here and share the first open's outcome.
type OpenCallback = Box<dyn FnOnce(anyhow::Result<gpui_kit::AnyWindowHandle>, &mut App)>;

struct MainWindowOpening {
    opening: bool,
    waiters: Vec<OpenCallback>,
}

impl gpui_kit::Global for MainWindowOpening {}

/// Reopening must preserve an existing window's draft, session, and backend.
///
/// Kit 1.0's `open_window` is asynchronous, so the cold path completes in a
/// spawned task; `on_opened` receives the outcome either way (synchronously
/// when a window already exists).
pub(crate) fn open_or_activate_main_window(
    cx: &mut App,
    preferences: Option<preferences::Preferences>,
    startup_link: Option<protocol::handoff_url::HandoffLink>,
    on_opened: impl FnOnce(anyhow::Result<gpui_kit::AnyWindowHandle>, &mut App) + 'static,
) {
    // A dock/Finder reopen should return to the user's focused workspace when
    // multiple windows exist; keep the first-window fallback for the current
    // single-window lifecycle when the platform has no active window.
    if let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) {
        let result = window.update(cx, |_, window, _| window.activate_window()).map(|_| window);
        if result.is_ok() {
            cx.activate(true);
        }
        on_opened(result, cx);
        return;
    }
    // A cold open is already in flight: queue behind it instead of opening
    // a duplicate window; the completing task answers every waiter.
    if !cx.has_global::<MainWindowOpening>() {
        cx.set_global(MainWindowOpening { opening: false, waiters: Vec::new() });
    }
    let opening = cx.global_mut::<MainWindowOpening>();
    if opening.opening {
        opening.waiters.push(Box::new(on_opened));
        return;
    }
    opening.opening = true;
    // A saved preference wins; otherwise follow the OS appearance so a fresh
    // launch opens Noir in dark mode and Vitesse Light in light mode.
    let preferences = preferences.unwrap_or_else(preferences::Preferences::load);
    let start_mode = ThemeMode::from(cx.window_appearance());
    let start_theme = preferences
        .theme
        .clone()
        .unwrap_or_else(|| themes::default_id(start_mode).to_string());
    let start_maximized = preferences.window_maximized();
    let translucent = preferences.translucent_sidebar && !reduced_transparency_requested();
    let mut options = desktop_window_options(translucent);
    // A maximized launch fills the main screen's visible frame explicitly:
    // AppKit `zoom:` targets the content-derived standard frame (GPUI sets
    // no standard-frame delegate), which leaves gaps and never satisfies
    // `is_maximized`, so the bounds observer would persist windowed and
    // regress the next launch. Zoom stays as the fallback when the probe
    // fails (nil screen, off-main-thread, degenerate frame).
    let mut zoom_after_open = false;
    if start_maximized {
        if let Some(bounds) = main_screen_visible_bounds() {
            options.window_bounds = Some(WindowBounds::Windowed(bounds));
        } else {
            zoom_after_open = true;
        }
    }
    let open = gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title(app::NAME);
        let (theme_mode, start_theme) = prefs::apply_initial_theme(&preferences, &start_theme, window, cx);
        let view = cx.new(|cx| DesktopView::new_with_preferences(window, cx, theme_mode, start_theme, preferences));
        view.update(cx, |view, cx| view.apply_loaded_preferences(cx));
        view
    });
    cx.spawn(async move |cx| {
        let result = open.await.and_then(|(window, view)| {
            cx.update(|cx| -> anyhow::Result<gpui_kit::AnyWindowHandle> {
                #[cfg(feature = "frame-metrics")]
                crate::desktop::frame_metrics::start_window_logger(window, cx);
                window.update(cx, |_, window, cx| {
                    DesktopView::apply_sidebar_background(view.read(cx).effective_translucent_sidebar(), window, cx);
                    let quit_view = view.clone();
                    window.on_window_should_close(cx, move |window, cx| {
                        if menu_bar::should_hide(cx) {
                            // Hide-to-menu-bar is not a quit: never guarded.
                            menu_bar::hide(cx);
                            false
                        } else {
                            // Veto the close; the quit guard owns the
                            // assessment and removes the window only on
                            // an idle answer or explicit confirmation.
                            quit_view.update(cx, |view, cx| {
                                view.request_app_quit(quit_confirm::QuitOrigin::Window, window, cx);
                            });
                            false
                        }
                    });
                })?;
                if zoom_after_open {
                    // Fallback when the visible-frame probe failed: macOS ignores
                    // WindowBounds::Maximized at creation, so zoom after opening to
                    // reach the native zoomed state the Zoom menu toggles. The
                    // headless test platform leaves zoom unimplemented.
                    #[cfg(not(test))]
                    window.update(cx, |_, window, _| window.zoom_window())?;
                }
                // A CLI handoff (`/desktop`) selects its workspace and loads its thread
                // through pending navigation; otherwise reopen the most recent workspace.
                // An unreadable handoff workspace stays on welcome with the standard
                // notice instead of falling back: opening a different directory than the
                // requested one would silently land the user in the wrong workspace.
                if let Some(link) = startup_link {
                    view.update(cx, |view, cx| view.select_startup_handoff(link, cx));
                } else {
                    let last_workspace = view.read(cx).preferences.recent_workspaces.first().map(PathBuf::from);
                    if let Some(path) = last_workspace {
                        view.update(cx, |view, cx| view.select_workspace_on_startup(path, cx));
                    }
                }
                view.update(cx, |view, cx| {
                    view.start_event_drain(cx);
                    view.start_goal_ticker(cx);
                    view.start_shimmer_ticker(cx);
                    view.start_login_item_reconciliation(cx);
                });
                cx.activate(true);
                Ok(window)
            })
        });
        cx.update(|cx| {
            let waiters = {
                let opening = cx.global_mut::<MainWindowOpening>();
                opening.opening = false;
                std::mem::take(&mut opening.waiters)
            };
            match result {
                Ok(window) => {
                    on_opened(Ok(window), cx);
                    for waiter in waiters {
                        waiter(Ok(window), cx);
                    }
                }
                Err(error) => {
                    let message = format!("{error:#}");
                    on_opened(Err(error), cx);
                    for waiter in waiters {
                        waiter(Err(anyhow::anyhow!(message.clone())), cx);
                    }
                }
            }
        });
    })
    .detach();
}
