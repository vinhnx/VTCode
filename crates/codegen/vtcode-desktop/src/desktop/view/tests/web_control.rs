//! The agent's hold on the page, and the small window. WebKit does not run
//! here, so nothing is clicked in a page; `browser::hands` is checked against
//! the real thing.

use std::time::Duration;

use super::super::SidePaneTab;
use super::super::web_float::FloatCorner;
use super::*;
use crate::desktop::browser::{PageEvent, PageStatus, Refusal};
use vtcode_browser_policy::{PageUrl, PageUrlError};
use vtcode_desktop_protocol::browser::{
    BrowserAction, BrowserButton, BrowserOperation, BrowserOutcome, BrowserRefusal,
};
use vtcode_desktop_protocol::browser::{BrowserReply, BrowserRequest};
use vtcode_desktop_protocol::method;

type Requests = tokio::sync::mpsc::Receiver<BackendCommand>;

const SITE: &str = "https://example.com";

struct Desk {
    window: AnyWindowHandle,
    view: Entity<DesktopView>,
    requests: Requests,
}

impl Desk {
    /// A running turn, with a page of `SITE` the user opened earlier.
    fn open(cx: &mut TestAppContext) -> Self {
        Self::open_sized(cx, 1280.)
    }

    fn open_sized(cx: &mut TestAppContext, width: f32) -> Self {
        let (window, view) = open_desktop_sized(cx, width, 900.);
        let (commands, requests) = tokio::sync::mpsc::channel(16);
        view.update(cx, |view, _| {
            view.backend = Some(BackendHandle { commands });
            view.workspace = Some(std::env::temp_dir());
            view.selected_session_id = Some("thread-a".into());
            view.session_list.open_tabs = vec!["thread-a".into()];
            view.running = true;
            view.turn_lifecycle.active_turn_id = Some("turn-1".into());
            view.web_pane.status = PageStatus {
                url: Some(PageUrl::parse(SITE).unwrap()),
                ..PageStatus::default()
            };
        });
        let desk = Self { window, view, requests };
        desk.render(cx);
        desk
    }

    fn render(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
    }

    fn click(&self, id: &'static str, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.click(id, cx);
            window.render_frame(cx);
        })
        .unwrap();
    }

    fn shows(&self, id: &'static str, cx: &mut TestAppContext) -> bool {
        self.render(cx);
        cx.update_window(self.window, |_, window, _| window.try_find(id).is_some())
            .unwrap()
    }

    fn send(&self, control: &str, turn: &str, operation: BrowserOperation, cx: &mut TestAppContext) {
        let request = BrowserRequest {
            session_id: "thread-a".into(),
            turn_id: turn.into(),
            request_id: "request-1".into(),
            control_id: control.into(),
            operation,
        };
        cx.update_window(self.window, |_, window, cx| {
            self.view
                .update(cx, |view, cx| view.handle_browser_request(request, window, cx));
        })
        .unwrap();
        self.render(cx);
    }

    fn answer(&mut self) -> Option<BrowserOutcome> {
        while let Ok(BackendCommand::Request { method, params }) = self.requests.try_recv() {
            if method == method::BROWSER_RESPOND {
                let reply: BrowserReply = serde_json::from_value(params).unwrap();
                assert_eq!((reply.session_id.as_str(), reply.request_id.as_str()), ("thread-a", "request-1"));
                return Some(reply.outcome);
            }
        }
        None
    }

    fn ask(&mut self, control: &str, operation: BrowserOperation, cx: &mut TestAppContext) -> BrowserOutcome {
        self.send(control, "turn-1", operation, cx);
        self.answer().expect("an answer")
    }

    /// Control that the agent has used, so it is visible.
    fn give_control(&mut self, cx: &mut TestAppContext) {
        assert_eq!(self.ask("control-1", begin(None), cx), BrowserOutcome::Page { origin: SITE.into() });
        // Without a page nothing can be clicked, but it counts as use.
        self.send("control-1", "turn-1", act(), cx);
        cx.run_until_parked();
        assert_eq!(self.answer(), Some(refused(BrowserRefusal::NoPage)));
        assert!(self.has_control(cx));
        self.render(cx);
    }

    /// The same after the user closed the page.
    fn give_control_again(&mut self, cx: &mut TestAppContext) {
        self.view.update(cx, |view, _| {
            view.web_pane.status.url = Some(PageUrl::parse(SITE).unwrap());
        });
        self.give_control(cx);
    }

    fn has_control(&self, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| self.view.read(cx).agent_has_page())
    }
}

fn begin(url: Option<&str>) -> BrowserOperation {
    BrowserOperation::Begin { url: url.map(Into::into) }
}

fn act() -> BrowserOperation {
    BrowserOperation::Act {
        origin: SITE.into(),
        action: BrowserAction::Type { text: "hello".into() },
    }
}

fn refused(reason: BrowserRefusal) -> BrowserOutcome {
    BrowserOutcome::Refused { reason }
}

#[gpui_kit::test]
fn beginning_names_the_site_and_takes_nothing(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    assert_eq!(
        desk.ask("control-1", begin(Some("https://shop.example.org/cart?id=1")), cx),
        BrowserOutcome::Page { origin: "https://shop.example.org".into() }
    );
    cx.update(|cx| assert!(desk.view.read(cx).web_pane.requested.is_none(), "nothing loads before approval"));
    assert!(!desk.has_control(cx));
    assert!(!desk.shows("web-float", cx), "the user has not approved anything yet");

    for address in [
        "http://192.168.1.1/",
        "file:///etc/passwd",
        "https://user:pw@example.com/",
    ] {
        assert_eq!(desk.ask("control-2", begin(Some(address)), cx), refused(BrowserRefusal::Address), "{address}");
    }
}

#[gpui_kit::test]
fn beginning_without_an_address_needs_a_page(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.view.update(cx, |view, _| view.web_pane.status = PageStatus::default());
    assert_eq!(desk.ask("control-1", begin(None), cx), refused(BrowserRefusal::NoPage));
}

#[gpui_kit::test]
fn only_the_turn_on_screen_can_use_the_page(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.send("control-1", "turn-0", begin(None), cx);
    assert_eq!(desk.answer(), Some(refused(BrowserRefusal::ControlEnded)), "an older turn");
    assert_eq!(desk.ask("control-9", act(), cx), refused(BrowserRefusal::ControlEnded), "never began");

    desk.give_control(cx);
    assert_eq!(desk.ask("control-9", act(), cx), refused(BrowserRefusal::ControlEnded), "another id");
    desk.view
        .update(cx, |view, _| view.selected_session_id = Some("thread-b".into()));
    assert_eq!(desk.ask("control-1", act(), cx), refused(BrowserRefusal::ControlEnded), "another thread shows");
    desk.view
        .update(cx, |view, _| view.selected_session_id = Some("thread-a".into()));
    assert_eq!(desk.ask("control-1", act(), cx), refused(BrowserRefusal::ControlEnded), "it does not come back");
}

#[gpui_kit::test]
fn a_finished_turn_ends_control_without_a_word_from_the_service(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.give_control(cx);
    desk.view.update(cx, |view, cx| {
        view.running = false;
        cx.notify();
    });
    desk.render(cx);
    assert!(!desk.has_control(cx));
    assert!(desk.shows("web-float", cx), "the result stays on screen");
    assert!(!desk.shows("web-float-stop", cx));
}

#[gpui_kit::test]
fn a_page_that_never_loads_is_reported(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    let _page = desk.ask("control-1", begin(Some(SITE)), cx);
    desk.send("control-1", "turn-1", BrowserOperation::Navigate { url: format!("{SITE}/a") }, cx);
    cx.run_until_parked();
    assert_eq!(desk.answer(), None, "still loading");
    assert!(desk.shows("web-float", cx), "the page shows while the agent has it");
    // One at a time.
    assert_eq!(desk.ask("control-1", act(), cx), refused(BrowserRefusal::Failed));
    for _ in 0..620 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
    assert_eq!(desk.answer(), Some(refused(BrowserRefusal::LoadFailed)));
}

#[gpui_kit::test]
fn stop_ends_control_before_the_service_answers(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.give_control(cx);
    desk.send("control-1", "turn-1", BrowserOperation::Navigate { url: SITE.into() }, cx);
    desk.click("web-float-stop", cx);
    assert!(!desk.has_control(cx));
    cx.update(|cx| assert!(desk.view.read(cx).turn_lifecycle.cancel_requested));
    // The load that was running notices at its next step.
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(desk.answer(), Some(refused(BrowserRefusal::ControlEnded)));
}

#[gpui_kit::test]
fn what_the_user_does_with_the_page_ends_control(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    for action in ["input", "address", "link", "close"] {
        desk.give_control(cx);
        cx.update_window(desk.window, |_, window, cx| {
            desk.view.update(cx, |view, cx| match action {
                "input" => view.apply_page_event(PageEvent::UserInput, window, cx),
                "address" => {
                    let address = view.web_pane.address.clone();
                    address.update(cx, |input, cx| input.set_value(SITE, window, cx));
                    view.open_typed_address(window, cx);
                }
                "link" => view.open_web_link(&format!("{SITE}/b"), window, cx),
                _ => view.web_pane.close(),
            });
        })
        .unwrap();
        assert!(!desk.has_control(cx), "{action}");
        assert_eq!(desk.ask("control-1", act(), cx), refused(BrowserRefusal::ControlEnded), "{action}");
        desk.view.update(cx, |view, _| {
            view.web_pane.status.url = Some(PageUrl::parse(SITE).unwrap());
        });
        let _told = desk.ask("control-2", begin(None), cx);
    }
}

/// The agent may be thinking when the user takes the page, and then start
/// another task in the same turn.
#[gpui_kit::test]
fn a_page_the_user_took_back_is_not_handed_over_again_unasked(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.give_control(cx);
    let take = |desk: &Desk, cx: &mut TestAppContext| {
        cx.update_window(desk.window, |_, window, cx| {
            desk.view
                .update(cx, |view, cx| view.apply_page_event(PageEvent::UserInput, window, cx));
        })
        .unwrap();
    };
    take(&desk, cx);
    assert_eq!(desk.ask("control-2", begin(None), cx), refused(BrowserRefusal::ControlEnded));
    // The service forgot its approvals now, so this one asks the user.
    assert_eq!(desk.ask("control-3", begin(None), cx), BrowserOutcome::Page { origin: SITE.into() });

    // The agent also hears of it by itself, but its task may end for another
    // reason, which keeps the approvals.
    desk.give_control(cx);
    take(&desk, cx);
    assert_eq!(desk.ask("control-1", BrowserOperation::Expand, cx), refused(BrowserRefusal::ControlEnded));
    assert_eq!(desk.ask("control-2", begin(None), cx), refused(BrowserRefusal::ControlEnded));
    assert_eq!(desk.ask("control-3", begin(None), cx), BrowserOutcome::Page { origin: SITE.into() });

    // Input while the agent does not have the page changes nothing.
    take(&desk, cx);
    assert_eq!(desk.ask("control-3", begin(None), cx), BrowserOutcome::Page { origin: SITE.into() });

    // Closing the page counts too, and a new turn starts clean.
    desk.give_control(cx);
    desk.click("web-float-close", cx);
    assert_eq!(desk.ask("control-2", begin(Some(SITE)), cx), refused(BrowserRefusal::ControlEnded));
    desk.give_control_again(cx);
    take(&desk, cx);
    desk.view
        .update(cx, |view, _| view.turn_lifecycle.active_turn_id = Some("turn-2".into()));
    desk.send("control-4", "turn-2", begin(None), cx);
    assert_eq!(desk.answer(), Some(BrowserOutcome::Page { origin: SITE.into() }));
}

/// The user takes the page while the agent's last action is being finished.
#[gpui_kit::test]
fn an_action_the_user_interrupted_is_not_reported_as_done(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.give_control(cx);
    // This action finishes without looking at the page again.
    let action = BrowserAction::Click {
        at: None,
        button: BrowserButton::Left,
        count: 0,
        modifiers: Vec::new(),
    };
    desk.send("control-1", "turn-1", BrowserOperation::Act { origin: SITE.into(), action }, cx);
    cx.update_window(desk.window, |_, window, cx| {
        desk.view
            .update(cx, |view, cx| view.apply_page_event(PageEvent::UserInput, window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(desk.answer(), Some(refused(BrowserRefusal::ControlEnded)));
    assert_eq!(desk.ask("control-2", begin(None), cx), refused(BrowserRefusal::ControlEnded));
}

#[gpui_kit::test]
fn only_the_pages_own_refusal_fails_its_load(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    let _page = desk.ask("control-1", begin(Some(SITE)), cx);
    desk.send("control-1", "turn-1", BrowserOperation::Navigate { url: format!("{SITE}/a") }, cx);
    cx.run_until_parked();
    let (window, view) = (desk.window, desk.view.clone());
    let happen = |event, cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.apply_page_event(event, window, cx));
        })
        .unwrap();
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    };
    let refusal = Refusal::Address(PageUrlError::Scheme);
    happen(PageEvent::FrameRefused(refusal), cx);
    cx.update(|cx| assert!(desk.view.read(cx).web_pane.notice.is_some(), "the user still hears of it"));
    assert_eq!(desk.answer(), None, "still loading");
    happen(PageEvent::Refused(refusal), cx);
    assert_eq!(desk.answer(), Some(refused(BrowserRefusal::Address)));
}

#[gpui_kit::test]
fn a_dialog_over_the_page_ends_control(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.give_control(cx);
    desk.view.update(cx, |view, _| view.about_panel.about_open = true);
    assert_eq!(desk.ask("control-1", act(), cx), refused(BrowserRefusal::ControlEnded));
    assert!(!desk.has_control(cx));
    assert_eq!(desk.ask("control-2", begin(None), cx), refused(BrowserRefusal::ControlEnded));
}

#[gpui_kit::test]
fn the_page_moves_between_the_side_pane_and_the_small_window(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.give_control(cx);
    assert!(desk.shows("web-float", cx));
    desk.click("web-float-cover", cx);
    assert!(!desk.shows("web-float", cx), "a click makes it large");
    assert!(desk.shows("web-stop-agent", cx), "Stop moves along");
    assert!(desk.has_control(cx), "looking closer does not end control");

    // Another tab hides the page, so it becomes small by itself.
    cx.update_window(desk.window, |_, window, cx| {
        desk.view
            .update(cx, |view, cx| view.open_side_pane_tab(SidePaneTab::Changes, window, cx));
    })
    .unwrap();
    assert!(desk.shows("web-float", cx));
    assert!(desk.has_control(cx));
}

#[gpui_kit::test]
fn the_agent_can_ask_for_the_side_pane_and_never_takes_the_keyboard(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.give_control(cx);
    cx.update_window(desk.window, |_, window, cx| {
        desk.view.update(cx, |view, cx| view.focus_composer(window, cx));
    })
    .unwrap();
    assert_eq!(desk.ask("control-1", BrowserOperation::Expand, cx), BrowserOutcome::Done);
    assert!(!desk.shows("web-float", cx));
    let composer_focused = |desk: &Desk, cx: &mut TestAppContext| {
        cx.update_window(desk.window, |_, window, cx| {
            desk.view.read(cx).composer_panel.composer.focus_handle(cx).is_focused(window)
        })
        .unwrap()
    };
    assert!(composer_focused(&desk, cx));

    // The user makes it small, and that holds for this turn.
    desk.click("web-minimize", cx);
    assert!(desk.shows("web-float", cx) && composer_focused(&desk, cx));
    assert_eq!(desk.ask("control-1", BrowserOperation::Expand, cx), BrowserOutcome::Done);
    assert!(desk.shows("web-float", cx));
}

#[gpui_kit::test]
fn the_agent_cannot_cover_the_conversation(cx: &mut TestAppContext) {
    let mut desk = Desk::open_sized(cx, 760.);
    desk.give_control(cx);
    assert_eq!(desk.ask("control-1", BrowserOperation::Expand, cx), BrowserOutcome::Done);
    assert!(desk.shows("web-float", cx), "the side pane would hide the conversation");
}

#[gpui_kit::test]
fn the_small_window_stays_over_other_screens_only_during_control(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.give_control(cx);
    cx.update_window(desk.window, |_, window, cx| {
        desk.view.update(cx, |view, cx| view.open_settings(window, cx));
    })
    .unwrap();
    assert!(desk.shows("web-float-stop", cx));
    desk.send("control-1", "turn-1", BrowserOperation::End, cx);
    assert!(!desk.shows("web-float", cx));
}

#[gpui_kit::test]
fn the_small_window_keeps_clear_of_the_composer_in_every_corner(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.give_control(cx);
    for corner in ["top-right", "top-left", "bottom-right", "bottom-left"] {
        desk.view.update(cx, |view, cx| {
            view.web_pane.corner = FloatCorner::from_saved(Some(corner));
            cx.notify();
        });
        desk.render(cx);
        desk.render(cx);
        cx.update_window(desk.window, |_, window, _| {
            let float = window.find("web-float").bounds();
            let composer = window.find("message-composer-frame").bounds();
            assert!(float.bottom() <= composer.top(), "{corner}: {float:?} {composer:?}");
            assert!(float.top() >= px(0.) && float.size.width <= px(360.), "{corner}: {float:?}");
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn closing_the_small_window_closes_the_page(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    desk.give_control(cx);
    desk.click("web-float-close", cx);
    assert!(!desk.has_control(cx) && !desk.shows("web-float", cx));
    cx.update(|cx| assert!(desk.view.read(cx).web_pane.status.url.is_none()));
}
