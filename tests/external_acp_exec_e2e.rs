#![cfg(unix)]
#![allow(
    missing_docs,
    clippy::expect_used,
    reason = "Intentional compatibility, platform, test, or API-shape suppression."
)]
//! `vtcode exec --provider antigravity` against the scripted fake agent:
//! one plain turn, one JSON turn, and the resume refusal. No vendor binary
//! or credentials. Permission requests have no terminal to answer on, so
//! the fake agent's tool call is rejected and its text reply still returns.

use std::path::Path;
use std::process::{Command, Stdio};

fn python_available() -> bool {
    Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

struct Fixture {
    _scratch: tempfile::TempDir,
    home: std::path::PathBuf,
    workspace: std::path::PathBuf,
    config: std::path::PathBuf,
}

impl Fixture {
    fn new() -> Self {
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
        Self { _scratch: scratch, home, workspace, config }
    }

    fn run(&self, exec_args: &[&str]) -> std::process::Output {
        let mut argv: Vec<std::ffi::OsString> = vec![
            "--config".into(),
            self.config.clone().into(),
            "--provider".into(),
            "antigravity".into(),
            "--workspace".into(),
            self.workspace.clone().into(),
            "exec".into(),
        ];
        argv.extend(exec_args.iter().map(std::ffi::OsString::from));
        Command::new(env!("CARGO_BIN_EXE_vtcode"))
            .args(argv)
            .env("HOME", &self.home)
            .env("VTCODE_CONFIG", &self.home)
            .env("USER", "test")
            .current_dir(&self.workspace)
            .stdin(Stdio::null())
            .output()
            .expect("run vtcode exec")
    }
}

#[test]
fn external_acp_exec_runs_one_turn_plain_and_json() {
    if !python_available() {
        eprintln!("python3 not available, skipping the external ACP exec test");
        return;
    }
    let fixture = Fixture::new();

    let plain = fixture.run(&["create notes"]);
    let stdout = String::from_utf8_lossy(&plain.stdout);
    assert!(plain.status.success(), "plain exec failed: {stdout}\n{}", String::from_utf8_lossy(&plain.stderr));
    assert!(stdout.contains("Working"), "plain exec reply missing agent text:\n{stdout}");
    assert!(stdout.contains("done"), "plain exec reply missing completion:\n{stdout}");

    let last_message = fixture.workspace.join("last-message.txt");
    let json_run = fixture.run(&[
        "--json",
        "--last-message-file",
        last_message.to_str().expect("path"),
        "create notes",
    ]);
    let stdout = String::from_utf8_lossy(&json_run.stdout);
    assert!(
        json_run.status.success(),
        "json exec failed: {stdout}\n{}",
        String::from_utf8_lossy(&json_run.stderr)
    );
    let payload: serde_json::Value = serde_json::from_str(stdout.trim()).expect("exec json payload");
    assert_eq!(payload["provider"]["kind"], "antigravity");
    let content = payload["response"]["content"].as_str().expect("response content");
    assert!(content.contains("Working") && content.contains("done"), "json reply text:\n{content}");
    assert_eq!(
        std::fs::read_to_string(&last_message).expect("last message file"),
        content,
        "last-message file carries the reply text"
    );
}

#[test]
fn external_acp_exec_refuses_resume_dry_run_and_events() {
    if !python_available() {
        eprintln!("python3 not available, skipping the external ACP exec test");
        return;
    }
    let fixture = Fixture::new();

    for args in [
        vec!["resume", "--last", "again"],
        vec!["--dry-run", "plan it"],
        vec!["--events", "events.jsonl", "create notes"],
    ] {
        let refused = fixture.run(&args);
        let combined =
            format!("{}{}", String::from_utf8_lossy(&refused.stdout), String::from_utf8_lossy(&refused.stderr));
        assert!(!refused.status.success(), "exec {args:?} must refuse presets:\n{combined}");
        assert!(
            combined.contains("does not support the external ACP agent"),
            "exec {args:?} refusal lacks guidance:\n{combined}"
        );
    }
}
