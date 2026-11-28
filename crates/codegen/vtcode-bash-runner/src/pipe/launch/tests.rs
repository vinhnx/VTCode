use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::time::Duration;

use nix::unistd::{Pid, getpgid, getsid};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn prepared(
    program: &str,
    args: &[&str],
    cwd: &Path,
    env: &[(&str, &str)],
    stdin_mode: PipeStdinMode,
) -> PreparedLaunch {
    PreparedLaunch {
        program: program.into(),
        argv0: program.into(),
        args: args.iter().map(OsString::from).collect(),
        env: env
            .iter()
            .map(|(key, value)| (OsString::from(key), OsString::from(value)))
            .collect(),
        cwd: cwd.to_path_buf(),
        stdin_mode,
    }
}

async fn stdout_of(launched: &mut LaunchedChild) -> String {
    let mut out = String::new();
    let Some(mut stdout) = launched.stdout.take() else {
        return out;
    };
    if let Err(error) = stdout.read_to_string(&mut out).await {
        out = format!("<read error: {error}>");
    }
    out
}

#[tokio::test]
async fn native_child_runs_in_a_new_session_as_group_leader() {
    let dir = assert_fs::TempDir::new().unwrap();
    let launch_spec = prepared("/bin/sh", &["-c", "read line"], dir.path(), &[], PipeStdinMode::Piped);
    let mut launched = launch(&launch_spec).unwrap();
    assert!(matches!(launched.child, PipeChild::Native(_)), "posix_spawn path must be used");

    let pid = Pid::from_raw(i32::try_from(launched.child.id().unwrap()).unwrap());
    assert_eq!(getsid(Some(pid)).unwrap(), pid, "child leads its own session");
    assert_eq!(getpgid(Some(pid)).unwrap(), pid, "child leads its own process group");
    assert_ne!(getsid(None).unwrap(), pid);

    drop(launched.stdin.take());
    let _ = launched.child.wait().await.unwrap();
}

#[tokio::test]
async fn native_child_cannot_reach_a_controlling_terminal() {
    let dir = assert_fs::TempDir::new().unwrap();
    let script = "if (exec 3</dev/tty) 2>/dev/null; then echo attached; else echo detached; fi";
    let launch_spec = prepared("/bin/sh", &["-c", script], dir.path(), &[], PipeStdinMode::Null);
    let mut launched = launch(&launch_spec).unwrap();
    assert!(matches!(launched.child, PipeChild::Native(_)));
    assert_eq!(stdout_of(&mut launched).await, "detached\n");
    assert!(launched.child.wait().await.unwrap().success());
}

#[tokio::test]
async fn relative_program_uses_child_cwd_argv0_and_exact_env() {
    let dir = assert_fs::TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("bin")).unwrap();
    symlink("/bin/sh", dir.path().join("bin/vt-sh")).unwrap();
    assert!(std::env::var_os("HOME").is_some(), "HOME must exist in the parent to prove it is not inherited");

    let mut launch_spec = prepared(
        "./bin/vt-sh",
        &[
            "-c",
            "printf '%s|%s|%s|%s' \"$0\" \"$(pwd -P)\" \"$ONLY\" \"${HOME-unset}\"",
        ],
        dir.path(),
        &[("ONLY", "kept"), ("PATH", "/usr/bin:/bin")],
        PipeStdinMode::Null,
    );
    launch_spec.argv0 = "custom-argv0".into();
    let mut launched = launch(&launch_spec).unwrap();
    assert!(matches!(launched.child, PipeChild::Native(_)));

    let expected = format!("custom-argv0|{}|kept|unset", vtcode_commons::canonicalize(dir.path()).unwrap().display());
    assert_eq!(stdout_of(&mut launched).await, expected);
}

#[tokio::test]
async fn bare_program_resolves_through_child_path_not_parent_path() {
    let dir = assert_fs::TempDir::new().unwrap();
    symlink("/bin/sh", dir.path().join("vt-only-here")).unwrap();
    let launch_spec = prepared(
        "vt-only-here",
        &["-c", "echo ok"],
        dir.path(),
        &[("PATH", dir.path().to_str().unwrap())],
        PipeStdinMode::Null,
    );
    let mut launched = launch(&launch_spec).unwrap();
    assert!(matches!(launched.child, PipeChild::Native(_)));
    assert_eq!(stdout_of(&mut launched).await, "ok\n");
}

#[tokio::test]
async fn stdin_modes_match_the_command_launcher() {
    let dir = assert_fs::TempDir::new().unwrap();
    let script = "if read line; then echo \"got:$line\"; else echo eof; fi";

    let mut null = launch(&prepared("/bin/sh", &["-c", script], dir.path(), &[], PipeStdinMode::Null)).unwrap();
    assert!(null.stdin.is_none());
    assert_eq!(stdout_of(&mut null).await, "eof\n");

    let mut piped = launch(&prepared("/bin/sh", &["-c", script], dir.path(), &[], PipeStdinMode::Piped)).unwrap();
    let mut stdin = piped.stdin.take().unwrap();
    stdin.write_all(b"hello\n").await.unwrap();
    drop(stdin);
    assert_eq!(stdout_of(&mut piped).await, "got:hello\n");
}

#[tokio::test]
async fn cancelled_wait_keeps_the_child_and_reports_its_status() {
    let dir = assert_fs::TempDir::new().unwrap();
    let mut launched =
        launch(&prepared("/bin/sh", &["-c", "read line; exit 7"], dir.path(), &[], PipeStdinMode::Piped)).unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(50), launched.child.wait())
            .await
            .is_err()
    );

    drop(launched.stdin.take());
    let status = launched.child.wait().await.unwrap();
    assert_eq!(status.code(), Some(7));
    // A completed wait is cached, so waiting again is stable.
    assert_eq!(launched.child.wait().await.unwrap().code(), Some(7));
}

#[tokio::test]
async fn immediate_exit_and_stderr_are_observed() {
    let dir = assert_fs::TempDir::new().unwrap();
    let mut launched =
        launch(&prepared("/bin/sh", &["-c", "echo oops >&2; exit 3"], dir.path(), &[], PipeStdinMode::Null)).unwrap();
    let mut err = String::new();
    launched.stderr.take().unwrap().read_to_string(&mut err).await.unwrap();
    assert_eq!(err, "oops\n");
    assert_eq!(launched.child.wait().await.unwrap().code(), Some(3));
}

#[tokio::test]
async fn dropped_child_is_reaped_without_being_killed() {
    let dir = assert_fs::TempDir::new().unwrap();
    let marker = dir.path().join("finished");
    let script = format!("sleep 0.2; : > '{}'", marker.display());
    let launched = launch(&prepared(
        "/bin/sh",
        &["-c", &script],
        dir.path(),
        &[("PATH", "/usr/bin:/bin")],
        PipeStdinMode::Null,
    ))
    .unwrap();
    let pid = Pid::from_raw(i32::try_from(launched.child.id().unwrap()).unwrap());
    drop(launched);

    // Not killed: it still finishes its work; then the reaper collects it.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let reaped = matches!(
            nix::sys::wait::waitpid(pid, Some(nix::sys::wait::WaitPidFlag::WNOHANG)),
            Err(nix::errno::Errno::ECHILD)
        );
        if reaped && marker.exists() {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "child was killed or left unreaped");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn shebangless_script_falls_back_to_execvp_shell_semantics() {
    let dir = assert_fs::TempDir::new().unwrap();
    let script = dir.path().join("plain-script");
    std::fs::write(&script, "echo from-plain-script\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut launched = launch(&prepared(
        script.to_str().unwrap(),
        &[],
        dir.path(),
        &[("PATH", "/usr/bin:/bin")],
        PipeStdinMode::Null,
    ))
    .unwrap();
    assert!(matches!(launched.child, PipeChild::Tokio(_)), "ENOEXEC must defer to execvp");
    assert_eq!(stdout_of(&mut launched).await, "from-plain-script\n");
}

#[tokio::test]
async fn missing_program_reports_not_found() {
    let dir = assert_fs::TempDir::new().unwrap();
    for program in ["/nonexistent/vtcode-missing", "vtcode-missing-bare"] {
        let error = launch(&prepared(program, &[], dir.path(), &[("PATH", "/usr/bin:/bin")], PipeStdinMode::Null))
            .err()
            .expect("missing program must fail");
        let io_error = error.downcast_ref::<io::Error>().expect("io error preserved");
        assert_eq!(io_error.kind(), io::ErrorKind::NotFound, "{program}: {error:#}");
    }
}
