use super::*;
use serde_json::json;

#[test]
fn indexed_command_parts_probe_only_seeds() {
    assert!(has_indexed_command_parts(&json!({"command.0": "ls"})));
    assert!(has_indexed_command_parts(&json!({"command.1": "ls"})));
    assert!(!has_indexed_command_parts(&json!({"command.2": "ls"})));
    assert!(!has_indexed_command_parts(&json!({"command": "ls"})));
    assert!(!has_indexed_command_parts(&json!([])));
}

#[test]
fn pure_git_diff_command_requires_diff_subcommand_without_operators() {
    let parts = |tokens: &[&str]| tokens.iter().map(|token| (*token).to_string()).collect::<Vec<_>>();

    for pure in [
        &["git", "diff"][..],
        &["git", "diff", "--stat", "--", "src/main.rs"][..],
        &["/usr/bin/git", "diff", "src/main.rs"][..],
        &["git.exe", "diff"][..],
        &["git", "-c", "color.ui=always", "diff", "--stat"][..],
        &["git", "-C", "repo", "diff"][..],
        &["git", "--no-pager", "diff"][..],
        &["git", "--git-dir=.git", "diff"][..],
        &["git", "--config-env", "FOO=BAR", "diff"][..],
        &["git", "--exec-path", "/usr/lib/git-core", "diff"][..],
        &["git", "--attr-source", "tree-ish", "diff"][..],
        &["git", "-p", "diff"][..],
    ] {
        assert!(is_pure_git_diff_command(&parts(pure)), "pure diff expected: {pure:?}");
    }

    for compound in [
        // Screenshot replay: stat, echo, diff, and a pipe in one shell command.
        &[
            "git",
            "diff",
            "--stat;",
            "echo",
            "---;",
            "git",
            "diff",
            "crates/x/unified.rs",
            "|",
            "head",
            "-c",
            "8000",
        ][..],
        &["git", "status", "--short;", "git", "diff", "--stat"][..],
        &["git", "diff", "src/main.rs", "&&", "echo", "done"][..],
        &["git", "diff", "src/main.rs", "|", "head", "-n", "5"][..],
        &["git", "diff", ">", "out.txt"][..],
        &["git", "diff", "src/main.rs>out.txt"][..],
        &["git", "diff", "src/main.rs", ">out.txt"][..],
        &["git", "diff", "src/main.rs&echo", "done"][..],
        &["git", "diff", "2>&1"][..],
        &["git", "log", "--oneline", "-3", "diff"][..],
        &["git", "status"][..],
        &["cargo", "fmt", "--all", "&&", "git", "diff", "--stat"][..],
        &["git", "diff", "src/a.rs\nrm -rf build"][..],
        &["git"][..],
        &[][..],
    ] {
        assert!(!is_pure_git_diff_command(&parts(compound)), "compound/non-diff expected: {compound:?}");
    }
}

#[test]
fn command_session_action_routes_explicit_then_fields() {
    // Explicit action wins over every field probe.
    assert_eq!(command_session_action(&json!({"action": "wait", "command": "ls", "session_id": "s"})), Some("wait"));
    // Field probes route in order: command, code, input, inspect, session.
    assert_eq!(command_session_action(&json!({"command": "ls"})), Some("run"));
    assert_eq!(command_session_action(&json!({"cmd": "ls"})), Some("run"));
    assert_eq!(command_session_action(&json!({"command.0": "ls"})), Some("run"));
    assert_eq!(command_session_action(&json!({"code": "print(1)"})), Some("code"));
    assert_eq!(command_session_action(&json!({"chars": "y"})), Some("write"));
    assert_eq!(command_session_action(&json!({"spool_path": "/tmp/x"})), Some("inspect"));
    assert_eq!(command_session_action(&json!({"session_id": "s"})), Some("poll"));
    assert_eq!(command_session_action(&json!({"s": "s"})), Some("poll"));
    // Nothing inferable stays silent.
    assert_eq!(command_session_action(&json!({"path": "a"})), None);
    assert_eq!(command_session_action(&json!({})), None);
}
