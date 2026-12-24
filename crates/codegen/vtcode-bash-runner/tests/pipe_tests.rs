#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
//! Integration tests for pipe-based process spawning.
//!
//! These tests verify the async pipe spawning functionality works correctly
//! across different platforms.

use hashbrown::HashMap;
use std::path::Path;
use std::time::Duration;

use vtcode_bash_runner::{
    PipeSpawnOptions, PipeStdinMode, collect_output_until_exit, spawn_pipe_process, spawn_pipe_process_no_stdin,
    spawn_pipe_process_with_options,
};

fn find_python() -> Option<String> {
    for candidate in ["python3", "python"] {
        if let Ok(output) = std::process::Command::new(candidate).arg("--version").output()
            && output.status.success()
        {
            return Some(candidate.to_string());
        }
    }
    None
}

fn shell_command(script: &str) -> (String, Vec<String>) {
    if cfg!(windows) {
        let cmd = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string());
        (cmd, vec!["/C".to_string(), script.to_string()])
    } else {
        ("/bin/sh".to_string(), vec!["-c".to_string(), script.to_string()])
    }
}

#[tokio::test]
async fn test_pipe_process_echo() -> anyhow::Result<()> {
    let (program, args) = shell_command("echo hello");
    let env: HashMap<String, String> = std::env::vars().collect();

    let spawned = spawn_pipe_process(&program, &args, Path::new("."), &env, None).await?;

    let (output, code) = collect_output_until_exit(spawned.output_rx, spawned.exit_rx, 5_000).await;
    let text = String::from_utf8_lossy(&output);

    assert!(text.contains("hello"), "expected 'hello' in output: {text:?}");
    assert_eq!(code, 0, "expected exit code 0");

    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn test_pipe_process_borrowed_arg0() -> anyhow::Result<()> {
    let env = HashMap::new();
    let args = ["-c".to_string(), "printf '%s' \"$0\"".to_string()];
    let spawned = spawn_pipe_process("/bin/sh", &args, Path::new("."), &env, Some("borrowed-argv-zero")).await?;
    let (output, code) = collect_output_until_exit(spawned.output_rx, spawned.exit_rx, 5_000).await;
    assert_eq!(output, b"borrowed-argv-zero");
    assert_eq!(code, 0);

    let spawned =
        spawn_pipe_process_no_stdin("/bin/sh", &args, Path::new("."), &env, Some("no-stdin-argv-zero")).await?;
    let (output, code) = collect_output_until_exit(spawned.output_rx, spawned.exit_rx, 5_000).await;
    assert_eq!(output, b"no-stdin-argv-zero");
    assert_eq!(code, 0);
    Ok(())
}

/// OSC 7577: pipe children must never observe the resume token, whether they
/// inherit the parent environment or receive an explicit map containing it.
/// The control probe must arrive intact in both cases, proving the child ran
/// with a working environment rather than an emptied one.
#[cfg(unix)]
#[tokio::test]
#[serial_test::serial]
async fn test_pipe_child_never_receives_resume_token() -> anyhow::Result<()> {
    use vtcode_commons::program_resume::RESUME_TOKEN_ENV;

    let env_guard = vtcode_commons::env_lock::lock();
    let previous_token = std::env::var_os(RESUME_TOKEN_ENV);
    env_guard.set_var(RESUME_TOKEN_ENV, "canary-parent-token-7577");
    env_guard.set_var("VTCODE_TEST_PIPE_PROBE", "probe-intact-42");

    let script = "echo \"probe=[$VTCODE_TEST_PIPE_PROBE] token=[$OSC7577_TOKEN]\"";

    // Inherited environment path (`env: None`).
    let (program, args) = shell_command(script);
    let spawned = spawn_pipe_process_with_options(PipeSpawnOptions::new(program, ".").args(args)).await?;
    let (output, code) = collect_output_until_exit(spawned.output_rx, spawned.exit_rx, 5_000).await;
    let text = String::from_utf8_lossy(&output);
    assert_eq!(code, 0, "probe child must exit cleanly: {text:?}");
    assert!(text.contains("probe=[probe-intact-42]"), "control var must pass through: {text:?}");
    assert!(!text.contains("canary-parent-token-7577"), "resume token must be stripped: {text:?}");

    // Explicit environment path (map contains the token outright).
    let mut env = HashMap::new();
    drop(env.insert(RESUME_TOKEN_ENV.to_string(), "canary-explicit-token-7577".to_string()));
    drop(env.insert("VTCODE_TEST_PIPE_PROBE".to_string(), "probe-explicit-7".to_string()));
    let (program, args) = shell_command(script);
    let spawned = spawn_pipe_process_with_options(PipeSpawnOptions::new(program, ".").args(args).env(env)).await?;
    let (output, code) = collect_output_until_exit(spawned.output_rx, spawned.exit_rx, 5_000).await;
    let text = String::from_utf8_lossy(&output);
    assert_eq!(code, 0, "probe child must exit cleanly: {text:?}");
    assert!(text.contains("probe=[probe-explicit-7]"), "control var must pass through: {text:?}");
    assert!(!text.contains("canary-explicit-token-7577"), "resume token must be stripped: {text:?}");

    env_guard.restore_var(RESUME_TOKEN_ENV, previous_token);
    env_guard.remove_var("VTCODE_TEST_PIPE_PROBE");
    Ok(())
}

#[tokio::test]
async fn test_pipe_process_round_trips_stdin() -> anyhow::Result<()> {
    let Some(python) = find_python() else {
        eprintln!("python not found; skipping test_pipe_process_round_trips_stdin");
        return Ok(());
    };

    let args = vec![
        "-u".to_string(),
        "-c".to_string(),
        "import sys; print(sys.stdin.readline().strip())".to_string(),
    ];
    let env: HashMap<String, String> = std::env::vars().collect();

    let spawned = spawn_pipe_process(&python, &args, Path::new("."), &env, None).await?;
    let writer = spawned.session.writer_sender();
    writer.send(b"roundtrip\n".to_vec()).await?;

    let (output, code) = collect_output_until_exit(spawned.output_rx, spawned.exit_rx, 5_000).await;
    let text = String::from_utf8_lossy(&output);

    assert!(text.contains("roundtrip"), "expected pipe process to echo stdin: {text:?}");
    assert_eq!(code, 0, "expected python to exit cleanly");

    Ok(())
}

#[tokio::test]
async fn test_pipe_process_no_stdin() -> anyhow::Result<()> {
    // Test that spawn_process_no_stdin properly closes stdin
    let (program, args) = shell_command("echo no_stdin_test");
    let env: HashMap<String, String> = std::env::vars().collect();

    let spawned = spawn_pipe_process_no_stdin(&program, &args, Path::new("."), &env, None).await?;

    let (output, code) = collect_output_until_exit(spawned.output_rx, spawned.exit_rx, 5_000).await;
    let text = String::from_utf8_lossy(&output);

    assert!(text.contains("no_stdin_test"), "expected output: {text:?}");
    assert_eq!(code, 0);

    Ok(())
}

#[tokio::test]
async fn test_pipe_spawn_options() -> anyhow::Result<()> {
    let (program, args) = shell_command("echo options_test");

    let opts = PipeSpawnOptions::new(program, ".")
        .args(args)
        .stdin_mode(PipeStdinMode::Null)
        .lossless_output(true);

    let spawned = spawn_pipe_process_with_options(opts).await?;

    let (output, code) = collect_output_until_exit(spawned.output_rx, spawned.exit_rx, 5_000).await;
    let text = String::from_utf8_lossy(&output);

    assert!(text.contains("options_test"), "expected output: {text:?}");
    assert_eq!(code, 0);

    Ok(())
}

#[tokio::test]
async fn test_process_handle_terminate() -> anyhow::Result<()> {
    // Spawn a long-running process and terminate it
    let (program, args) = if cfg!(windows) {
        let cmd = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string());
        (cmd, vec!["/C".to_string(), "ping -n 100 127.0.0.1".to_string()])
    } else {
        ("/bin/sh".to_string(), vec!["-c".to_string(), "sleep 100".to_string()])
    };

    let env: HashMap<String, String> = std::env::vars().collect();
    let spawned = spawn_pipe_process(&program, &args, Path::new("."), &env, None).await?;

    // Give it a moment to start
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Terminate
    spawned.session.terminate();

    // Process should be terminated
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(spawned.session.has_exited() || spawned.session.is_writer_closed());

    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn test_pipe_process_detaches_from_parent_session() -> anyhow::Result<()> {
    let parent_sid = nix::unistd::getsid(None)?.as_raw();
    let parent_pgid = nix::unistd::getpgrp().as_raw();

    let env: HashMap<String, String> = std::env::vars().collect();
    let (program, args) = shell_command("echo $$; sleep 0.2");
    let spawned = spawn_pipe_process(&program, &args, Path::new("."), &env, None).await?;

    let mut output_rx = spawned.output_rx;
    let pid_bytes = tokio::time::timeout(Duration::from_millis(500), output_rx.recv()).await??;
    let pid_text = String::from_utf8_lossy(&pid_bytes);
    let child_pid: i32 = pid_text
        .split_whitespace()
        .next()
        .ok_or_else(|| anyhow::anyhow!("missing child pid output: {pid_text:?}"))?
        .parse()?;

    let child_sid = match nix::unistd::getsid(Some(nix::unistd::Pid::from_raw(child_pid))) {
        Ok(pid) => pid.as_raw(),
        Err(_) => {
            // Process may have already exited, which is fine
            return Ok(());
        }
    };

    let child_pgid = match nix::unistd::getpgid(Some(nix::unistd::Pid::from_raw(child_pid))) {
        Ok(pid) => pid.as_raw(),
        Err(_) => {
            // Process may have already exited, which is fine
            return Ok(());
        }
    };

    // Child should be detached via session or process group.
    assert!(
        child_sid != parent_sid || child_pgid != parent_pgid,
        "expected child to be detached (parent sid={parent_sid}, child sid={child_sid}, parent pgid={parent_pgid}, child pgid={child_pgid})"
    );

    let exit_code = spawned.exit_rx.await.unwrap_or(-1);
    assert_eq!(exit_code, 0, "expected process to exit cleanly");

    Ok(())
}

#[tokio::test]
async fn test_pipe_drains_stderr() -> anyhow::Result<()> {
    let Some(python) = find_python() else {
        eprintln!("python not found; skipping test_pipe_drains_stderr");
        return Ok(());
    };

    // Write to stderr only
    let script = "import sys; sys.stderr.write('stderr_output\\n'); sys.stderr.flush()";
    let args = vec!["-c".to_string(), script.to_string()];
    let env: HashMap<String, String> = std::env::vars().collect();

    let spawned = spawn_pipe_process(&python, &args, Path::new("."), &env, None).await?;

    let (output, code) = collect_output_until_exit(spawned.output_rx, spawned.exit_rx, 5_000).await;
    let text = String::from_utf8_lossy(&output);

    assert!(text.contains("stderr_output"), "expected stderr to be captured: {text:?}");
    assert_eq!(code, 0);

    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn test_pipe_reliable_output_preserves_high_volume_stream() -> anyhow::Result<()> {
    let script = "i=0; while [ $i -lt 20000 ]; do printf 'line-%05d\\n' \"$i\"; i=$((i+1)); done";
    let (program, args) = shell_command(script);
    let env: HashMap<String, String> = std::env::vars().collect();
    let spawned =
        spawn_pipe_process_with_options(PipeSpawnOptions::new(program, ".").args(args).env(env).lossless_output(true))
            .await?;

    let (output, code) = spawned.wait_with_output(10_000).await;
    let text = String::from_utf8_lossy(&output);

    assert_eq!(code, 0, "high-volume process should exit cleanly");
    let first_output = text.chars().take(80).collect::<String>();
    assert!(text.starts_with("line-00000\n"), "first output chunk was lost: {first_output:?}");
    assert!(text.contains("line-19999\n"), "last output chunk was lost");
    assert_eq!(text.lines().count(), 20_000);

    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn test_reliable_wait_bounds_inherited_pipe_drain_after_child_exit() -> anyhow::Result<()> {
    let (program, args) = shell_command("sleep 10 & exit 0");
    let env: HashMap<String, String> = std::env::vars().collect();
    let spawned = spawn_pipe_process_with_options(
        PipeSpawnOptions::new(program, ".")
            .args(args)
            .env(env)
            .stdin_mode(PipeStdinMode::Null)
            .lossless_output(true),
    )
    .await?;

    let result = tokio::time::timeout(Duration::from_secs(3), spawned.wait_with_output(2_000)).await?;
    let (_, code) = result;
    assert_eq!(code, 0, "the direct shell process should exit successfully");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn test_pipe_legacy_output_receiver_does_not_wait_for_reliable_consumer() -> anyhow::Result<()> {
    let script = "i=0; while [ $i -lt 20000 ]; do printf 'line-%05d\\n' \"$i\"; i=$((i+1)); done";
    let (program, args) = shell_command(script);
    let env: HashMap<String, String> = std::env::vars().collect();
    let spawned = spawn_pipe_process(&program, &args, Path::new("."), &env, None).await?;

    // This intentionally leaves `reliable_output_rx` untouched. Public legacy
    // callers must still drain the child through `output_rx` and receive its
    // exit notification without being blocked by the opt-in lossless stream.
    let (output, code) = collect_output_until_exit(spawned.output_rx, spawned.exit_rx, 10_000).await;
    let text = String::from_utf8_lossy(&output);

    assert_eq!(code, 0);
    assert!(text.starts_with("line-00000\n"));
    assert!(text.contains("line-19999\n"));

    Ok(())
}

/// Process exit drops the runtime with the wait task unfinished. The command
/// ignores the graceful signals, so only a group kill ends it and its child.
#[test]
#[cfg(unix)]
fn dropping_the_runtime_kills_an_unfinished_command_and_its_children() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let (program, args) = shell_command("trap '' TERM HUP INT; echo ready; sleep 30; echo late");
    let mut spawned =
        runtime.block_on(async { spawn_pipe_process(&program, &args, Path::new("."), &HashMap::new(), None).await })?;
    let ready =
        runtime.block_on(async { tokio::time::timeout(Duration::from_secs(5), spawned.output_rx.recv()).await })?;
    assert_eq!(ready?.as_ref(), b"ready\n");
    let group = spawned.process_id.to_string();
    // Held until the end: it stands for a session that teardown never reached.
    let _session = spawned.session;

    runtime.shutdown_background();

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let members = std::process::Command::new("ps").args(["-axo", "pgid=,stat="]).output()?.stdout;
        let alive = String::from_utf8_lossy(&members)
            .lines()
            .filter_map(|line| line.trim().split_once(char::is_whitespace))
            .any(|(pgid, stat)| pgid == group && !stat.trim().starts_with('Z'));
        if !alive {
            return Ok(());
        }
        assert!(std::time::Instant::now() < deadline, "process group {group} outlived its runtime");
        std::thread::sleep(Duration::from_millis(50));
    }
}
