//! Agent control of the browser page: who has it, and how it ends.
//!
//! The service decides whether the agent may act on a site. This side checks
//! what only it knows, again before every single input: that the turn is still
//! the one on screen, that the user has not taken over, and which page is
//! showing. Anything unexpected ends control.

use super::*;
use crate::desktop::browser::{BrowserPage, PagePoint, PageRect, PointerButton};
use protocol::browser::{
    BrowserOperation, BrowserOutcome, BrowserPoint, BrowserRefusal, BrowserRegion, BrowserReply, BrowserRequest,
};
use vtcode_browser_policy::PageUrl;

mod steps;

pub(super) use steps::CURSOR_TRAVEL;
use steps::Steps;

/// Where the agent's pointer is. The drawing and the input both use this.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct AgentPointer {
    pub(super) at: PagePoint,
    /// Where it came from.
    pub(super) from: PagePoint,
    /// Counts moves, so each one is drawn once.
    pub(super) moves: usize,
    pub(super) clicks: usize,
}

/// The last full screenshot the agent got.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    /// Its size in pixels, which positions from the agent use.
    pixels: (u32, u32),
    /// Size of the page it shows, in points.
    page: (f64, f64),
}

impl Seen {
    fn point(self, at: BrowserPoint) -> Option<PagePoint> {
        let (width, height) = self.pixels;
        // The middle of the pixel, so rounding never leaves it.
        (at.x < width && at.y < height).then(|| PagePoint {
            x: (f64::from(at.x) + 0.5) * self.page.0 / f64::from(width),
            y: (f64::from(at.y) + 0.5) * self.page.1 / f64::from(height),
        })
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a float cast saturates, and the result is capped"
    )]
    fn pixel(self, at: PagePoint) -> BrowserPoint {
        let scaled =
            |at: f64, page: f64, pixels: u32| ((at / page * f64::from(pixels)) as u32).min(pixels.saturating_sub(1));
        BrowserPoint {
            x: scaled(at.x, self.page.0, self.pixels.0),
            y: scaled(at.y, self.page.1, self.pixels.1),
        }
    }

    fn rect(self, region: BrowserRegion) -> Option<PageRect> {
        let BrowserRegion { top_left, bottom_right } = region;
        let (width, height) = self.pixels;
        if bottom_right.x > width
            || bottom_right.y > height
            || top_left.x >= bottom_right.x
            || top_left.y >= bottom_right.y
        {
            return None;
        }
        let (x_scale, y_scale) = (self.page.0 / f64::from(width), self.page.1 / f64::from(height));
        Some(PageRect {
            x: f64::from(top_left.x) * x_scale,
            y: f64::from(top_left.y) * y_scale,
            width: f64::from(bottom_right.x - top_left.x) * x_scale,
            height: f64::from(bottom_right.y - top_left.y) * y_scale,
        })
    }
}

/// One stretch of control. It is gone once it ends, and its id never works
/// again.
pub(super) struct WebControl {
    session_id: String,
    turn_id: String,
    control_id: String,
    /// The user approved a site and the agent used it.
    active: bool,
    /// The operation being performed. The service sends one at a time.
    busy: bool,
    seen: Option<Seen>,
    /// The site in that picture.
    seen_on: String,
    pub(super) pointer: Option<AgentPointer>,
    /// A button the agent holds down.
    down: Option<PointerButton>,
}

impl WebControl {
    pub(super) const fn is_active(&self) -> bool {
        self.active
    }

    /// Hold `button` down, and say where. Only one can be held, because only
    /// one is let go when control ends.
    fn hold(&mut self, button: PointerButton) -> Result<PagePoint, BrowserRefusal> {
        let (Some(pointer), None) = (&mut self.pointer, self.down) else {
            return Err(BrowserRefusal::Input);
        };
        pointer.clicks += 1;
        self.down = Some(button);
        Ok(pointer.at)
    }

    /// Let go of a held button where it cannot click or drop anything.
    fn let_go(&mut self, page: Option<&BrowserPage>) {
        if let (Some(button), Some(page)) = (self.down.take(), page) {
            page.abandon_press(button);
        }
    }

    /// End a click or drag that pressed the button itself. If it failed half
    /// way, the button is still down, and the agent never asked to hold it.
    fn settle_press(&mut self, done: &Result<(), BrowserRefusal>, page: Option<&BrowserPage>) {
        if done.is_err() {
            self.let_go(page);
        }
    }
}

/// Whose operation this is.
#[derive(Clone)]
struct Caller {
    session_id: String,
    turn_id: String,
    request_id: String,
    control_id: String,
}

impl DesktopView {
    /// Whether the agent has the page right now.
    pub(super) fn agent_has_page(&self) -> bool {
        self.web_pane.control.as_ref().is_some_and(WebControl::is_active)
    }

    /// Whether an agent of this turn may use the page at all. Both ids must be
    /// what the user is looking at.
    fn turn_may_control(&self, session_id: &str, turn_id: &str) -> bool {
        self.backend.is_some()
            && self.running
            && !self.turn_lifecycle.cancel_requested
            // A dialog covers the page and Stop.
            && !self.modal_open()
            && self.selected_session_id.as_deref() == Some(session_id)
            && self.turn_lifecycle.active_turn_id.as_deref() == Some(turn_id)
    }

    /// End control that outlived its turn. Returns whether it did.
    pub(super) fn end_stale_web_control(&mut self) -> bool {
        let stale = self
            .web_pane
            .control
            .as_ref()
            .is_some_and(|control| !self.turn_may_control(&control.session_id, &control.turn_id));
        if stale {
            self.end_web_control();
            return true;
        }
        // The event that says so may still be on its way.
        let taken = self.agent_has_page() && self.web_pane.live.as_ref().is_some_and(|live| live.page.user_acted());
        if taken {
            self.take_web_page_back();
        }
        taken
    }

    /// End control because the user did something with the page. What they
    /// allowed before no longer holds, also if the agent is not acting right
    /// now, so its next attempt is refused and the one after that asks again.
    pub(super) fn take_web_page_back(&mut self) {
        if let Some(control) = self.web_pane.control.as_ref().filter(|control| control.active) {
            self.web_pane.taken_back_in = Some(control.turn_id.clone());
        }
        self.end_web_control();
    }

    /// Take the page from the agent. The page stays as it is.
    pub(super) fn end_web_control(&mut self) {
        let Some(mut control) = self.web_pane.control.take() else {
            return;
        };
        if let Some(live) = &self.web_pane.live {
            // A held key is not let go, because that can press a button.
            control.let_go(Some(&live.page));
            live.page.set_controlled(false);
        }
        // The user can look at the result until they close it.
        if control.active && !self.side_pane_shows(&SidePaneTab::Browser) {
            self.web_pane.small = true;
        }
    }

    pub(super) fn handle_browser_request(
        &mut self,
        request: BrowserRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let BrowserRequest {
            session_id,
            turn_id,
            request_id,
            control_id,
            operation,
        } = request;
        let caller = Caller { session_id, turn_id, request_id, control_id };
        self.close_page_of_other_store();
        let answer = match operation {
            BrowserOperation::Begin { url } => self.begin_web_control(&caller, url.as_deref()),
            BrowserOperation::End => {
                if self
                    .web_pane
                    .control
                    .as_ref()
                    .is_some_and(|control| control.control_id == caller.control_id)
                {
                    self.end_web_control();
                }
                Ok(BrowserOutcome::Done)
            }
            BrowserOperation::Expand => self.claim_web_page(&caller).map(|()| {
                self.release_claim();
                self.expand_web_page_for_agent(window, cx);
                BrowserOutcome::Done
            }),
            operation => match self.claim_web_page(&caller) {
                Ok(()) => {
                    Steps::start(caller, operation, window, cx);
                    cx.notify();
                    return;
                }
                Err(refusal) => Err(refusal),
            },
        };
        self.answer_browser_request(&caller, answer.unwrap_or_else(refused));
        cx.notify();
    }

    /// Name the site that needs approval. Nothing loads and nothing is taken.
    fn begin_web_control(&mut self, caller: &Caller, url: Option<&str>) -> Result<BrowserOutcome, BrowserRefusal> {
        if !self.turn_may_control(&caller.session_id, &caller.turn_id) {
            return Err(BrowserRefusal::ControlEnded);
        }
        // Only this answer is sure to make the service forget its approvals. A
        // task that ends for another reason keeps them.
        if self.web_pane.taken_back_in.take().is_some_and(|turn| turn == caller.turn_id) {
            return Err(BrowserRefusal::ControlEnded);
        }
        let origin = match url {
            Some(url) => PageUrl::parse(url)
                .map_err(|_unsafe| BrowserRefusal::Address)?
                .origin()
                .to_string(),
            None => self.web_page_origin().ok_or(BrowserRefusal::NoPage)?,
        };
        self.end_web_control();
        self.web_pane.control = Some(WebControl {
            session_id: caller.session_id.clone(),
            turn_id: caller.turn_id.clone(),
            control_id: caller.control_id.clone(),
            active: false,
            busy: false,
            seen: None,
            seen_on: String::new(),
            pointer: None,
            down: None,
        });
        Ok(BrowserOutcome::Page { origin })
    }

    /// The origin on screen, asked from the page itself.
    fn web_page_origin(&self) -> Option<String> {
        let url = match &self.web_pane.live {
            Some(live) => live.page.status().url,
            None => self.web_pane.status.url.clone(),
        };
        url.map(|url| url.origin().to_string())
    }

    /// The control that `caller` may still use.
    fn control_of(&mut self, caller: &Caller) -> Result<&mut WebControl, BrowserRefusal> {
        let _ended = self.end_stale_web_control();
        self.web_pane
            .control
            .as_mut()
            .filter(|control| {
                control.control_id == caller.control_id
                    && control.session_id == caller.session_id
                    && control.turn_id == caller.turn_id
            })
            .ok_or(BrowserRefusal::ControlEnded)
    }

    /// Start an operation. The first one takes the page.
    fn claim_web_page(&mut self, caller: &Caller) -> Result<(), BrowserRefusal> {
        let control = self.control_of(caller)?;
        if std::mem::replace(&mut control.busy, true) {
            return Err(BrowserRefusal::Failed);
        }
        control.active = true;
        if let Some(live) = &self.web_pane.live {
            live.page.set_controlled(true);
        }
        Ok(())
    }

    fn release_claim(&mut self) {
        if let Some(control) = &mut self.web_pane.control {
            control.busy = false;
        }
    }

    fn answer_browser_request(&mut self, caller: &Caller, outcome: BrowserOutcome) {
        let reply = BrowserReply {
            session_id: caller.session_id.clone(),
            turn_id: caller.turn_id.clone(),
            request_id: caller.request_id.clone(),
            outcome,
        };
        // Without an answer the service gives up by itself.
        if let (Some(backend), Ok(params)) = (&self.backend, serde_json::to_value(reply)) {
            let _sent = send_request(&backend.commands, protocol::method::BROWSER_RESPOND, params);
        }
    }
}

/// Answer an agent whose thread is not on screen. The page belongs to the one
/// that is.
pub(super) fn refuse_hidden_thread(backend: &BackendHandle, request: BrowserRequest) {
    let outcome = match request.operation {
        BrowserOperation::End => BrowserOutcome::Done,
        _ => refused(BrowserRefusal::ControlEnded),
    };
    let reply = BrowserReply {
        session_id: request.session_id,
        turn_id: request.turn_id,
        request_id: request.request_id,
        outcome,
    };
    if let Ok(params) = serde_json::to_value(reply) {
        let _sent = send_request(&backend.commands, protocol::method::BROWSER_RESPOND, params);
    }
}

fn refused(reason: BrowserRefusal) -> BrowserOutcome {
    BrowserOutcome::Refused { reason }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture at half size, as the agent gets of a large pane.
    const SEEN: Seen = Seen { pixels: (640, 400), page: (1280., 800.) };

    fn control() -> WebControl {
        WebControl {
            session_id: String::new(),
            turn_id: String::new(),
            control_id: String::new(),
            active: true,
            busy: true,
            seen: None,
            seen_on: String::new(),
            pointer: None,
            down: None,
        }
    }

    #[test]
    fn a_click_that_fails_half_way_does_not_keep_its_button() {
        let mut control = control();
        control.pointer = Some(AgentPointer::default());
        assert!(control.hold(PointerButton::Left).is_ok());
        control.settle_press(&Ok(()), None);
        assert_eq!(control.down, Some(PointerButton::Left), "only a failure lets go");
        // The page changed size, which the agent answers with a new picture and
        // another click.
        control.settle_press(&Err(BrowserRefusal::Stale), None);
        assert!(control.hold(PointerButton::Left).is_ok());
    }

    #[test]
    fn only_one_button_can_be_held() {
        let mut control = control();
        assert_eq!(control.hold(PointerButton::Left), Err(BrowserRefusal::Input), "it is nowhere yet");
        control.pointer = Some(AgentPointer::default());
        assert_eq!(control.hold(PointerButton::Left), Ok(PagePoint::default()));
        assert_eq!(control.hold(PointerButton::Right), Err(BrowserRefusal::Input));
        assert_eq!(control.down, Some(PointerButton::Left), "still the one to let go");
    }

    #[test]
    fn positions_go_to_the_page_and_back() {
        assert_eq!(SEEN.point(BrowserPoint { x: 0, y: 0 }), Some(PagePoint { x: 1., y: 1. }));
        assert_eq!(SEEN.point(BrowserPoint { x: 100, y: 7 }), Some(PagePoint { x: 201., y: 15. }));
        for at in [(0, 0), (100, 7), (639, 399)] {
            let at = BrowserPoint { x: at.0, y: at.1 };
            assert_eq!(SEEN.pixel(SEEN.point(at).unwrap()), at);
        }
    }

    #[test]
    fn positions_outside_the_picture_are_refused() {
        assert!(SEEN.point(BrowserPoint { x: 639, y: 399 }).is_some());
        assert_eq!(SEEN.point(BrowserPoint { x: 640, y: 0 }), None);
        assert_eq!(SEEN.point(BrowserPoint { x: 0, y: 400 }), None);
    }

    #[test]
    fn a_region_must_be_inside_the_picture_and_not_empty() {
        let region = |left, top, right, bottom| {
            SEEN.rect(BrowserRegion {
                top_left: BrowserPoint { x: left, y: top },
                bottom_right: BrowserPoint { x: right, y: bottom },
            })
        };
        let expected = PageRect { x: 20., y: 40., width: 200., height: 60. };
        assert_eq!(region(10, 20, 110, 50), Some(expected));
        assert!(region(0, 0, 640, 400).is_some());
        for (left, top, right, bottom) in [
            (0, 0, 641, 400),
            (0, 0, 640, 401),
            (5, 0, 5, 9),
            (9, 0, 5, 9),
            (0, 9, 5, 9),
        ] {
            assert_eq!(region(left, top, right, bottom), None);
        }
    }
}
