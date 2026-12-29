#![cfg(unix)]
//! Terminal title bytes written by a real TUI session, from its first frame.

use anyhow::Context;
use std::process::Command;

const CAPTURE: &str = r#"
import os, pty, fcntl, termios, struct, select, sys, time, signal
pid, fd = pty.fork()
if pid == 0:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 100, 0, 0))
    env = dict(os.environ, TERM='xterm-256color', VTCODE_TITLE_PTY_ITEMS=sys.argv[2])
    os.execve(sys.argv[1], [sys.argv[1], '--exact', 'startup_title_follows_the_configured_items', '--nocapture'], env)
data = bytearray()
deadline = time.monotonic() + 15
while time.monotonic() < deadline:
    if select.select([fd], [], [], 0.1)[0]:
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            break
        if not chunk:
            break
        data.extend(chunk)
        if b'\x1b[6n' in chunk:
            os.write(fd, b'\x1b[1;1R')
else:
    os.kill(pid, signal.SIGKILL)
_, status = os.waitpid(pid, 0)
os.close(fd)
sys.stdout.buffer.write(data)
sys.exit(os.waitstatus_to_exitcode(status))
"#;

/// The first title is written before the session handles any command, so the
/// items must arrive with the session options. An empty list turns title
/// management off, and the title set by the shell or tmux must survive startup.
#[test]
fn startup_title_follows_the_configured_items() {
    if let Ok(items) = std::env::var("VTCODE_TITLE_PTY_ITEMS") {
        run_child(&items).expect("PTY child lifecycle");
        return;
    }
    let executable = std::env::current_exe().unwrap();
    for (items, expected) in [
        ("", vec![]),
        ("app-name", vec!["Title Fixture"]),
        ("status,project", vec!["Ready | demo-project"]),
    ] {
        let output = Command::new("python3")
            .args(["-c", CAPTURE])
            .arg(&executable)
            .arg(items)
            .output()
            .unwrap();
        let raw = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "`{items}` capture failed: {raw}");
        assert!(raw.contains("\x1b[?1049h"), "`{items}` must start the TUI");
        let titles: Vec<_> = raw
            .split("\x1b]2;")
            .skip(1)
            .map(|part| part.split('\x07').next().unwrap())
            .filter(|title| !title.is_empty())
            .collect();
        assert_eq!(titles, expected, "titles for `{items}`");
    }
}

fn run_child(items: &str) -> anyhow::Result<()> {
    use vtcode_ui::tui::app::{SessionOptions, SessionSurface, spawn_session_with_options};
    let runtime = tokio::runtime::Runtime::new().context("building title PTY test runtime")?;
    runtime.block_on(async {
        let mut session = spawn_session_with_options(
            Default::default(),
            SessionOptions {
                surface_preference: SessionSurface::Alternate,
                app_name: "Title Fixture".to_string(),
                workspace_root: Some("/tmp/demo-project".into()),
                terminal_title_items: Some(
                    items.split(',').filter(|item| !item.is_empty()).map(str::to_string).collect(),
                ),
                ..Default::default()
            },
        )
        .context("starting title PTY test TUI")?;
        session.clone_inline_handle().shutdown();
        anyhow::ensure!(session.wait_for_exit(std::time::Duration::from_secs(8)).await, "TUI did not exit");
        Ok(())
    })
}
