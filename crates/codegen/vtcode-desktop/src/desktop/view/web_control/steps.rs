//! Performs one operation on the page, one event at a time.
//!
//! WebKit handles input later and in order, so every event waits until the page
//! has seen the one before. Between two events the user may stop the agent, the
//! page may move to another site, or the focus may reach a password field, so
//! nothing learned earlier is trusted.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures::FutureExt as _;
use futures::channel::oneshot;
use gpui_kit::{AsyncWindowContext, Context, WeakEntity, Window};
use objc2::MainThreadMarker;
use vtcode_browser_policy::PageUrl;
use vtcode_desktop_protocol::browser::{
    BrowserAction, BrowserButton, BrowserOperation, BrowserOutcome, BrowserPoint, BrowserRefusal, BrowserRegion,
    MAX_BROWSER_PART_BYTES, MAX_BROWSER_PARTS, MAX_BROWSER_TEXT_BYTES,
};

use super::super::web_pane_state::WebNotice;
use super::{AgentPointer, Caller, DesktopView, Seen, WebControl, refused};
use crate::desktop::browser::{
    BrowserPage, FocusedField, Held, PageKey, PagePoint, PointerButton, Refusal, click_modifiers,
};

/// Longest side of a screenshot. Models shrink larger ones by themselves, and
/// then their positions are off.
const PICTURE_EDGE: f64 = 1280.;
/// How often a wait looks again.
const TICK: Duration = Duration::from_millis(50);
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a page that shows may go on loading before the agent looks at it.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(5);
const PICTURE_TIMEOUT: Duration = Duration::from_secs(10);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(3);
/// Time for the cursor to arrive before it clicks, so the user sees where.
pub(in crate::desktop::view) const CURSOR_TRAVEL: Duration = Duration::from_millis(160);
/// Moves between two points of a drag. Pages ignore a single jump.
const DRAG_STEPS: u32 = 4;
const MAX_DRAG_POINTS: usize = 100;
const MAX_CLICKS: u8 = 3;
const MAX_KEY_REPEAT: u8 = 100;
const MAX_HOLD: Duration = Duration::from_secs(10);
/// Most characters typed as single keys, where the page has no text field.
const MAX_LOOSE_KEYS: usize = 256;

type Step<T> = Result<T, BrowserRefusal>;

pub(super) struct Steps {
    view: WeakEntity<DesktopView>,
    caller: Caller,
    cx: AsyncWindowContext,
}

impl Steps {
    pub(super) fn start(
        caller: Caller,
        operation: BrowserOperation,
        window: &mut Window,
        cx: &mut Context<DesktopView>,
    ) {
        cx.spawn_in(window, async move |view, cx| {
            let mut steps = Self { view, caller, cx: cx.clone() };
            let mut outcomes = match steps.perform(operation).await {
                Ok(outcomes) => outcomes,
                Err(refusal) => vec![refused(refusal)],
            };
            let caller = steps.caller.clone();
            let _answered = steps.view.update(cx, |view, cx| {
                // Another stretch of control has its own claim, and an agent
                // that lost the page must hear of it.
                if view.control_of(&caller).is_ok() {
                    view.release_claim();
                } else {
                    outcomes = vec![refused(BrowserRefusal::ControlEnded)];
                }
                for outcome in outcomes {
                    view.answer_browser_request(&caller, outcome);
                }
                cx.notify();
            });
        })
        .detach();
    }

    async fn perform(&mut self, operation: BrowserOperation) -> Step<Vec<BrowserOutcome>> {
        match operation {
            BrowserOperation::Navigate { url } => self.navigate(&url).await.map(|outcome| vec![outcome]),
            BrowserOperation::Screenshot { origin, region } => self.screenshot(&origin, region).await,
            BrowserOperation::Act { origin, action } => self.act(&origin, action).await.map(|outcome| vec![outcome]),
            BrowserOperation::Begin { .. } | BrowserOperation::Expand | BrowserOperation::End => {
                Err(BrowserRefusal::Failed)
            }
        }
    }

    /// Use the view while this stretch of control lasts.
    fn with_view<T>(
        &mut self,
        act: impl FnOnce(&mut DesktopView, &mut Window, &mut Context<DesktopView>) -> Step<T>,
    ) -> Step<T> {
        let caller = &self.caller;
        self.view
            .update_in(&mut self.cx, |view, window, cx| {
                let _control = view.control_of(caller)?;
                act(view, window, cx)
            })
            .unwrap_or(Err(BrowserRefusal::ControlEnded))
    }

    /// Use the page, only while it shows `origin`.
    fn with_page<T>(
        &mut self,
        origin: &str,
        act: impl FnOnce(&mut WebControl, &BrowserPage, MainThreadMarker) -> Step<T>,
    ) -> Step<T> {
        self.with_view(|view, _, cx| {
            let shown = view.web_page_origin().ok_or(BrowserRefusal::NoPage)?;
            if shown != origin {
                // Nothing that belongs to the old site may reach this one.
                if let (Some(live), Some(control)) = (&view.web_pane.live, &mut view.web_pane.control) {
                    control.let_go(Some(&live.page));
                    control.seen = None;
                }
                return Err(BrowserRefusal::OriginChanged { origin: shown });
            }
            let pane = &mut view.web_pane;
            let (Some(live), Some(control)) = (&pane.live, &mut pane.control) else {
                return Err(BrowserRefusal::NoPage);
            };
            if control.seen_on != origin {
                control.seen = None;
            }
            let mtm = MainThreadMarker::new().ok_or(BrowserRefusal::Failed)?;
            cx.notify();
            act(control, &live.page, mtm)
        })
    }

    async fn sleep(&self, duration: Duration) {
        self.cx.background_executor().timer(duration).await;
    }

    /// Wait for the page's answer. `None` when it takes too long.
    async fn answer<T>(&self, answer: oneshot::Receiver<T>, limit: Duration) -> Option<T> {
        futures::select_biased! {
            answer = answer.fuse() => answer.ok(),
            () = self.cx.background_executor().timer(limit).fuse() => None,
        }
    }

    async fn navigate(&mut self, url: &str) -> Step<BrowserOutcome> {
        let url = PageUrl::parse(url).map_err(|_unsafe| BrowserRefusal::Address)?;
        self.with_view(|view, window, cx| {
            if let Some(control) = &mut view.web_pane.control {
                control.seen = None;
                control.pointer = None;
            }
            view.load_web_page(url, window, cx);
            Ok(())
        })?;
        let mut waited = Duration::ZERO;
        let mut shown_for = Duration::ZERO;
        loop {
            self.sleep(TICK).await;
            waited += TICK;
            let shows = self.with_view(|view, _, _| match view.web_pane.notice {
                Some(WebNotice::Address(_) | WebNotice::Refused(Refusal::Address(_))) => Err(BrowserRefusal::Address),
                None | Some(WebNotice::FrameRefused(_)) => {
                    Ok(view.web_pane.live.as_ref().is_some_and(|live| !live.page.pending()))
                }
                Some(_) => Err(BrowserRefusal::LoadFailed),
            })?;
            if shows {
                let loading = self.with_view(|view, _, _| {
                    Ok(view.web_pane.live.as_ref().is_some_and(|live| live.page.status().loading))
                })?;
                shown_for += TICK;
                if !loading || shown_for >= SETTLE_TIMEOUT {
                    let origin =
                        self.with_view(|view, _, _| view.web_page_origin().ok_or(BrowserRefusal::LoadFailed))?;
                    return Ok(BrowserOutcome::Page { origin });
                }
            }
            if waited >= LOAD_TIMEOUT {
                return Err(BrowserRefusal::LoadFailed);
            }
        }
    }

    async fn screenshot(&mut self, origin: &str, region: Option<BrowserRegion>) -> Step<Vec<BrowserOutcome>> {
        self.wait_for_room(origin).await?;
        let (taken, page) = self.with_page(origin, |control, page, mtm| {
            let size = page.size();
            let rect = match region {
                Some(region) => Some(fresh(control, page)?.rect(region).ok_or(BrowserRefusal::Input)?),
                None => None,
            };
            let shape = rect.map_or(size, |rect| (rect.width, rect.height));
            Ok((page.picture(rect, picture_width(shape, region.is_some()), mtm), size))
        })?;
        let picture = self
            .answer(taken, PICTURE_TIMEOUT)
            .await
            .flatten()
            .ok_or(BrowserRefusal::Failed)?;
        // The page may have moved on meanwhile. A picture of a site that the
        // user did not approve must not leave the app.
        self.with_page(origin, |control, now, _| {
            if now.size() != page {
                return Err(BrowserRefusal::Stale);
            }
            if region.is_none() {
                control.seen = Some(Seen { pixels: (picture.width, picture.height), page });
                origin.clone_into(&mut control.seen_on);
            }
            Ok(())
        })?;
        parts(&picture.png)
    }

    /// A page gets its size when it is drawn first.
    async fn wait_for_room(&mut self, origin: &str) -> Step<()> {
        let mut waited = Duration::ZERO;
        while self.with_page(origin, |_, page, _| {
            let (width, height) = page.size();
            Ok(width < 1. || height < 1.)
        })? {
            if waited >= ANSWER_TIMEOUT {
                return Err(BrowserRefusal::Failed);
            }
            self.sleep(TICK).await;
            waited += TICK;
        }
        Ok(())
    }

    async fn act(&mut self, origin: &str, action: BrowserAction) -> Step<BrowserOutcome> {
        match action {
            BrowserAction::Click { at, button, count, modifiers } => {
                let button = match button {
                    BrowserButton::Left => PointerButton::Left,
                    BrowserButton::Right => PointerButton::Right,
                    BrowserButton::Middle => return Err(BrowserRefusal::Input),
                };
                let held = click_modifiers(&modifiers).ok_or(BrowserRefusal::Input)?;
                if !(1..=MAX_CLICKS).contains(&count) {
                    return Err(BrowserRefusal::Input);
                }
                self.point_at(origin, at, held).await?;
                for click in 1..=isize::from(count) {
                    self.press(origin, button, click, held).await?;
                    let released = self.release(origin, button, click, held).await;
                    self.settle_press(released)?;
                }
            }
            BrowserAction::Drag { path, modifiers } => {
                let held = click_modifiers(&modifiers).ok_or(BrowserRefusal::Input)?;
                self.drag(origin, &path, held).await?;
            }
            BrowserAction::Move { at, modifiers } => {
                let held = click_modifiers(&modifiers).ok_or(BrowserRefusal::Input)?;
                self.point_at(origin, Some(at), held).await?;
            }
            BrowserAction::Scroll { at, x, y, modifiers } => {
                // With a modifier the wheel zooms or goes back.
                if !modifiers.is_empty() {
                    return Err(BrowserRefusal::Input);
                }
                self.point_at(origin, at, Held::default()).await?;
                self.pointer_event(origin, |control, page| {
                    page.scroll(control.pointer.unwrap_or_default().at, x, y);
                    Ok(())
                })
                .await?;
            }
            BrowserAction::Key { keys, repeat, hold_ms } => {
                let key = PageKey::parse(&keys).ok_or(BrowserRefusal::Input)?;
                if !(1..=MAX_KEY_REPEAT).contains(&repeat) {
                    return Err(BrowserRefusal::Input);
                }
                let hold = Duration::from_millis(u64::from(hold_ms)).min(MAX_HOLD);
                for _ in 0..repeat {
                    self.key(origin, &key, hold).await?;
                }
            }
            BrowserAction::Press => {
                self.press(origin, PointerButton::Left, 1, Held::default()).await?;
            }
            BrowserAction::Release => self.release(origin, PointerButton::Left, 1, Held::default()).await?,
            BrowserAction::Type { text } => self.type_text(origin, &text).await?,
            BrowserAction::Pointer => {
                return self.with_page(origin, |control, page, _| {
                    let seen = fresh(control, page)?;
                    let at = control.pointer.unwrap_or_default().at;
                    Ok(BrowserOutcome::Pointer { at: seen.pixel(at) })
                });
            }
        }
        Ok(BrowserOutcome::Done)
    }

    /// Send one event that has a position, and wait until the page handled it.
    async fn pointer_event(
        &mut self,
        origin: &str,
        send: impl FnOnce(&mut WebControl, &BrowserPage) -> Step<()>,
    ) -> Step<()> {
        self.with_page(origin, |control, page, _| {
            let _seen = fresh(control, page)?;
            send(control, page)
        })?;
        self.handled().await;
        Ok(())
    }

    /// Wait until the page handled what it was sent. It may be on its way to
    /// another page, and then no answer comes, which the next step finds out.
    async fn handled(&mut self) {
        let asked = self.with_view(|view, _, _| {
            let live = view.web_pane.live.as_ref().ok_or(BrowserRefusal::NoPage)?;
            let mtm = MainThreadMarker::new().ok_or(BrowserRefusal::Failed)?;
            Ok(live.page.focused_field(mtm))
        });
        if let Ok(asked) = asked {
            let _field = self.answer(asked, ANSWER_TIMEOUT).await;
        }
    }

    /// Bring the pointer to `at`, or leave it where it is.
    async fn point_at(&mut self, origin: &str, at: Option<BrowserPoint>, held: Held) -> Step<()> {
        let to = self.with_page(origin, |control, page, _| {
            let seen = fresh(control, page)?;
            match at {
                Some(at) => seen.point(at).ok_or(BrowserRefusal::Input),
                None => control.pointer.map(|pointer| pointer.at).ok_or(BrowserRefusal::Input),
            }
        })?;
        let moved = self.with_page(origin, |control, _, _| Ok(set_pointer(control, to)))?;
        if moved {
            self.sleep(CURSOR_TRAVEL).await;
        }
        self.pointer_event(origin, |_, page| {
            page.move_pointer(to, held);
            Ok(())
        })
        .await
    }

    async fn press(&mut self, origin: &str, button: PointerButton, click: isize, held: Held) -> Step<()> {
        self.pointer_event(origin, |control, page| {
            page.press(control.hold(button)?, button, click, held);
            Ok(())
        })
        .await
    }

    async fn release(&mut self, origin: &str, button: PointerButton, click: isize, held: Held) -> Step<()> {
        self.pointer_event(origin, |control, page| {
            if control.down != Some(button) {
                return Err(BrowserRefusal::Input);
            }
            control.down = None;
            page.release(control.pointer.unwrap_or_default().at, button, click, held);
            Ok(())
        })
        .await
    }

    /// Pass on how a click or drag ended, without leaving its button down.
    fn settle_press(&mut self, done: Step<()>) -> Step<()> {
        // When control ended meanwhile, its end let go already.
        let _ended = self.with_view(|view, _, _| {
            let pane = &mut view.web_pane;
            if let Some(control) = &mut pane.control {
                control.settle_press(&done, pane.live.as_ref().map(|live| &live.page));
            }
            Ok(())
        });
        done
    }

    async fn drag(&mut self, origin: &str, path: &[BrowserPoint], held: Held) -> Step<()> {
        let [start, rest @ ..] = path else {
            return Err(BrowserRefusal::Input);
        };
        if rest.is_empty() || path.len() > MAX_DRAG_POINTS {
            return Err(BrowserRefusal::Input);
        }
        // Check the whole path before the button goes down.
        let rest = self.with_page(origin, |control, page, _| {
            let seen = fresh(control, page)?;
            rest.iter()
                .map(|at| seen.point(*at).ok_or(BrowserRefusal::Input))
                .collect::<Step<Vec<_>>>()
        })?;
        self.point_at(origin, Some(*start), held).await?;
        self.press(origin, PointerButton::Left, 1, held).await?;
        let dropped = self.drag_along(origin, rest, held).await;
        self.settle_press(dropped)
    }

    /// Move the held pointer along `path` and drop what it holds at the end.
    async fn drag_along(&mut self, origin: &str, path: Vec<PagePoint>, held: Held) -> Step<()> {
        for to in path {
            for step in 1..=DRAG_STEPS {
                self.pointer_event(origin, |control, page| {
                    let from = control.pointer.unwrap_or_default().at;
                    let part = 1. / f64::from(DRAG_STEPS - step + 1);
                    let at = PagePoint {
                        x: from.x + (to.x - from.x) * part,
                        y: from.y + (to.y - from.y) * part,
                    };
                    let _moved = set_pointer(control, at);
                    page.move_pointer(at, held);
                    Ok(())
                })
                .await?;
            }
        }
        self.release(origin, PointerButton::Left, 1, held).await
    }

    /// What typing would go into, asked again before every key.
    async fn field(&mut self, origin: &str) -> Step<FocusedField> {
        let asked = self.with_page(origin, |_, page, mtm| Ok(page.focused_field(mtm)))?;
        self.answer(asked, ANSWER_TIMEOUT).await.ok_or(BrowserRefusal::Failed)
    }

    async fn key(&mut self, origin: &str, key: &PageKey, hold: Duration) -> Step<()> {
        if self.field(origin).await? == FocusedField::Secret && !key.leaves_field() {
            return Err(BrowserRefusal::SecretField);
        }
        let stroke = match key {
            PageKey::SelectAll => {
                self.with_page(origin, |_, page, _| {
                    page.select_all();
                    Ok(())
                })?;
                self.handled().await;
                return Ok(());
            }
            PageKey::Stroke(stroke) => stroke,
        };
        self.with_page(origin, |_, page, _| {
            page.key_down(stroke);
            Ok(())
        })?;
        self.handled().await;
        let mut held = Duration::ZERO;
        while held < hold {
            self.sleep(TICK).await;
            held += TICK;
            self.with_page(origin, |_, _, _| Ok(()))?;
        }
        // The key may have opened another page, which never saw it go down.
        let released = self.with_page(origin, |_, page, _| {
            page.key_up(stroke);
            Ok(())
        });
        match released {
            Err(BrowserRefusal::OriginChanged { .. }) => return Ok(()),
            released => released?,
        }
        self.handled().await;
        Ok(())
    }

    async fn type_text(&mut self, origin: &str, text: &str) -> Step<()> {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let is_typed = |character: char| matches!(character, '\n' | '\t') || !character.is_control();
        if text.len() > MAX_BROWSER_TEXT_BYTES || !text.chars().all(is_typed) {
            return Err(BrowserRefusal::Input);
        }
        let mut loose = 0;
        for piece in text.split_inclusive(['\n', '\t']) {
            let line = piece.trim_end_matches(['\n', '\t']);
            if !line.is_empty() {
                match self.field(origin).await? {
                    FocusedField::Secret => return Err(BrowserRefusal::SecretField),
                    FocusedField::Text => {
                        self.with_page(origin, |_, page, _| {
                            page.insert(line);
                            Ok(())
                        })?;
                        self.handled().await;
                    }
                    FocusedField::Other => {
                        loose += line.chars().count();
                        if loose > MAX_LOOSE_KEYS {
                            return Err(BrowserRefusal::Input);
                        }
                        for character in line.chars() {
                            self.key(origin, &PageKey::character(character), Duration::ZERO).await?;
                        }
                    }
                }
            }
            match piece.chars().next_back() {
                Some('\n') => self.key(origin, &PageKey::enter(), Duration::ZERO).await?,
                Some('\t') => self.key(origin, &PageKey::tab(), Duration::ZERO).await?,
                _ => {}
            }
        }
        Ok(())
    }
}

/// The last picture, if the page still has the size it had then. Positions from
/// before a resize point at something else now.
fn fresh(control: &WebControl, page: &BrowserPage) -> Step<Seen> {
    control
        .seen
        .filter(|seen| seen.page == page.size())
        .ok_or(BrowserRefusal::Stale)
}

/// Returns whether the pointer has to travel.
fn set_pointer(control: &mut WebControl, to: PagePoint) -> bool {
    let before = control.pointer;
    let moved = before.is_none_or(|pointer| pointer.at != to);
    if moved {
        let AgentPointer { moves, clicks, .. } = before.unwrap_or_default();
        control.pointer = Some(AgentPointer {
            at: to,
            from: before.map_or(to, |pointer| pointer.at),
            moves: moves + 1,
            clicks,
        });
    }
    moved
}

/// Width of the picture in pixels. A part of the page is enlarged; the whole
/// page only ever shrinks.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "between 1 and PICTURE_EDGE"
)]
fn picture_width((width, height): (f64, f64), enlarge: bool) -> u32 {
    let scale = PICTURE_EDGE / width.max(height);
    let scale = if enlarge { scale } else { scale.min(1.) };
    (width * scale).round().clamp(1., PICTURE_EDGE) as u32
}

fn parts(png: &[u8]) -> Step<Vec<BrowserOutcome>> {
    let total = u32::try_from(png.len().div_ceil(MAX_BROWSER_PART_BYTES)).unwrap_or(u32::MAX);
    if total == 0 || total > MAX_BROWSER_PARTS {
        return Err(BrowserRefusal::Failed);
    }
    Ok((0..total)
        .zip(png.chunks(MAX_BROWSER_PART_BYTES))
        .map(|(index, part)| BrowserOutcome::Part { index, total, data: STANDARD.encode(part) })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_shrinks_to_the_limit_and_never_grows() {
        assert_eq!(picture_width((1280., 800.), false), 1280);
        assert_eq!(picture_width((2560., 1600.), false), 1280);
        assert_eq!(picture_width((480., 620.), false), 480);
        // The long side counts, also when it is the height.
        assert_eq!(picture_width((1000., 2000.), false), 640);
        assert_eq!(picture_width((100., 50.), true), 1280);
        assert_eq!(picture_width((50., 100.), true), 640);
        assert_eq!(picture_width((1., 100_000.), true), 1);
    }

    #[test]
    fn a_picture_is_cut_into_parts_that_join_again() {
        let png: Vec<u8> = (0..=250_u8).cycle().take(MAX_BROWSER_PART_BYTES + 3).collect();
        let mut joined = Vec::new();
        for (expected, part) in parts(&png).unwrap().into_iter().enumerate() {
            let BrowserOutcome::Part { index, total, data } = part else {
                panic!("not a part");
            };
            assert_eq!((usize::try_from(index).unwrap(), total), (expected, 2));
            joined.extend(STANDARD.decode(data).unwrap());
        }
        assert!(joined == png);
        let limit = MAX_BROWSER_PART_BYTES * usize::try_from(MAX_BROWSER_PARTS).unwrap();
        assert_eq!(parts(&vec![0; limit]).unwrap().len(), 16);
        assert_eq!(parts(&vec![0; limit + 1]), Err(BrowserRefusal::Failed));
        assert_eq!(parts(&[]), Err(BrowserRefusal::Failed));
    }
}
