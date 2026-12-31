#![cfg(unix)]
#![allow(
    missing_docs,
    clippy::expect_used,
    reason = "Intentional compatibility, platform, test, or API-shape suppression."
)]
//! The inline TUI driving an external ACP agent in a real terminal: the
//! built `vtcode` binary runs `--provider antigravity` against the scripted
//! fake agent under a pseudo-terminal. No vendor binary or credentials.

use std::path::Path;
use std::process::Command;

/// Drives the TUI in a PTY: wait for the session banner, submit a prompt,
/// wait for the permission overlay, move from the preselected rejection up
/// to "Allow", confirm, wait for the reply, then `/exit`. Prints a JSON
/// summary; writes the escape-stripped screen stream to the output path.
const DRIVER: &str = r#"
import json, os, pty, fcntl, termios, struct, select, sys, time, signal, re
binary, config, workspace, home, out = sys.argv[1:6]
pid, fd = pty.fork()
if pid == 0:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 30, 110, 0, 0))
    env = {'PATH': os.environ['PATH'], 'TERM': 'xterm-256color', 'HOME': home, 'VTCODE_CONFIG': home, 'USER': 'test'}
    os.chdir(workspace)
    os.execve(binary, [binary, '--config', config, '--provider', 'antigravity', '--workspace', workspace], env)
data = bytearray()
def pump(seconds, until=None):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if select.select([fd], [], [], 0.05)[0]:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                return False
            if not chunk:
                return False
            data.extend(chunk)
            if b'\x1b[6n' in chunk:
                os.write(fd, b'\x1b[1;1R')
            if until is not None and until in data:
                return True
    return False
def plain():
    text = re.sub(rb'\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b[()][A-Z0-9]|\x1b[=>78]', b'\n', bytes(data))
    return text.decode('utf-8', 'replace')
steps = {}
steps['session'] = pump(30, b'fake-session-1')
os.write(fd, b'create notes')
pump(1)
os.write(fd, b'\r')
steps['overlay'] = pump(20, b'Antigravity permission')
pump(1)
os.write(fd, b'\x1b[A')
pump(0.5)
os.write(fd, b'\r')
steps['reply'] = pump(20, b'done')
pump(1)
os.write(fd, b'/exit')
pump(0.5)
os.write(fd, b'\r')
exited = False
end = time.monotonic() + 15
while time.monotonic() < end:
    pump(0.2)
    finished, status = os.waitpid(pid, os.WNOHANG)
    if finished:
        exited = True
        break
if not exited:
    os.kill(pid, signal.SIGKILL)
    _, status = os.waitpid(pid, 0)
os.close(fd)
open(out, 'w').write(plain())
print(json.dumps({'steps': steps, 'exited': exited, 'code': os.waitstatus_to_exitcode(status)}))
"#;

/// Drives the TUI in a PTY: submit a prompt, wait for the permission
/// overlay, press Ctrl+C once, then prove the session survived by running a
/// second turn to completion. Prints a JSON summary; writes the
/// escape-stripped screen stream to the output path.
const CTRL_C_DRIVER: &str = r#"
import json, os, pty, fcntl, termios, struct, select, sys, time, signal, re
binary, config, workspace, home, out = sys.argv[1:6]
pid, fd = pty.fork()
if pid == 0:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 30, 110, 0, 0))
    env = {'PATH': os.environ['PATH'], 'TERM': 'xterm-256color', 'HOME': home, 'VTCODE_CONFIG': home, 'USER': 'test'}
    os.chdir(workspace)
    os.execve(binary, [binary, '--config', config, '--provider', 'antigravity', '--workspace', workspace], env)
data = bytearray()
def read_chunk():
    if select.select([fd], [], [], 0.05)[0]:
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            return False
        if not chunk:
            return False
        data.extend(chunk)
        if b'\x1b[6n' in chunk:
            os.write(fd, b'\x1b[1;1R')
    return True
def pump(seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if not read_chunk():
            return False
    return True
def pump_until(needle, seconds, start=0):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if needle in data[start:]:
            return True
        if not read_chunk():
            return False
    return needle in data[start:]
def submit(text):
    os.write(fd, text.encode())
    pump(1)
    os.write(fd, b'\r')
def plain():
    text = re.sub(rb'\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b[()][A-Z0-9]|\x1b[=>78]', b'\n', bytes(data))
    return text.decode('utf-8', 'replace')
steps = {}
steps['session'] = pump_until(b'fake-session-1', 30)
submit('create notes')
steps['overlay'] = pump_until(b'Antigravity permission', 20)
mark = len(data)
os.write(fd, b'\x03')
steps['cancelled'] = pump_until(b'Turn cancelled', 20, mark)
pump(1)
mark = len(data)
submit('create notes')
steps['overlay2'] = pump_until(b'Antigravity permission', 20, mark)
pump(1)
os.write(fd, b'\x1b[A')
pump(0.5)
os.write(fd, b'\r')
mark = len(data)
steps['reply'] = pump_until(b'done', 20, mark)
pump(1)
os.write(fd, b'/exit')
pump(0.5)
os.write(fd, b'\r')
exited = False
end = time.monotonic() + 15
while time.monotonic() < end:
    pump(0.2)
    finished, status = os.waitpid(pid, os.WNOHANG)
    if finished:
        exited = True
        break
if not exited:
    os.kill(pid, signal.SIGKILL)
    _, status = os.waitpid(pid, 0)
os.close(fd)
open(out, 'w').write(plain())
print(json.dumps({'steps': steps, 'exited': exited, 'code': os.waitstatus_to_exitcode(status)}))
"#;

/// Drives a native (Ollama) TUI in a PTY: open `/model`, search-filter the
/// Codex preset and confirm the "applies from your next session" selection,
/// then filter Antigravity and confirm the same.
/// Prints a JSON summary; writes the escape-stripped screen stream to the
/// output path. The picker is a native-session surface: external hosts
/// treat `/model` as an unknown command by design.
const PICKER_DRIVER: &str = r#"
import json, os, pty, fcntl, termios, struct, select, sys, time, signal, re
binary, config, workspace, home, out = sys.argv[1:6]
pid, fd = pty.fork()
if pid == 0:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 30, 110, 0, 0))
    env = {'PATH': os.environ['PATH'], 'TERM': 'xterm-256color', 'HOME': home, 'VTCODE_CONFIG': home, 'USER': 'test', 'OLLAMA_HOST': 'http://127.0.0.1:9'}
    os.chdir(workspace)
    os.execve(binary, [binary, '--config', config, '--provider', 'ollama', '--workspace', workspace], env)
data = bytearray()
def read_chunk():
    if select.select([fd], [], [], 0.05)[0]:
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            return False
        if not chunk:
            return False
        data.extend(chunk)
        if b'\x1b[6n' in chunk:
            os.write(fd, b'\x1b[1;1R')
    return True
def pump(seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if not read_chunk():
            return False
    return True
def pump_until(needle, seconds, start=0):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if needle in data[start:]:
            return True
        if not read_chunk():
            return False
    return needle in data[start:]
def pump_until_shown(needle, seconds, start):
    # The terminal rewrites only the cells that changed, so a line that is on
    # the screen can arrive in pieces. A new size makes it draw every line whole.
    end = time.monotonic() + seconds
    width = 110
    while time.monotonic() < end:
        if pump_until(needle, 2, start):
            return True
        width = 111 if width == 110 else 110
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 30, width, 0, 0))
    return False
def open_picker():
    mark = len(data)
    os.write(fd, b'/model')
    pump(1)
    os.write(fd, b'\r')
    return pump_until(b'Type to filter', 25, mark)
def plain():
    text = re.sub(rb'\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b[()][A-Z0-9]|\x1b[=>78]', b'\n', bytes(data))
    return text.decode('utf-8', 'replace')
steps = {}
steps['boot'] = pump_until(b'Type a request', 40)
steps['picker1'] = open_picker()
os.write(fd, b'codex-acp')
pump(1)
steps['filtered-codex'] = pump_until(b'Codex (ACP adapter)', 15)
mark = len(data)
os.write(fd, b'\r')
steps['selected-codex'] = pump_until_shown(b'Codex (ACP adapter). It applies from your next session', 20, mark)
pump(1)
steps['picker2'] = open_picker()
mark = len(data)
os.write(fd, b'antigravity')
pump(1)
steps['filtered-agy'] = pump_until(b'Antigravity', 15, mark)
os.write(fd, b'\r')
steps['selected'] = pump_until_shown(b'Antigravity. It applies from your next session', 20, mark)
pump(1)
os.write(fd, b'/exit')
pump(0.5)
os.write(fd, b'\r')
exited = False
end = time.monotonic() + 15
while time.monotonic() < end:
    pump(0.2)
    finished, status = os.waitpid(pid, os.WNOHANG)
    if finished:
        exited = True
        break
if not exited:
    os.kill(pid, signal.SIGKILL)
    _, status = os.waitpid(pid, 0)
os.close(fd)
open(out, 'w').write(plain())
print(json.dumps({'steps': steps, 'exited': exited, 'code': os.waitstatus_to_exitcode(status)}))
"#;

fn python_available() -> bool {
    Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn external_acp_tui_streams_a_turn_and_answers_the_permission_overlay() {
    if !python_available() {
        eprintln!("python3 not available, skipping the external ACP TUI test");
        return;
    }
    let scratch = tempfile::tempdir().expect("scratch");
    let home = scratch.path().join("home");
    let workspace = scratch.path().join("workspace");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(workspace.join(".vtcode")).expect("workspace");
    std::fs::write(workspace.join(".vtcode/.keep"), "").expect("workspace marker");
    let fake_agent = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp_external/fake_agent.py");
    let config = scratch.path().join("vtcode.toml");
    std::fs::write(
        &config,
        format!(
            "[agent]\nprovider = \"antigravity\"\n\n[agent.external_acp]\ncommand = \"python3\"\nargs = [\"-I\", {:?}]\n",
            fake_agent.to_string_lossy()
        ),
    )
    .expect("config");
    let screen = scratch.path().join("screen.txt");

    let output = Command::new("python3")
        .args(["-I", "-c", DRIVER])
        .arg(env!("CARGO_BIN_EXE_vtcode"))
        .arg(&config)
        .arg(&workspace)
        .arg(&home)
        .arg(&screen)
        .output()
        .expect("run the PTY driver");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "driver failed: {stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).expect("driver summary");
    let screen = std::fs::read_to_string(&screen).expect("screen capture");
    for step in ["session", "overlay", "reply"] {
        assert_eq!(summary["steps"][step], true, "step {step} did not happen:\n{screen}");
    }
    assert_eq!(summary["exited"], true, "/exit ends the session:\n{screen}");
    assert_eq!(summary["code"], 0, "{screen}");

    // The overlay carries the agent's own labels, and the answer reached the
    // agent: it reports `created` only for the allow option.
    let position = |needle: &str| screen.find(needle).unwrap_or_else(|| panic!("missing {needle:?}:\n{screen}"));
    let banner = position("fake-session-1");
    let overlay = position("Antigravity permission");
    assert!(screen.contains("Allow") && screen.contains("Deny"), "{screen}");
    let created = position("created");
    let reply = screen.get(created..).and_then(|rest| rest.find("done"));
    assert!(banner < overlay && overlay < created && reply.is_some(), "{screen}");
    assert!(!screen.contains("denied"), "the allow answer must not reach the agent as a rejection:\n{screen}");
}

/// One Ctrl+C press during a turn must cancel that turn (the pending
/// permission is answered cancelled and the agent ends the turn), not
/// abandon it: the session stays alive and the next prompt runs.
#[test]
fn external_acp_tui_ctrl_c_cancels_the_turn_without_ending_the_session() {
    if !python_available() {
        eprintln!("python3 not available, skipping the external ACP TUI test");
        return;
    }
    let scratch = tempfile::tempdir().expect("scratch");
    let home = scratch.path().join("home");
    let workspace = scratch.path().join("workspace");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(workspace.join(".vtcode")).expect("workspace");
    std::fs::write(workspace.join(".vtcode/.keep"), "").expect("workspace marker");
    let fake_agent = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp_external/fake_agent.py");
    let config = scratch.path().join("vtcode.toml");
    std::fs::write(
        &config,
        format!(
            "[agent]\nprovider = \"antigravity\"\n\n[agent.external_acp]\ncommand = \"python3\"\nargs = [\"-I\", {:?}]\n",
            fake_agent.to_string_lossy()
        ),
    )
    .expect("config");
    let screen_path = scratch.path().join("screen.txt");

    let output = Command::new("python3")
        .args(["-I", "-c", CTRL_C_DRIVER])
        .arg(env!("CARGO_BIN_EXE_vtcode"))
        .arg(&config)
        .arg(&workspace)
        .arg(&home)
        .arg(&screen_path)
        .output()
        .expect("run the PTY driver");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "driver failed: {stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).expect("driver summary");
    let screen = std::fs::read_to_string(&screen_path).expect("screen capture");
    for step in ["session", "overlay", "cancelled", "overlay2", "reply"] {
        assert_eq!(summary["steps"][step], true, "step {step} did not happen:\n{screen}");
    }
    assert_eq!(summary["exited"], true, "/exit ends the session:\n{screen}");
    assert_eq!(summary["code"], 0, "{screen}");

    // The cancelled turn reached the agent as a rejection, the second turn
    // asked again, and its allow answer completed the reply.
    let position = |needle: &str| screen.find(needle).unwrap_or_else(|| panic!("missing {needle:?}:\n{screen}"));
    let overlay = position("Antigravity permission");
    let denied = position("denied");
    let cancelled = position("Turn cancelled");
    let after_first_overlay = screen
        .get(overlay + 1..)
        .unwrap_or_else(|| panic!("overlay offset out of bounds:\n{screen}"));
    let second_overlay = after_first_overlay
        .find("Antigravity permission")
        .map(|offset| offset + overlay + 1)
        .unwrap_or_else(|| panic!("missing the second permission overlay:\n{screen}"));
    let created = position("created");
    assert!(
        overlay < denied && denied < cancelled && cancelled < second_overlay && second_overlay < created,
        "expected overlay, denial, cancellation, second overlay, creation in order:\n{screen}"
    );
    let reply = screen.get(created..).and_then(|rest| rest.find("done"));
    assert!(reply.is_some(), "the second turn completed after the cancel:\n{screen}");
}

/// The `/model` picker lists external agents in a real terminal: selecting
/// Codex (ACP adapter) and Antigravity each confirm the preset applies
/// from the next session. Driven from a native Ollama session, which boots
/// with no server and no API key; the picker is a native-session surface
/// (external hosts reject `/model`).
#[test]
fn external_acp_model_picker_lists_presets_and_selects_external_agents() {
    if !python_available() {
        eprintln!("python3 not available, skipping the external ACP picker test");
        return;
    }
    let scratch = tempfile::tempdir().expect("scratch");
    let home = scratch.path().join("home");
    let workspace = scratch.path().join("workspace");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(workspace.join(".vtcode")).expect("workspace");
    std::fs::write(workspace.join(".vtcode/.keep"), "").expect("workspace marker");
    let config = scratch.path().join("vtcode.toml");
    std::fs::write(&config, "[agent]\nprovider = \"ollama\"\n").expect("config");
    let screen_path = scratch.path().join("screen.txt");

    let output = Command::new("python3")
        .args(["-I", "-c", PICKER_DRIVER])
        .arg(env!("CARGO_BIN_EXE_vtcode"))
        .arg(&config)
        .arg(&workspace)
        .arg(&home)
        .arg(&screen_path)
        .output()
        .expect("run the PTY driver");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "driver failed: {stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).expect("driver summary");
    let screen = std::fs::read_to_string(&screen_path).expect("screen capture");
    for step in [
        "boot",
        "picker1",
        "filtered-codex",
        "selected-codex",
        "picker2",
        "filtered-agy",
        "selected",
    ] {
        assert_eq!(summary["steps"][step], true, "step {step} did not happen:\n{screen}");
    }
    assert_eq!(summary["exited"], true, "/exit ends the session:\n{screen}");
    assert_eq!(summary["code"], 0, "{screen}");

    // Both preset confirmations appear, Codex first (it was filtered and
    // selected first), each with the next-session wording.
    let position = |needle: &str| screen.find(needle).unwrap_or_else(|| panic!("missing {needle:?}:\n{screen}"));
    let codex_confirmation = position("Selected external agent Codex (ACP adapter). It applies from your next session");
    let antigravity_confirmation = position("Selected external agent Antigravity. It applies from your next session");
    assert!(codex_confirmation < antigravity_confirmation, "Codex confirmation first:\n{screen}");
}
