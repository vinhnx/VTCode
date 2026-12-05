//! Keep a PTY's slave side open until its child exits.
//!
//! On macOS, closing the last slave descriptor discards output the master has
//! not read yet. The child closes its descriptors on exit, so once the parent
//! has dropped its own copy, a command that exits before the reader thread is
//! scheduled loses its output entirely. While the parent still holds the
//! slave, the child's exit instead waits for its output to be read. Holding
//! the slave until the child exits, then dropping it, keeps every byte and
//! still lets the reader reach EOF.

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use portable_pty::SlavePty;

use super::PtySessionHandle;

/// A slave handle kept open until its child exits; `None` where the platform
/// does not need it.
pub(super) type HeldSlave = Option<Box<dyn SlavePty + Send>>;

/// Keep the slave on Unix, where dropping it early can discard output. Other
/// platforms drop it right away, as before.
pub(super) fn hold(slave: Box<dyn SlavePty + Send>) -> HeldSlave {
    if cfg!(unix) {
        Some(slave)
    } else {
        drop(slave);
        None
    }
}

/// Release `slave` once `session`'s child exits or the session is dropped.
pub(super) fn release_after_session_exit(session: &Arc<PtySessionHandle>, slave: HeldSlave) {
    let Some(slave) = slave else {
        return;
    };
    let session = Arc::downgrade(session);
    release_slave_after_exit(slave, move || {
        session
            .upgrade()
            .map(|session| matches!(session.child.lock().try_wait(), Ok(None)))
    });
}

/// How often the watcher polls the child for exit.
const EXIT_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Hold `slave` while `child_running` returns `Some(true)`. `Some(false)` means
/// the child exited and `None` means the session is gone; either releases it.
pub(super) fn release_slave_after_exit(
    slave: Box<dyn SlavePty + Send>,
    mut child_running: impl FnMut() -> Option<bool> + Send + 'static,
) {
    let spawned = thread::Builder::new()
        .name("vtcode-pty-slave-release".to_string())
        .spawn(move || {
            let _slave = slave;
            while child_running() == Some(true) {
                thread::sleep(EXIT_POLL_INTERVAL);
            }
        });
    if let Err(error) = spawned {
        // Without the watcher the slave is dropped here, which is the
        // previous behavior: output from a fast exit may be lost, but the
        // session still reaches EOF.
        tracing::warn!(%error, "failed to spawn PTY slave release watcher");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::Read;
    use std::sync::mpsc;

    use parking_lot::Mutex;
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};

    use super::*;

    const MARKER: &str = "slave-release-kept-output";

    /// Run `printf MARKER`, start reading only after `reader_delay`, and
    /// return what the reader saw before EOF or a 5 s timeout.
    fn late_reader_output(hold_slave: bool, reader_delay: Duration) -> String {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("open pty");
        let mut command = CommandBuilder::new("printf");
        command.arg(MARKER);
        let child = Arc::new(Mutex::new(pair.slave.spawn_command(command).expect("spawn")));
        if hold_slave {
            let watched = Arc::clone(&child);
            release_slave_after_exit(pair.slave, move || Some(matches!(watched.lock().try_wait(), Ok(None))));
        } else {
            drop(pair.slave);
            // Nothing holds the slave, so the child exits and is reaped before
            // anyone reads its output.
            let _ = child.lock().wait();
        }
        thread::sleep(reader_delay);
        let mut reader = pair.master.try_clone_reader().expect("clone reader");
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut collected = Vec::new();
            let mut buffer = [0_u8; 256];
            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                collected.extend_from_slice(&buffer[..read]);
                if String::from_utf8_lossy(&collected).contains(MARKER) {
                    break;
                }
            }
            let _ = sender.send(String::from_utf8_lossy(&collected).into_owned());
        });
        receiver.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
    }

    /// Guards that holding the slave keeps a late reader's output and does not
    /// deadlock the child's exit. The production race depends on scheduler
    /// load, so this cannot fail deterministically without the watcher.
    #[test]
    fn held_slave_keeps_output_for_a_late_reader() {
        assert!(late_reader_output(true, Duration::from_millis(300)).contains(MARKER));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn dropped_slave_loses_output_for_a_late_reader() {
        // Documents the platform behavior the watcher exists for.
        assert!(!late_reader_output(false, Duration::from_millis(300)).contains(MARKER));
    }

    #[test]
    fn watcher_releases_the_slave_once_the_session_is_gone() {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("open pty");
        let (sender, receiver) = mpsc::channel::<()>();
        release_slave_after_exit(pair.slave, move || {
            let _ = sender.send(());
            None
        });
        assert!(receiver.recv_timeout(Duration::from_secs(5)).is_ok(), "watcher polled once");
        // The watcher returned after one poll; reading the master now ends at
        // EOF instead of blocking on an open slave.
        let mut reader = pair.master.try_clone_reader().expect("clone reader");
        let (done_sender, done_receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut buffer = [0_u8; 16];
            let _ = done_sender.send(reader.read(&mut buffer).map(|read| read == 0).unwrap_or(true));
        });
        assert_eq!(done_receiver.recv_timeout(Duration::from_secs(5)), Ok(true));
    }
}
