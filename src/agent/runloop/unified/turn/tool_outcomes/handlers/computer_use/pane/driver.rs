//! Turns provider-neutral actions into page operations.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, bail};

use tokio_util::sync::CancellationToken;
use vtcode_computer_use::{Action, Driver, MouseButton, Observation, Point, Screenshot, ScrollDirection};
use vtcode_desktop_protocol::browser::{
    BrowserAction, BrowserButton, BrowserOperation, BrowserOutcome, BrowserPoint, BrowserRefusal, BrowserRegion,
    MAX_BROWSER_TEXT_BYTES,
};

use super::link::{PaneAnswer, PaneLink};

/// Pixels in one wheel tick, as in the isolated preview.
const TICK_PIXELS: i32 = 100;
/// Furthest one scroll may go.
const MAX_SCROLL_PIXELS: i32 = 20_000;
/// Longest a key may be held or a wait may last.
const MAX_PAUSE: Duration = Duration::from_secs(10);

/// Why a batch stopped early. The controller hides driver errors, which may
/// hold payloads, so the reason travels beside them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum BatchStop {
    Refused(BrowserRefusal),
    /// No usable answer came back.
    Lost,
}

/// Drives the page while it stays on one approved origin.
pub(super) struct PaneDriver {
    link: PaneLink,
    origin: String,
    stop: Arc<Mutex<Option<BatchStop>>>,
}

impl PaneDriver {
    pub(super) fn new(link: PaneLink, origin: String) -> (Self, Arc<Mutex<Option<BatchStop>>>) {
        let stop = Arc::new(Mutex::new(None));
        (Self { link, origin, stop: stop.clone() }, stop)
    }

    fn stop(&self, reason: BatchStop) -> anyhow::Error {
        *self.stop.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(reason);
        anyhow::anyhow!("the page did not take the action")
    }

    async fn send(&self, operation: BrowserOperation) -> Result<PaneAnswer> {
        match self.link.call(operation).await {
            Some(PaneAnswer::Outcome(BrowserOutcome::Refused { reason })) => Err(self.stop(BatchStop::Refused(reason))),
            Some(answer) => Ok(answer),
            None => Err(self.stop(BatchStop::Lost)),
        }
    }

    async fn screenshot(&self, region: Option<BrowserRegion>) -> Result<Observation> {
        let operation = BrowserOperation::Screenshot { origin: self.origin.clone(), region };
        match self.send(operation).await? {
            PaneAnswer::Screenshot(png) => {
                let shot = Screenshot::png(png).map_err(|_invalid| self.stop(BatchStop::Lost))?;
                Ok(Observation::Screenshot(shot))
            }
            PaneAnswer::Outcome(_) => Err(self.stop(BatchStop::Lost)),
        }
    }
}

impl Driver for PaneDriver {
    async fn execute(&mut self, action: &Action, revoked: &CancellationToken) -> Result<Observation> {
        match action {
            Action::Screenshot => return self.screenshot(None).await,
            Action::Zoom { top_left, bottom_right } => {
                let region = BrowserRegion {
                    top_left: point(*top_left),
                    bottom_right: point(*bottom_right),
                };
                return self.screenshot(Some(region)).await;
            }
            Action::Wait(duration) => {
                tokio::select! {
                    biased;
                    () = revoked.cancelled() => bail!("control has ended"),
                    () = tokio::time::sleep((*duration).min(MAX_PAUSE)) => return Ok(Observation::Done),
                }
            }
            _ => {}
        }
        let Some(input) = page_input(action) else {
            return Err(self.stop(BatchStop::Refused(BrowserRefusal::Input)));
        };
        let wants_pointer = matches!(input, BrowserAction::Pointer);
        let operation = BrowserOperation::Act { origin: self.origin.clone(), action: input };
        match self.send(operation).await? {
            PaneAnswer::Outcome(BrowserOutcome::Done) if !wants_pointer => Ok(Observation::Done),
            PaneAnswer::Outcome(BrowserOutcome::Pointer { at }) if wants_pointer => {
                Ok(Observation::CursorPosition(Point { x: at.x, y: at.y }))
            }
            _ => Err(self.stop(BatchStop::Lost)),
        }
    }
}

fn point(Point { x, y }: Point) -> BrowserPoint {
    BrowserPoint { x, y }
}

fn names<T: ToString>(keys: &[T]) -> Vec<String> {
    keys.iter().map(ToString::to_string).collect()
}

/// The page input for `action`, or `None` when a page cannot receive it.
fn page_input(action: &Action) -> Option<BrowserAction> {
    Some(match action {
        Action::Click { at, button, count, modifiers } => BrowserAction::Click {
            at: at.map(point),
            button: match button {
                MouseButton::Left => BrowserButton::Left,
                MouseButton::Middle => BrowserButton::Middle,
                MouseButton::Right => BrowserButton::Right,
                MouseButton::Back | MouseButton::Forward => return None,
            },
            count: *count,
            modifiers: names(modifiers),
        },
        Action::Drag { path, modifiers } => BrowserAction::Drag {
            path: path.iter().copied().map(point).collect(),
            modifiers: names(modifiers),
        },
        Action::Move { at, modifiers } => BrowserAction::Move { at: point(*at), modifiers: names(modifiers) },
        Action::ScrollPixels { at, x, y, modifiers } => BrowserAction::Scroll {
            at: Some(point(*at)),
            x: (*x).clamp(-MAX_SCROLL_PIXELS, MAX_SCROLL_PIXELS),
            y: (*y).clamp(-MAX_SCROLL_PIXELS, MAX_SCROLL_PIXELS),
            modifiers: names(modifiers),
        },
        Action::ScrollTicks { at, direction, amount, modifiers } => {
            let pixels = i32::try_from(*amount)
                .unwrap_or(i32::MAX)
                .saturating_mul(TICK_PIXELS)
                .min(MAX_SCROLL_PIXELS);
            let (x, y) = match direction {
                ScrollDirection::Up => (0, -pixels),
                ScrollDirection::Down => (0, pixels),
                ScrollDirection::Left => (-pixels, 0),
                ScrollDirection::Right => (pixels, 0),
            };
            BrowserAction::Scroll {
                at: at.map(point),
                x,
                y,
                modifiers: names(modifiers),
            }
        }
        Action::Key { keys, repeat } => BrowserAction::Key { keys: names(keys), repeat: *repeat, hold_ms: 0 },
        Action::HoldKey { keys, duration } => BrowserAction::Key {
            keys: names(keys),
            repeat: 1,
            hold_ms: u32::try_from((*duration).min(MAX_PAUSE).as_millis()).ok()?,
        },
        Action::LeftMouseDown => BrowserAction::Press,
        Action::LeftMouseUp => BrowserAction::Release,
        Action::CursorPosition => BrowserAction::Pointer,
        Action::Type(text) if text.len() <= MAX_BROWSER_TEXT_BYTES => BrowserAction::Type { text: text.clone() },
        Action::Type(_) | Action::Screenshot | Action::Zoom { .. } | Action::Wait(_) => return None,
    })
}
