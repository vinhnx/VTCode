//! Window requests whose service is hidden, stops, or installs an update.

use super::*;
use vtcode_desktop_protocol::UpdateInstallState;

const DOWNLOADING: UpdateInstallState = UpdateInstallState::Downloading { downloaded: 1, total: Some(2) };

fn install_state(desktop: &Desktop, cx: &mut TestAppContext) -> UpdateInstallState {
    desktop.view.update(cx, |view, _| view.app_update.update_install_state.clone())
}

/// Click Install in the shown thread; its service begins the download.
fn start_install(desktop: &Desktop, events: &BackendEventSender, cx: &mut TestAppContext) {
    desktop.view.update(cx, |view, _| view.request_update_install());
    deliver(events, response(method::UPDATE_INSTALL, json!(DOWNLOADING)));
    cx.run_until_parked();
    assert_eq!(install_state(desktop, cx), DOWNLOADING);
}

fn installed() -> UpdateInstallState {
    UpdateInstallState::Completed {
        version: "9.9.9".into(),
        needs_gatekeeper_approval: false,
    }
}

fn is_stopped(service: &mut FakeService) -> bool {
    let _sent = requests(service);
    service.requests.is_closed()
}

/// Make the running thread idle, so nothing but the install keeps it.
fn finish_turn(desktop: &Desktop, cx: &mut TestAppContext) {
    deliver(&desktop.running.events, turn_completed("thread-b", "turn-b"));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_hidden_service_that_stops_ends_every_wait_for_it(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop.view.update(cx, |view, cx| {
        view.request_storage_summary(cx);
        view.storage.worktrees_loading = view.request(method::WORKTREE_LIST, json!({}));
        view.trust_panel.workspace_trust_pending = view.request(method::WORKSPACE_TRUST_UPDATE, json!({}));
        assert!(view.request_diagnostics_checkup());
        assert!(view.request_update_check());
    });
    start_install(&desktop, &desktop.running.events, cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    desktop.view.update(cx, |view, _| {
        assert!(view.storage.loading && view.storage.worktrees_loading, "the hidden service still answers");
        assert!(view.trust_panel.workspace_trust_pending && view.diagnostics_panel.diagnostics_pending);
        assert!(view.app_update.update_request_pending);
    });

    deliver(&desktop.running.events, exited());
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert!(!view.storage.loading && view.storage.error.is_some());
        assert!(!view.storage.worktrees_loading && view.storage.worktrees_error.is_some());
        assert!(!view.trust_panel.workspace_trust_pending && !view.diagnostics_panel.diagnostics_pending);
        assert!(!view.app_update.update_request_pending);
        let error = view.error.as_deref().unwrap_or_default();
        assert!(error.contains("trust") && error.contains("outcome is unknown"), "both are reported: {error}");
    });
    assert!(matches!(install_state(&desktop, cx), UpdateInstallState::Failed { .. }));
}

#[gpui_kit::test]
fn a_service_that_stops_leaves_the_requests_of_another_one(cx: &mut TestAppContext) {
    let desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    desktop.view.update(cx, |view, cx| view.request_storage_summary(cx));
    start_install(&desktop, &other.events, cx);
    deliver(&desktop.running.events, exited());
    cx.run_until_parked();
    let unharmed = |view: &DesktopView| {
        view.storage.loading && view.storage.error.is_none() && view.app_update.update_install_state == DOWNLOADING
    };
    desktop
        .view
        .update(cx, |view, _| assert!(unharmed(view), "while the thread is hidden"));

    // The return replays the crash.
    assert!(select(&desktop, "thread-b", cx));
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert!(view.backend.is_none(), "the crash was replayed");
        assert!(unharmed(view), "after the replay");
    });

    deliver(&other.events, exited());
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| assert!(!view.storage.loading));
    assert!(matches!(install_state(&desktop, cx), UpdateInstallState::Failed { .. }));
}

#[gpui_kit::test]
fn a_status_from_another_service_does_not_hide_the_install(cx: &mut TestAppContext) {
    let desktop = open(cx);
    start_install(&desktop, &desktop.running.events, cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    // Closing the release-notes banner asks the shown service, which installs
    // nothing, and its answer carries a whole status.
    let answers = other.events.clone();
    let acknowledge = |cx: &mut TestAppContext| {
        desktop
            .view
            .update(cx, |view, _| assert!(view.request(method::UPDATE_ACKNOWLEDGE, json!({}))));
        let status = update_status_json("0.181.7", Some("0.181.8"), true);
        deliver(&answers, response(method::UPDATE_ACKNOWLEDGE, status));
    };
    acknowledge(cx);
    cx.run_until_parked();
    assert_eq!(install_state(&desktop, cx), DOWNLOADING);
    desktop.view.update(cx, |view, _| {
        assert!(view.app_update.update_status.is_some(), "the rest of the status counts");
        view.request_update_install();
    });
    assert!(!requests(&mut other).iter().any(|sent| sent == method::UPDATE_INSTALL), "one install at a time");

    deliver(&desktop.running.events, BackendEvent::UpdateInstallProgress(installed()));
    cx.run_until_parked();
    acknowledge(cx);
    cx.run_until_parked();
    assert_eq!(install_state(&desktop, cx), installed(), "the restart is still due");
}

#[gpui_kit::test]
fn an_idle_thread_keeps_its_service_until_the_install_ends(cx: &mut TestAppContext) {
    let mut desktop = open(cx);
    start_install(&desktop, &desktop.running.events, cx);
    finish_turn(&desktop, cx);
    let mut services = Vec::new();
    for id in ["idle-1", "idle-2", "idle-3", "idle-4"] {
        assert!(select(&desktop, id, cx));
        let mut service = take_launched().unwrap();
        finish_open(&mut service, id, cx);
        services.push(service);
    }
    // A closed thread would have to wait for the install before it opens again.
    desktop.view.update(cx, |view, cx| {
        assert!(view.is_session_parked("thread-b"), "it is the oldest idle thread");
        view.close_tab("thread-b", cx);
        assert!(view.is_session_parked("thread-b"), "it has no tab");
    });
    assert!(!is_stopped(&mut desktop.running), "the download would die with it");
    assert!(!services.iter_mut().any(is_stopped), "the installer takes no place of another idle thread");

    deliver(&desktop.running.events, BackendEvent::UpdateInstallProgress(installed()));
    cx.run_until_parked();
    assert!(is_stopped(&mut desktop.running), "now it is the oldest idle thread");
    assert_eq!(install_state(&desktop, cx), installed());
}

#[gpui_kit::test]
fn a_blank_thread_that_installs_stops_after_the_install(cx: &mut TestAppContext) {
    for ending in [
        installed(),
        UpdateInstallState::Failed { message: "checksum mismatch".into() },
    ] {
        let desktop = open(cx);
        desktop.view.update(cx, |view, cx| assert!(view.open_blank_thread(cx)));
        let mut blank = take_launched().unwrap();
        connect(&mut blank, cx);
        desktop.view.update(cx, |view, _| view.session_load.session_request = None);
        start_install(&desktop, &blank.events, cx);
        assert!(select(&desktop, "thread-b", cx));
        assert!(!is_stopped(&mut blank), "leaving must not abort the install");

        deliver(&blank.events, BackendEvent::UpdateInstallProgress(ending.clone()));
        cx.run_until_parked();
        assert!(is_stopped(&mut blank));
        deliver(&blank.events, BackendEvent::Exited { status: Some(0), authentication_required: false });
        cx.run_until_parked();
        assert_eq!(install_state(&desktop, cx), ending, "the stop is no failure of the install");
    }
}

#[gpui_kit::test]
fn a_refused_install_does_not_keep_the_service(cx: &mut TestAppContext) {
    let mut desktop = open(cx);
    desktop.view.update(cx, |view, _| view.request_update_install());
    let refused = BackendEvent::Response {
        method: method::UPDATE_INSTALL.into(),
        result: None,
        error: Some("nothing to install".into()),
    };
    deliver(&desktop.running.events, refused);
    finish_turn(&desktop, cx);
    assert!(select(&desktop, "thread-a", cx));
    finish_open(&mut take_launched().unwrap(), "thread-a", cx);
    desktop.view.update(cx, |view, cx| view.close_tab("thread-b", cx));
    assert!(is_stopped(&mut desktop.running));
}
