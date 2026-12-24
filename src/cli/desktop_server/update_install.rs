//! In-app update install for the desktop client.
//!
//! `update/status` is deliberately read-only, so a client cannot observe a
//! release newer than the service's cached check by clicking "Check for
//! updates". This module adds the two missing halves: a live network check
//! (`update/check`) and an install (`update/install`) that streams
//! `update/installProgress` notifications while it runs.
//!
//! The install replaces the whole app bundle — the same thing
//! `vtcode desktop --install` does — because the running app spawns its
//! service from inside that bundle, so replacing only the helper would leave
//! the GUI binary stale and report a version the user never received.

use std::sync::Mutex;

use anyhow::{Context, Result};
use tracing::{info, warn};

use super::catalog::sanitize_public_error;
use super::send_notification;
use super::{OutboundNotification, ServiceContext};
use crate::updater::{
    DesktopInstallOutcome, UpdateProgress, Updater, default_install_dir, desktop_supported, existing_install_dir,
    install_desktop_app_with_progress,
};
use vtcode_desktop_protocol::{UpdateInstallState, method};

/// Install state shared with `update/status`, so every status response — and
/// every progress notification — reports the same phase. A `Mutex` (not an
/// async lock) because every access is a non-awaiting copy.
static INSTALL_STATE: Mutex<UpdateInstallState> = Mutex::new(UpdateInstallState::Idle);

/// The install state to report to clients.
pub(super) fn install_state() -> UpdateInstallState {
    INSTALL_STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

fn set_install_state(state: UpdateInstallState) {
    *INSTALL_STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = state;
}

/// Test seam: drive the shared install state without running an install, so
/// dispatch tests can cover the concurrent-install refusal without touching
/// the network or the app bundle.
#[cfg(test)]
pub(super) fn set_test_install_state(state: UpdateInstallState) {
    set_install_state(state);
}

/// Whether an install is currently in flight. Callers use this to refuse a
/// second concurrent install rather than racing two bundle replacements.
pub(super) fn install_in_flight() -> bool {
    install_state().is_in_flight()
}

/// Re-run the update check against GitHub and return the refreshed status.
///
/// Unlike [`super::update_status_snapshot`], this performs network I/O, so a
/// release published after the service's cached check becomes visible without
/// waiting for the configured interval. Errors propagate: a failed check is
/// reported to the user instead of silently re-serving a stale cache.
pub(super) async fn check_for_updates() -> Result<()> {
    // Upper bound for the whole check: the service request loop only drains
    // notifications between requests, so an unbounded check would stall every
    // other desktop surface for the duration of a GitHub API outage (the
    // shared retry budget spans minutes by design). The About row already
    // renders a Checking state, so a timeout surfaces as a failed check there.
    const UPDATE_CHECK_TIMEOUT_SECS: u64 = 30;
    check_for_updates_with_timeout(std::time::Duration::from_secs(UPDATE_CHECK_TIMEOUT_SECS)).await
}

/// The check itself, with the deadline as a parameter so tests can pin the
/// timeout path without waiting out the production bound.
async fn check_for_updates_with_timeout(timeout: std::time::Duration) -> Result<()> {
    // Reserve a slice of the overall deadline for the best-effort notes
    // backfill. Its retry policy spans minutes, so sharing one deadline with
    // the refresh could turn an already-successful check into a reported
    // timeout when GitHub is throttled.
    const NOTES_BACKFILL_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);
    let refresh_budget = timeout.saturating_sub(NOTES_BACKFILL_BUDGET);
    check_with_backfill(
        refresh_budget,
        NOTES_BACKFILL_BUDGET,
        async {
            // The check behind `/update`: an explicit request runs even when
            // automatic checks are off.
            let mut updater = Updater::new(env!("CARGO_PKG_VERSION")).context("failed to initialize updater")?;
            updater.check_for_updates().await.map(|_| ())
        },
        // External installs never seeded the running version's notes. Fetch
        // them into the install slot so the desktop "what's new" banner can
        // arm even while the check slot names a newer release.
        crate::updater::backfill_current_release_notes(NOTES_BACKFILL_BUDGET.as_secs()),
    )
    .await
}

/// Run the live check and the notes backfill under separate budgets. Only the
/// refresh can fail the check; the backfill is best-effort and bounded by its
/// own slice, so a slow tag fetch can never consume the check's deadline.
async fn check_with_backfill<F, B>(
    refresh_budget: std::time::Duration,
    backfill_budget: std::time::Duration,
    refresh: F,
    backfill: B,
) -> Result<()>
where
    F: Future<Output = Result<()>>,
    B: Future<Output = Result<()>>,
{
    match tokio::time::timeout(refresh_budget, refresh).await {
        Ok(result) => result?,
        Err(_) => anyhow::bail!("update check timed out"),
    }
    match tokio::time::timeout(backfill_budget, backfill).await {
        Ok(Err(err)) => tracing::debug!("could not backfill current release notes: {err}"),
        Err(_) => tracing::debug!("current release notes backfill timed out"),
        Ok(Ok(())) => {}
    }
    Ok(())
}

/// Start installing the newest release, streaming progress to `context`.
///
/// Returns the starting state immediately; the install itself runs on a
/// background task. This matters because the service request loop only drains
/// the notification queue between requests: awaiting a multi-minute download
/// inside the handler would buffer every progress tick unsent (and wedge the
/// final publish on a full queue). Idempotent while one runs: a second
/// request is refused rather than starting a competing install.
pub(super) async fn start_install(context: &ServiceContext) -> Result<UpdateInstallState> {
    if !desktop_supported() {
        anyhow::bail!("the VT Code desktop app requires macOS");
    }
    if install_in_flight() {
        anyhow::bail!("an update install is already in progress");
    }

    let starting = UpdateInstallState::Downloading { downloaded: 0, total: None };
    set_install_state(starting.clone());

    let notifications = context.notifications.clone();
    publish_progress(&notifications, starting.clone());
    tokio::spawn(async move {
        let outcome = run_install(&notifications).await;
        match outcome {
            Ok(DesktopInstallOutcome::Installed { version, needs_gatekeeper_approval, .. }) => {
                if needs_gatekeeper_approval {
                    info!(target: "vtcode.desktop", "installed bundle needs one-time Gatekeeper approval");
                }
                set_install_state(UpdateInstallState::Completed { version, needs_gatekeeper_approval });
                info!(target: "vtcode.desktop", "in-app update install completed");
            }
            Ok(DesktopInstallOutcome::UpToDate { version, .. }) => {
                set_install_state(UpdateInstallState::Completed { version, needs_gatekeeper_approval: false });
                info!(target: "vtcode.desktop", "in-app update install completed");
            }
            Err(error) => {
                // Sanitized like every other service error (secrets stripped,
                // length-capped), never the raw chain: the message renders in
                // the About row, and paths add nothing there.
                let message = sanitize_public_error(&format!("{error:#}"));
                warn!(target: "vtcode.desktop", %error, "in-app update install failed");
                set_install_state(UpdateInstallState::Failed { message });
            }
        }
        publish_progress(&notifications, install_state());
    });

    Ok(starting)
}

/// Drive the bundle install, mapping updater phases onto the wire state.
async fn run_install(notifications: &tokio::sync::mpsc::Sender<OutboundNotification>) -> Result<DesktopInstallOutcome> {
    let updater = Updater::new(env!("CARGO_PKG_VERSION")).context("failed to initialize updater")?;
    // Pin the install to the release the status snapshot offered. The service
    // owns update policy and feeds the UI that snapshot, so reading the same
    // cache here keeps consent and installation about one version even when a
    // new release is published between the check and the download.
    let expected_version = updater
        .offered_update_version()
        .context("failed to read the offered update version")?;
    // Updates install in place so a system-wide install is never duplicated
    // per-user; a fresh install lands in ~/Applications.
    let install_dir = existing_install_dir()
        .or_else(|| default_install_dir().ok())
        .context("could not resolve a desktop app install directory")?;

    let mut last_download = UpdateInstallState::Downloading { downloaded: 0, total: None };
    // Quiet terminal progress: stdout is the JSON-RPC protocol stream, so raw
    // `\r` byte counters would corrupt the next progress frame and the client
    // would drop the connection mid-download. The callback below is the sole
    // progress channel (like the TUI's `show_progress = false`).
    let outcome =
        install_desktop_app_with_progress(&updater, &install_dir, expected_version.as_ref(), false, |progress| {
            let state = match progress {
                UpdateProgress::Downloading { downloaded, total } => {
                    UpdateInstallState::Downloading { downloaded, total }
                }
                UpdateProgress::VerifyingChecksum => UpdateInstallState::Verifying,
                UpdateProgress::Extracting => UpdateInstallState::Extracting,
                UpdateProgress::ReplacingBinary => UpdateInstallState::Installing,
            };
            // `download_asset` already throttles its callback (percent change or
            // 100 ms), so every tick here is worth publishing. Dedupe exact
            // repeats only; a slow client drops ticks at the bounded queue
            // instead of slowing the install (see `publish_progress`).
            if state != last_download {
                last_download = state.clone();
                set_install_state(state.clone());
                publish_progress(notifications, state);
            }
        })
        .await?;

    Ok(outcome)
}

fn publish_progress(notifications: &tokio::sync::mpsc::Sender<OutboundNotification>, state: UpdateInstallState) {
    // A full queue means the client is not consuming. Never block here: this
    // function runs on the request path for the starting phase and on the
    // install task for the terminal phase, and waiting on a bounded queue can
    // wedge `update/install` (or leave the row showing a download forever).
    // Coalescable ticks are dropped, matching `turn_queue`'s advisory sends.
    // The terminal phase must reach the client, so it retries off the request
    // path when the queue is full rather than blocking it.
    let terminal = !state.is_in_flight();
    let params = serde_json::to_value(state).unwrap_or_default();
    let notification = OutboundNotification::Value(vtcode_desktop_protocol::Notification {
        jsonrpc: "2.0".to_string(),
        method: method::UPDATE_INSTALL_PROGRESS.to_string(),
        params: params.clone(),
    });
    match notifications.try_send(notification) {
        Ok(()) => {}
        Err(tokio::sync::mpsc::error::TrySendError::Full(_)) if terminal => {
            let notifications = notifications.clone();
            tokio::spawn(async move {
                if let Err(error) = send_notification(&notifications, method::UPDATE_INSTALL_PROGRESS, params).await {
                    warn!(target: "vtcode.desktop", %error, "failed to publish terminal update install progress");
                }
            });
        }
        Err(error) => {
            warn!(target: "vtcode.desktop", %error, "failed to publish update install progress");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    #[test]
    #[serial]
    fn a_fresh_process_reports_no_install_in_flight() {
        // The static starts `Idle`; a poison must not wedge the state either.
        set_install_state(UpdateInstallState::Idle);
        assert!(!install_in_flight());
        assert_eq!(install_state(), UpdateInstallState::Idle);
    }

    #[test]
    #[serial]
    fn completing_an_install_clears_the_in_flight_flag() {
        set_install_state(UpdateInstallState::Installing);
        assert!(install_in_flight(), "installing counts as in flight");

        set_install_state(UpdateInstallState::Completed {
            version: "0.181.8".into(),
            needs_gatekeeper_approval: true,
        });
        assert!(!install_in_flight(), "a finished install is not in flight");
        assert_eq!(
            install_state(),
            UpdateInstallState::Completed {
                version: "0.181.8".into(),
                needs_gatekeeper_approval: true
            }
        );

        set_install_state(UpdateInstallState::Idle);
    }

    #[test]
    #[serial]
    fn a_failed_install_also_clears_the_in_flight_flag() {
        set_install_state(UpdateInstallState::Failed { message: "network unreachable".into() });
        assert!(!install_in_flight(), "a failed install must not block a retry");

        set_install_state(UpdateInstallState::Idle);
    }

    /// The timeout bound is what keeps a live check from stalling the whole
    /// service request loop during a GitHub API outage. A millisecond deadline
    /// can never survive the network round trip the check needs, so this pins
    /// the timeout path without waiting out the production bound.
    #[tokio::test]
    async fn an_unanswered_check_fails_as_a_timeout() {
        let cache_dir = tempfile::tempdir().expect("cache");
        let previous = crate::updater::set_test_update_cache_dir(Some(cache_dir.path().to_path_buf()));

        let error = check_for_updates_with_timeout(std::time::Duration::from_millis(1))
            .await
            .expect_err("a 1 ms check must time out");
        assert!(error.to_string().contains("timed out"), "{error:#}");

        crate::updater::set_test_update_cache_dir(previous);
    }

    /// A full notification queue must never block the request path: the
    /// starting phase is published before `update/install` returns, so a
    /// blocking send there would wedge the whole request loop. Coalescable
    /// ticks are dropped; the terminal phase is retried off-path so the row
    /// always learns how the install ended.
    #[tokio::test]
    async fn a_full_queue_drops_progress_but_still_delivers_the_terminal_state() {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let fill = || {
            sender
                .try_send(OutboundNotification::Value(vtcode_desktop_protocol::Notification {
                    jsonrpc: "2.0".into(),
                    method: "other.method".into(),
                    params: serde_json::Value::Null,
                }))
                .expect("queue must be fillable");
        };

        fill();
        publish_progress(&sender, UpdateInstallState::Downloading { downloaded: 1, total: None });
        let filler = receiver.recv().await.expect("filler");
        assert_eq!(filler.method(), "other.method");
        assert!(receiver.try_recv().is_err(), "a dropped progress tick must not be delivered later");

        fill();
        let terminal = UpdateInstallState::Failed { message: "boom".into() };
        publish_progress(&sender, terminal.clone());
        // The retry runs on a spawned task; make room for it before waiting.
        let filler = receiver.recv().await.expect("filler");
        assert_eq!(filler.method(), "other.method");
        let delivered = tokio::time::timeout(std::time::Duration::from_secs(1), receiver.recv())
            .await
            .expect("terminal progress must not block on a full queue")
            .expect("notification");
        assert_eq!(delivered.method(), method::UPDATE_INSTALL_PROGRESS);
        assert_eq!(serde_json::from_value::<UpdateInstallState>(delivered.params()).expect("state"), terminal);
    }

    /// A throttled notes backfill must not turn an already-successful check
    /// into a reported timeout. The backfill has its own bounded slice, so the
    /// check's result is decided before it is awaited.
    #[tokio::test]
    async fn a_slow_notes_backfill_does_not_fail_a_successful_check() {
        let result = check_with_backfill(
            std::time::Duration::from_secs(1),
            std::time::Duration::from_millis(10),
            async { Ok(()) },
            async {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                Ok(())
            },
        )
        .await;
        assert!(result.is_ok(), "the backfill must be bounded independently: {result:?}");
    }
}
