//! The way from the run loop to the page in the desktop app.
//!
//! The desktop service attaches the sending half when its client says it has a
//! browser. A process-global slot fits for the same reasons as in
//! [`preview`](super::super::preview): producer and consumer share one process,
//! and there is one client.

use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use vtcode_desktop_protocol::browser::{BrowserOperation, BrowserOutcome};

/// Longest wait for one answer. The app gives up on a slow page before this.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(45);

/// What one operation came to.
pub(crate) enum PaneAnswer {
    /// Any outcome but a screenshot part.
    Outcome(BrowserOutcome),
    /// A whole PNG.
    Screenshot(Vec<u8>),
}

/// One operation on its way to the app. Dropping `answer` means it is lost.
pub(crate) struct PaneCall {
    pub(crate) control_id: String,
    pub(crate) operation: BrowserOperation,
    pub(crate) answer: oneshot::Sender<PaneAnswer>,
}

fn slot() -> MutexGuard<'static, Option<mpsc::Sender<PaneCall>>> {
    static SLOT: OnceLock<Mutex<Option<mpsc::Sender<PaneCall>>>> = OnceLock::new();
    SLOT.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Attach the app's browser, or detach it with `None`.
pub(crate) fn attach(calls: Option<mpsc::Sender<PaneCall>>) {
    *slot() = calls;
}

/// Control of the page for one `computer_use` call.
#[derive(Clone)]
pub(super) struct PaneLink {
    calls: mpsc::Sender<PaneCall>,
    control_id: String,
}

impl PaneLink {
    /// `None` when no desktop browser is attached.
    pub(super) fn attached() -> Option<Self> {
        let calls = slot().clone().filter(|calls| !calls.is_closed())?;
        Some(Self::new(calls))
    }

    pub(super) fn new(calls: mpsc::Sender<PaneCall>) -> Self {
        Self {
            calls,
            control_id: uuid::Uuid::new_v4().to_string(),
        }
    }

    /// Ask the app and wait. `None` when the answer is lost or too late.
    pub(super) async fn call(&self, operation: BrowserOperation) -> Option<PaneAnswer> {
        let (answer, answered) = oneshot::channel();
        let call = PaneCall {
            control_id: self.control_id.clone(),
            operation,
            answer,
        };
        tokio::time::timeout(ANSWER_TIMEOUT, async {
            self.calls.send(call).await.ok()?;
            answered.await.ok()
        })
        .await
        .ok()
        .flatten()
    }

    /// Give control back without waiting. The app also ends it with the turn.
    pub(super) fn end(&self) {
        let (answer, _unused) = oneshot::channel();
        let _sent = self.calls.try_send(PaneCall {
            control_id: self.control_id.clone(),
            operation: BrowserOperation::End,
            answer,
        });
    }
}
