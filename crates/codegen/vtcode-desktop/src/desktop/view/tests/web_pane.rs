//! Browser tab around the page. WebKit does not run here, so page events are
//! fed in by hand; `desktop::browser` is checked against the real thing.

use super::super::SidePaneTab;
use super::super::web_pane_state::{CookieScope, KeepCookies, WebNotice};
use super::*;
use crate::desktop::browser::{LoadFailure, PageEvent, PageStatus, Refusal};
use vtcode_browser_policy::PageUrl;

fn url(address: &str) -> PageUrl {
    PageUrl::parse(address).unwrap()
}

fn open_browser(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<DesktopView>) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_side_pane_tab(SidePaneTab::Browser, window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    (window, view)
}

fn show(view: &Entity<DesktopView>, status: PageStatus, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    view.update(cx, |view, cx| view.apply_page_status(status, window, cx));
    window.render_frame(cx);
}

fn shown_address(view: &Entity<DesktopView>, cx: &gpui_kit::App) -> String {
    view.read(cx).web_pane.address.read(cx).value().to_string()
}

#[gpui_kit::test]
fn opening_or_restoring_the_tab_loads_nothing(cx: &mut TestAppContext) {
    let (window, view) = open_browser(cx);
    cx.update_window(window, |_, window, cx| {
        assert!(window.find("web-empty").visible());
        let pane = &view.read(cx).web_pane;
        assert!(pane.starting.is_none() && pane.live.is_none() && pane.requested.is_none());
        assert!(pane.address.focus_handle(cx).is_focused(window), "ready for an address");
        assert!(view.read(cx).side_pane_contains_focus(window, cx));
    })
    .unwrap();
}

/// Press Enter on `text`, then draw the answer.
fn go_to(window: AnyWindowHandle, view: &Entity<DesktopView>, text: &str, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        let address = view.read(cx).web_pane.address.clone();
        address.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        window.press("enter", cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
}

#[gpui_kit::test]
fn a_typed_address_opens_and_a_forbidden_one_explains_why(cx: &mut TestAppContext) {
    let (window, view) = open_browser(cx);
    go_to(window, &view, "192.168.1.1", cx);
    cx.update_window(window, |_, window, cx| {
        assert!(window.find("web-notice").visible());
        assert!(window.try_find("web-retry").is_none(), "trying again cannot help");
        assert!(!view.read(cx).web_pane.loading());
    })
    .unwrap();
    go_to(window, &view, "localhost:3000", cx);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("web-notice").is_none());
        assert!(window.find("web-loading").visible());
        assert_eq!(view.read(cx).web_pane.requested, Some(url("http://localhost:3000/")));
        window.click("web-reload", cx);
        assert!(!view.read(cx).web_pane.loading(), "the button stops a load");
    })
    .unwrap();
}

/// A page still loading must not put its address over the content of another.
#[gpui_kit::test]
fn the_address_names_the_page_on_screen(cx: &mut TestAppContext) {
    let (window, view) = open_browser(cx);
    cx.update_window(window, |_, window, cx| {
        view.read(cx).side_pane.content_focus.clone().focus(window, cx);
        let first = PageStatus {
            url: Some(url("https://a.example.com/")),
            ..PageStatus::default()
        };
        show(&view, first.clone(), window, cx);
        assert_eq!(shown_address(&view, cx), "https://a.example.com/");
        view.update(cx, |view, cx| {
            view.web_pane.requested = Some(url("https://b.example.com/"));
            view.show_web_address(window, cx);
        });
        assert_eq!(shown_address(&view, cx), "https://a.example.com/");

        // What the user is typing is theirs.
        let address = view.read(cx).web_pane.address.clone();
        address.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_value("half typed", window, cx);
        });
        show(&view, PageStatus { title: "New".into(), ..first }, window, cx);
        assert_eq!(shown_address(&view, cx), "half typed");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_failure_stays_until_another_page_shows(cx: &mut TestAppContext) {
    let (window, view) = open_browser(cx);
    cx.update_window(window, |_, window, cx| {
        for (event, retry) in [
            (PageEvent::Failed(LoadFailure::Offline), true),
            (PageEvent::Crashed, true),
            (PageEvent::Refused(Refusal::Download), false),
        ] {
            view.update(cx, |view, cx| view.apply_page_event(event, window, cx));
            window.render_frame(cx);
            assert!(window.find("web-notice").visible(), "{event:?}");
            assert_eq!(window.try_find("web-retry").is_some(), retry, "{event:?}");
        }
        let shown = PageStatus {
            url: Some(url("https://example.com/")),
            ..PageStatus::default()
        };
        show(&view, shown, window, cx);
        assert!(window.try_find("web-notice").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn closing_the_tab_ends_the_page(cx: &mut TestAppContext) {
    let (window, view) = open_browser(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_web_link("https://example.com/", window, cx);
            assert!(view.web_pane.loading());
            view.apply_page_event(PageEvent::Crashed, window, cx);
            view.close_side_pane_tab(&SidePaneTab::Browser, window, cx);
            let pane = &view.web_pane;
            assert!(!pane.loading() && pane.requested.is_none() && pane.notice.is_none());
        });
    })
    .unwrap();
}

/// With cookies per session, the first message gives the page another store.
#[gpui_kit::test]
fn the_first_message_keeps_the_page_open(cx: &mut TestAppContext) {
    let (window, view) = open_browser(cx);
    let create = |id: &str, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        view.update(cx, |view, cx| {
            let result = json!({
                "sessionId": id, "title": null, "workspace": "/workspace", "completed": false, "resumable": true,
            });
            let method = vtcode_desktop_protocol::method::SESSION_CREATE.into();
            view.event_tx
                .try_send(BackendEvent::Response { method, result: Some(result), error: None })
                .unwrap();
            let _batch_full = view.drain_events(window, cx);
        });
    };
    let own_store = |id: &str| Some(CookieScope::Named(format!("session:{id}")));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.preferences.browser_cookies = Some(KeepCookies::PerSession.id().into());
            view.open_web_link("https://example.com/", window, cx);
            assert_eq!(view.web_pane.scope, Some(CookieScope::Memory));
        });
        create("new", window, cx);
        window.render_frame(cx);
        let pane = &view.read(cx).web_pane;
        assert_eq!(pane.requested, Some(url("https://example.com/")));
        assert_eq!(pane.scope, own_store("new"));

        // The page of one session never moves to another.
        create("other", window, cx);
        window.render_frame(cx);
        let pane = &view.read(cx).web_pane;
        assert!(pane.requested.is_none() && !pane.loading());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_link_the_browser_may_not_show_opens_outside(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_web_link("http://192.168.1.1/", window, cx));
        assert!(!view.read(cx).side_pane.tabs.contains(&SidePaneTab::Browser));
    })
    .unwrap();
    assert_eq!(cx.opened_url().as_deref(), Some("http://192.168.1.1/"));
}

#[test]
fn each_cookie_choice_keeps_only_what_it_says() {
    let named = |name: &str| CookieScope::Named(name.to_owned());
    assert_eq!(KeepCookies::UntilQuit.scope(Some("a")), CookieScope::Memory);
    assert_eq!(KeepCookies::PerSession.scope(Some("a")), named("session:a"));
    assert_eq!(KeepCookies::PerSession.scope(None), CookieScope::Memory, "no thread yet, nothing on disk");
    assert_eq!(KeepCookies::Shared.scope(Some("a")), named("shared"));
    for choice in KeepCookies::ALL {
        assert_eq!(KeepCookies::from_saved(Some(choice.id())), choice);
    }
    for unknown in [None, Some("forever")] {
        assert_eq!(KeepCookies::from_saved(unknown), KeepCookies::UntilQuit);
    }
    assert!(!WebNotice::Refused(Refusal::Upload).can_retry());
}
