use super::*;
use std::io::Read;
use std::time::Duration;

use portable_pty::{PtySize, native_pty_system};

/// Whether a reproducible launch takes the native path here.
const NATIVE: bool = cfg!(target_os = "linux");

#[cfg(target_os = "linux")]
fn is_native(child: &(dyn Child + Send + Sync)) -> bool {
    let child: &dyn Child = child;
    child.downcast_ref::<native::NativePtyChild>().is_some()
}

#[cfg(not(target_os = "linux"))]
fn is_native(_child: &(dyn Child + Send + Sync)) -> bool {
    false
}

#[expect(
    clippy::expect_used,
    reason = "test fixture: a missing PTY should fail the test loudly"
)]
fn pty() -> PtyPair {
    native_pty_system().openpty(PtySize::default()).expect("openpty")
}

/// Spawn, wait, and return (was native, exit code, terminal output).
#[expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test fixture: spawn or wait failures should fail the test loudly; `read` never exceeds the buffer"
)]
fn run(builder: CommandBuilder) -> (bool, u32, String) {
    let pair = pty();
    let mut child = spawn_in_pty(&pair, builder).expect("spawn");
    let native = is_native(child.as_ref());
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().expect("reader");
    let output = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 4096];
        // EIO (Linux) or EOF (macOS) once the child closes the terminal.
        while let Ok(read @ 1..) = reader.read(&mut chunk) {
            bytes.extend_from_slice(&chunk[..read]);
        }
        String::from_utf8_lossy(&bytes).replace("\r\n", "\n")
    });
    let status = child.wait().expect("wait");
    drop(pair.master);
    (native, status.exit_code(), output.join().expect("reader thread"))
}

fn shell(script: &str, cwd: &std::path::Path) -> CommandBuilder {
    let mut builder = CommandBuilder::new("/bin/sh");
    builder.args(["-c", script]);
    builder.cwd(cwd);
    builder
}

#[test]
fn child_owns_the_pty_as_controlling_terminal() {
    let dir = assert_fs::TempDir::new().unwrap();
    // Not bash, which is `/bin/sh` on macOS: it acquires a terminal by itself
    // and would hide a launch that did not.
    let plain_shell = ["/bin/dash", "/bin/zsh", "/bin/sh"]
        .into_iter()
        .find(|shell| std::path::Path::new(shell).exists());
    let script = "if (exec 3</dev/tty) 2>/dev/null; then echo ctty-ok; else echo no-ctty; fi; \
                  [ \"$(ps -o tpgid= -p $$ | tr -d ' ')\" = \"$$\" ] && echo foreground-leader; true";
    let mut builder = CommandBuilder::new(plain_shell.unwrap());
    builder.args(["-c", script]);
    builder.cwd(dir.path());
    let (native, code, output) = run(builder);
    assert_eq!(native, NATIVE);
    assert_eq!(code, 0);
    assert!(output.contains("ctty-ok"), "{output}");
    assert!(output.contains("foreground-leader"), "{output}");
}

/// `CommandBuilder` lists entries only as UTF-8. A non-UTF-8 value under a
/// listed key is read per key and stays native; an entry that cannot be listed
/// at all must fall back to `spawn_command` rather than vanish.
#[test]
fn non_utf8_environment_reaches_the_child() {
    use std::os::unix::ffi::OsStrExt;
    let dir = assert_fs::TempDir::new().unwrap();
    let raw = std::ffi::OsStr::from_bytes(b"v\xff");
    let script = "printf '%s' \"$VTCODE_PTY_RAW\" | od -An -tx1";

    // Unset in VT Code and hidden from the UTF-8 listing: fall back.
    let mut listed = shell(script, dir.path());
    listed.env_clear();
    listed.env("PATH", "/usr/bin:/bin");
    listed.env("VTCODE_PTY_RAW", raw);
    let listed_key_unknown = listed.iter_full_env_as_str().all(|(key, _)| key != "VTCODE_PTY_RAW");
    assert!(listed_key_unknown, "fixture: a raw value hides its entry from the UTF-8 listing");
    let (native, code, output) = run(listed);
    assert!(!native, "an entry the builder cannot list must decline the native path");
    assert_eq!(code, 0);
    assert_eq!(output.split_whitespace().collect::<Vec<_>>(), ["76", "ff"], "{output}");

    // The same variable with a UTF-8 value is listed and launches natively.
    let mut plain = shell(script, dir.path());
    plain.env_clear();
    plain.env("PATH", "/usr/bin:/bin");
    plain.env("VTCODE_PTY_RAW", "v");
    let (native, code, output) = run(plain);
    assert_eq!(native, NATIVE);
    assert_eq!(code, 0);
    assert_eq!(output.split_whitespace().collect::<Vec<_>>(), ["76"], "{output}");
}

#[test]
fn native_child_gets_exactly_the_builder_environment() {
    let dir = assert_fs::TempDir::new().unwrap();
    assert!(std::env::var_os("HOME").is_some(), "HOME must exist in the parent to prove it is not inherited");
    let mut builder = shell("printf '%s|%s|%s|%s' \"$ONLY\" \"${HOME-unset}\" \"$SHELL\" \"$(pwd -P)\"", dir.path());
    builder.env_clear();
    builder.env("ONLY", "kept");
    let expected_shell = builder.get_shell();

    let (native, _, output) = run(builder);
    assert_eq!(native, NATIVE);
    let cwd = vtcode_commons::canonicalize(dir.path()).unwrap();
    assert_eq!(output, format!("kept|unset|{expected_shell}|{}", cwd.display()));
}

#[test]
fn bare_program_resolves_through_the_builder_path() {
    let dir = assert_fs::TempDir::new().unwrap();
    std::os::unix::fs::symlink("/bin/sh", dir.path().join("vt-pty-sh")).unwrap();
    let mut builder = CommandBuilder::new("vt-pty-sh");
    builder.args(["-c", "printf '%s' \"$0\""]);
    builder.cwd(dir.path());
    builder.env("PATH", dir.path());

    let (native, code, output) = run(builder);
    assert_eq!(native, NATIVE);
    assert_eq!(code, 0);
    assert_eq!(output, "vt-pty-sh");
}

#[test]
fn kill_follows_the_hangup_then_kill_contract() {
    let dir = assert_fs::TempDir::new().unwrap();
    let pair = pty();
    // Ignores SIGHUP, so only the SIGKILL escalation can end it.
    let mut child = spawn_in_pty(&pair, shell("trap '' HUP; sleep 30", dir.path())).expect("spawn");
    assert_eq!(is_native(child.as_ref()), NATIVE);
    std::thread::sleep(Duration::from_millis(100));

    child.kill().expect("kill");
    let status = child.wait().expect("wait");
    assert!(!status.success());
    assert!(child.try_wait().expect("cached status").is_some());
}

#[test]
fn unreproducible_launches_fall_back_to_portable_pty() {
    let dir = assert_fs::TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("bin")).unwrap();
    std::os::unix::fs::symlink("/bin/sh", dir.path().join("bin/sh")).unwrap();
    // `bin/sh` is a relative path with a slash: portable-pty searches PATH for
    // it while execvp would not, so the native launcher must decline.
    let mut builder = CommandBuilder::new("bin/sh");
    builder.args(["-c", "echo fallback"]);
    builder.cwd(dir.path());
    builder.env("PATH", dir.path());

    let (native, code, output) = run(builder);
    assert!(!native);
    assert_eq!(code, 0);
    assert!(output.contains("fallback"), "{output}");
}
