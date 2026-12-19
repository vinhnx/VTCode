//! The event drain notifies only when a handler reports a real view mutation.
//! These tests drive the production drain path (not `handle_backend_event`
//! directly), so they pin the whole-window invalidation contract.

use super::*;
use std::cell::Cell;
use std::rc::Rc;

fn drain_one(window: AnyWindowHandle, view: &Entity<DesktopView>, event: BackendEvent, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.event_tx.send(event).unwrap();
            let _batch_full = view.drain_events(window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|_| {});
}

#[gpui_kit::test]
fn stale_backend_events_do_not_notify_the_drain(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.run_until_parked();
    cx.update(|_| {});
    let notified = Rc::new(Cell::new(0_usize));
    let probe = notified.clone();
    let _subscription = view.update(cx, |_, cx| {
        let handle = cx.entity();
        cx.observe(&handle, move |_, _, _| probe.set(probe.get() + 1))
    });

    // A history response with no matching pending page is dropped by the
    // router without touching view state. Receipt alone must not invalidate.
    drain_one(
        window,
        &view,
        BackendEvent::SessionHistoryResponse {
            request_id: "stale".into(),
            result: Some(json!({"events": []})),
            error: None,
        },
        cx,
    );
    assert_eq!(notified.get(), 0, "a no-op event must not invalidate the window from the drain");

    // A turn-queue status with an unparseable payload is another proven no-op.
    drain_one(window, &view, BackendEvent::TurnQueueStatus(json!("not-a-snapshot")), cx);
    assert_eq!(notified.get(), 0, "a malformed no-op payload must not invalidate either");
}

#[gpui_kit::test]
fn changed_backend_events_still_notify_the_drain(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| view.selected_session_id = Some("session".into()));
    cx.run_until_parked();
    cx.update(|_| {});
    let notified = Rc::new(Cell::new(0_usize));
    let probe = notified.clone();
    let _subscription = view.update(cx, |_, cx| {
        let handle = cx.entity();
        cx.observe(&handle, move |_, _, _| probe.set(probe.get() + 1))
    });

    // A real transition must still repaint the status row.
    drain_one(window, &view, BackendEvent::UiProgress(json!({"sessionId": "session", "active": true})), cx);
    assert!(notified.get() >= 1, "a genuine UI change must notify from the drain");
}
