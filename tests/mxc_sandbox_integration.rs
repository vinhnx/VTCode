//! Enforcement tests for the Microsoft MXC sandbox on Windows.
//!
//! These resolve a policy with `SandboxManager` and run the real
//! `vtcode sandbox-exec` binary. They are skipped when MXC is not installed or
//! this version of Windows cannot enforce it; set `MXC_BIN_DIR` to run them.
#![allow(missing_docs, reason = "Platform-specific integration test.")]
#![cfg(windows)]

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use assert_cmd::cargo::cargo_bin;
use vtcode_core::sandboxing::{CommandSpec, SandboxManager, SandboxPolicy, SandboxTransformError, SensitivePath};

struct Fixture {
    _root: tempfile::TempDir,
    outside: PathBuf,
    workspace: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("root");
        let path = vtcode_commons::canonicalize(root.path()).expect("canonical root");
        let (outside, workspace) = (path.join("outside"), path.join("workspace"));
        fs::create_dir(&outside).expect("outside folder");
        fs::create_dir_all(workspace.join(".git")).expect("workspace");
        Self { _root: root, outside, workspace }
    }

    fn policy(&self) -> SandboxPolicy {
        SandboxPolicy::workspace_write(vec![self.workspace.clone()])
    }

    fn policy_hiding(&self, path: &Path) -> SandboxPolicy {
        let hidden = SensitivePath::new(path.display().to_string());
        SandboxPolicy::workspace_write_with_sensitive_paths(vec![self.workspace.clone()], vec![hidden])
    }

    /// Run a `cmd` script, or return `None` when MXC cannot run here.
    fn run(&self, policy: &SandboxPolicy, script: &str) -> Option<Output> {
        let spec = CommandSpec::new("cmd")
            .with_args(["/d", "/c", script])
            .with_cwd(&self.workspace);
        let exec_env = match SandboxManager::new()
            .with_windows_mxc(true)
            .transform(spec, policy, &self.workspace, None)
        {
            Ok(exec_env) => exec_env,
            Err(SandboxTransformError::CreationFailed(reason)) => {
                eprintln!("skipping MXC sandbox test: {reason}");
                return None;
            }
            Err(error) => panic!("transform failed: {error}"),
        };
        let output = Command::new(cargo_bin!("vtcode"))
            .args(&exec_env.args)
            .current_dir(&exec_env.cwd)
            .output()
            .expect("run vtcode sandbox-exec");
        Some(output)
    }
}

fn text(output: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

#[test]
fn normal_work_in_the_workspace_succeeds() {
    let fixture = Fixture::new();
    let Some(output) = fixture.run(&fixture.policy(), "echo hello> file.txt & type file.txt & exit 7") else {
        return;
    };
    assert_eq!(output.status.code(), Some(7), "{}", text(&output));
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "hello");
    assert!(fixture.workspace.join("file.txt").is_file());
}

#[test]
fn files_outside_the_workspace_cannot_be_written() {
    let fixture = Fixture::new();
    let target = fixture.outside.join("file.txt");
    let Some(output) = fixture.run(&fixture.policy(), &format!("echo changed> {}", target.display())) else {
        return;
    };
    assert!(!output.status.success(), "{}", text(&output));
    assert!(!target.exists());
}

#[test]
fn read_only_policy_blocks_workspace_writes() {
    let fixture = Fixture::new();
    let Some(output) = fixture.run(&SandboxPolicy::read_only(), "echo changed> file.txt") else {
        return;
    };
    assert!(!output.status.success(), "{}", text(&output));
    assert!(!fixture.workspace.join("file.txt").exists());
}

#[test]
fn protected_workspace_folders_stay_unchanged() {
    let fixture = Fixture::new();
    let config = fixture.workspace.join(".git").join("config");
    fs::write(&config, "original").expect("config");
    let script = "echo changed> .git\\config & del .git\\config & ren .git moved & mkdir .vscode";
    let Some(output) = fixture.run(&fixture.policy(), script) else {
        return;
    };
    assert_eq!(fs::read_to_string(&config).expect("config"), "original", "{}", text(&output));
    assert!(!fixture.workspace.join(".vscode").exists());
}

#[test]
fn a_hidden_file_stays_unreadable_when_its_folder_would_be_renamed() {
    let fixture = Fixture::new();
    let folder = fixture.workspace.join("app").join("settings");
    fs::create_dir_all(&folder).expect("folder");
    let hidden = folder.join("hidden.txt");
    fs::write(&hidden, "dummy-value").expect("hidden file");
    let script = "type app\\settings\\hidden.txt & ren app\\settings moved & type app\\moved\\hidden.txt & \
                  echo ok> app\\settings\\other.txt";
    let Some(output) = fixture.run(&fixture.policy_hiding(&hidden), script) else {
        return;
    };
    assert!(!text(&output).contains("dummy-value"), "{}", text(&output));
    assert_eq!(fs::read_to_string(&hidden).expect("hidden file"), "dummy-value");
    assert!(folder.join("other.txt").is_file(), "other files in the folder stay writable: {}", text(&output));
}

#[test]
fn a_writable_folder_inside_another_cannot_be_replaced() {
    let fixture = Fixture::new();
    let nested = fixture.workspace.join("nested");
    fs::create_dir(&nested).expect("nested folder");
    let policy = SandboxPolicy::workspace_write(vec![fixture.workspace.clone(), nested.clone()]);
    let script = "echo ok> nested\\file.txt & ren nested moved & rmdir /s /q nested & mkdir nested\\new";
    let Some(output) = fixture.run(&policy, script) else {
        return;
    };
    assert!(!fixture.workspace.join("moved").exists(), "{}", text(&output));
    assert!(nested.join("new").is_dir(), "the folder stays usable: {}", text(&output));
    assert!(text(&output).contains("being used by another process"), "{}", text(&output));
}

#[test]
fn network_follows_the_policy() {
    let fixture = Fixture::new();
    let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
    let port = listener.local_addr().expect("address").port();
    // Serves until the test process ends.
    let _server = std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _read = stream.read(&mut [0; 1024]);
            let _written =
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nreached");
        }
    });
    let script = format!("curl.exe -s --noproxy * --max-time 10 http://127.0.0.1:{port}/");

    let Some(blocked) = fixture.run(&SandboxPolicy::read_only(), &script) else {
        return;
    };
    assert!(!blocked.status.success() && !text(&blocked).contains("reached"), "{}", text(&blocked));

    let allowed = fixture
        .run(&SandboxPolicy::read_only_with_full_network(), &script)
        .expect("MXC is available");
    assert!(text(&allowed).contains("reached"), "{}", text(&allowed));
}

#[test]
fn an_invalid_launch_does_not_run_the_command() {
    let fixture = Fixture::new();
    let output = Command::new(cargo_bin!("vtcode"))
        .args([
            "sandbox-exec",
            "--mxc-launch",
            "{}",
            "--",
            "cmd",
            "/c",
            "echo ran> file.txt",
        ])
        .current_dir(&fixture.workspace)
        .output()
        .expect("run vtcode sandbox-exec");
    assert_eq!(output.status.code(), Some(125), "{}", text(&output));
    assert!(!fixture.workspace.join("file.txt").exists());
}
