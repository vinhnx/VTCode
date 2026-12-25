use std::path::Path;

use super::*;

#[tokio::test]
async fn full_auto_allowlist_denies_outside_tools_before_auto_review() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    registry.enable_full_auto_permission(&[tools::READ_FILE.to_string()]).await;
    let mut session = create_headless_session();
    let handle = session.clone_inline_handle();
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let ctrl_c_notify = Arc::new(Notify::new());
    let permissions = PermissionsConfig::default();
    let agent_permissions = AgentPermissionsConfig::new(PermissionDefault::Auto);
    let mut provider = StaticProvider {
        responses: std::sync::Mutex::new(vec!["ALLOW".to_string()]),
    };
    let config = runtime_config();
    let history = vec![uni::Message::user("run the command".to_string())];
    let mut session_stats = SessionStats::default();

    let flow = ensure_tool_permission(
        PermissionsContextBuilder::new(&registry, &mut renderer, &handle, &mut session, &ctrl_c_state, &ctrl_c_notify)
            .with_permissions_config(&permissions)
            .with_active_agent_permissions(&agent_permissions)
            .with_auto_permission_runtime(AutoPermissionRuntimeContext {
                config: &config,
                vt_cfg: None,
                provider_client: &mut provider,
                working_history: &history,
            })
            .with_session_stats(&mut session_stats)
            .with_approval_policy(AskForApproval::OnRequest)
            .with_skip_confirmations(false)
            .build(),
        tools::UNIFIED_EXEC,
        Some(&json!({"action": "run", "command": "echo hi"})),
    )
    .await
    .expect("permission flow");

    assert_eq!(flow, ToolPermissionFlow::Denied);
    assert_eq!(
        provider.responses.lock().expect("responses lock").len(),
        1,
        "full-auto allow-list denials should not consume classifier responses"
    );
}
#[tokio::test]
async fn permanent_shell_approval_persists_segmented_commands() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    let args = json!({
        "action": "run",
        "command": ["/bin/zsh", "-lc", "git status && cargo check"],
    });

    persist_segment_approval_cache_keys(&registry, "exec_command", "exec_command", Some(&args)).await;

    assert!(
        registry
            .has_persisted_approval("git status|sandbox_permissions=\"use_default\"|additional_permissions=null")
            .await
    );
    assert!(
        registry
            .has_persisted_approval("cargo check|sandbox_permissions=\"use_default\"|additional_permissions=null")
            .await
    );
}
#[tokio::test]
async fn permanent_shell_approval_reuses_for_loop_body_commands() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    let approved_args = json!({
        "action": "run",
        "command": "cd crates/codegen/vtcode-core/src/tools/registry && for f in *.rs; do echo \"=== $f ===\"; grep -nE '^(pub )?(struct|enum|fn)' \"$f\" | head -50; done",
    });

    persist_segment_approval_cache_keys(&registry, "exec_command", "exec_command", Some(&approved_args)).await;

    let later_args = json!({
        "action": "run",
        "command": "cd crates/codegen/vtcode-core/src/tools/registry && for f in approval_recorder.rs assembly.rs; do echo \"=== $f ===\"; grep -nE '^(pub )?(struct|enum|fn)' \"$f\" | head -50; done",
    });

    assert!(
        persisted_segment_approval_hit_key(&registry, "exec_command", Some(&later_args))
            .await
            .is_some()
    );
}
#[tokio::test]
async fn learned_shell_family_approval_reuses_for_new_arguments() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    isolate_workspace_config(temp_dir.path());
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;

    // "Always approve" on a safe `awk` read now persists the learned family key
    // (not just the exact line range that changes on every call).
    let first = json!({
        "action": "run",
        "command": r#"awk 'NR>=208 && NR<=212 {n=index(rest,"| "); print n}' README.md"#,
    });
    let family_key = match persistent_approval_target("exec_command", Some(&first), "Run Command", None) {
        super::super::shell_approval::PersistentApprovalTarget::LearnedPattern { key, .. } => key,
        other => panic!("expected learned family target, got {other:?}"),
    };
    assert!(family_key.starts_with("shell-pattern:awk README.md|sandbox_permissions="));
    registry
        .persist_approval_cache_key(&family_key)
        .await
        .expect("persist learned family key");

    // A new safe line range under the same family reuses the approval.
    let later = json!({"action": "run", "command": "awk 'NR>=1 && NR<=5' README.md"});
    let later_learning = approval_learning_target("exec_command", Some(&later), "Run Command", None);
    let later_exact = exact_shell_approval_target("exec_command", Some(&later), "Run Command", None);
    assert!(
        persisted_approval_hit_key(&registry, &later_learning, later_exact.as_ref())
            .await
            .is_some(),
        "a new safe awk range must reuse the learned family approval"
    );

    // A mutating `awk` shares the program name but is not safe, so it must not
    // inherit the family approval.
    let destructive = json!({"action": "run", "command": "awk '{print > \"out.txt\"}' README.md"});
    let destructive_learning = approval_learning_target("exec_command", Some(&destructive), "Run Command", None);
    let destructive_exact = exact_shell_approval_target("exec_command", Some(&destructive), "Run Command", None);
    assert!(
        persisted_approval_hit_key(&registry, &destructive_learning, destructive_exact.as_ref())
            .await
            .is_none(),
        "a mutating awk must not inherit the learned family approval"
    );

    // A different workspace family is not covered by the README.md approval.
    let other_family = json!({"action": "run", "command": "awk 'NR>=1 && NR<=5' src/lib.rs"});
    let other_learning = approval_learning_target("exec_command", Some(&other_family), "Run Command", None);
    let other_exact = exact_shell_approval_target("exec_command", Some(&other_family), "Run Command", None);
    assert!(
        persisted_approval_hit_key(&registry, &other_learning, other_exact.as_ref())
            .await
            .is_none(),
        "a different family must not inherit the approval"
    );
}
#[tokio::test]
async fn permanent_decision_persists_learned_family_key() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    isolate_workspace_config(temp_dir.path());
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    let args = json!({
        "action": "run",
        "command": r#"awk 'NR>=208 && NR<=212 {n=index(rest,"| "); print n}' README.md"#,
    });
    let learning = approval_learning_target("exec_command", Some(&args), "Run Command", None);
    let exact = exact_shell_approval_target("exec_command", Some(&args), "Run Command", None);
    let persistent = persistent_approval_target("exec_command", Some(&args), "Run Command", None);
    let family_key = match &persistent {
        super::super::shell_approval::PersistentApprovalTarget::LearnedPattern { key, .. } => key.clone(),
        other => panic!("expected learned family target, got {other:?}"),
    };

    let flow = finalize_permission_decision(
        &registry,
        "exec_command",
        "exec_command",
        Some(&args),
        "exec_command:awk",
        None,
        None,
        &learning,
        exact.as_ref(),
        &persistent,
        HitlDecision::ApprovedPermanent,
        None,
    )
    .await
    .expect("finalize permanent decision");

    assert_eq!(flow, ToolPermissionFlow::Approved { updated_args: None });
    assert!(
        registry.has_persisted_approval(&family_key).await,
        "permanent approval must persist the learned family key: {family_key}"
    );
}
#[test]
fn session_approval_keys_include_learned_family() {
    let args = json!({
        "action": "run",
        "command": r#"awk 'NR>=208 && NR<=212 {n=index(rest,"| "); print n}' README.md"#,
    });
    let learning = approval_learning_target("exec_command", Some(&args), "Run Command", None);
    let exact = exact_shell_approval_target("exec_command", Some(&args), "Run Command", None);
    let pattern_key = learning.pattern.as_ref().expect("family pattern").key.clone();
    let keys: Vec<&str> =
        super::super::session_approval_cache_keys("exec_command", "exec_command:cmd", &learning, exact.as_ref())
            .collect();
    assert!(
        keys.contains(&pattern_key.as_str()),
        "session approval keys must include the learned family: {keys:?}"
    );
}

async fn saved_segments_cover(approved: &[&str], later: &str) -> bool {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    for command in approved {
        let args = json!({ "action": "run", "command": command });
        persist_segment_approval_cache_keys(&registry, "exec_command", "exec_command", Some(&args)).await;
    }
    let later = json!({ "action": "run", "command": later });
    persisted_segment_approval_hit_key(&registry, "exec_command", Some(&later))
        .await
        .is_some()
}

/// Saved approvals are per command, so every command of a script needs one.
#[tokio::test]
async fn a_saved_segment_never_approves_an_unreviewed_command() {
    assert!(saved_segments_cover(&["git status && cargo check"], "cargo check && git status").await);

    let five = "git status && pwd && ls && date && whoami";
    assert!(
        !saved_segments_cover(&[five], &format!("{five} && rm -rf build")).await,
        "a command past the segment limit is unreviewed"
    );
    assert!(
        !saved_segments_cover(&["echo safe '&&' rm -rf build"], "rm -rf build").await,
        "a quoted operator is an argument, not a second command"
    );
    assert!(
        !saved_segments_cover(&["for f in old.log; do rm \"$f\"; done"], "for f in src/*.rs; do rm \"$f\"; done").await,
        "the reviewed command deleted another file"
    );
    for hidden in [
        "git status > notes.txt",
        "git status && cargo check > notes.txt",
        "bash -lc 'git status > notes.txt'",
        "bash -lc 'git status && cargo check > notes.txt'",
        "git status && cargo check\nrm -rf build",
        "git status && cargo check & rm -rf build",
        "PATH=./bin git status && cargo check",
        "bash -lc 'PATH=./bin git status && cargo check'",
        "bash -lc 'PATH=./bin; git status && cargo check'",
        "bash -lc 'git status && cargo check $(rm -rf build)'",
        "PATH=./bin bash -lc 'git status && cargo check'",
        "./bash -lc 'git status && cargo check'",
        "bash -lc 'git status && cargo check' extra",
        "bash -lc 'git status && cargo check' && rm -rf build",
    ] {
        assert!(!saved_segments_cover(&["git status && cargo check"], hidden).await, "{hidden:?} was not reviewed");
    }
}

/// The script around a command decides what `$a` holds, so an expansion is
/// reused only for a program that no argument can turn into a writer.
#[tokio::test]
async fn a_saved_expansion_never_turns_a_reader_into_a_writer() {
    for (reviewed, later) in [
        ("for a in -name; do find build $a; done", "for a in -delete; do find build $a; done"),
        ("for a in -r; do sort $a x; done", "for a in -ox; do sort $a x; done"),
        ("for a in -n; do sed $a p x; done", "for a in -i; do sed $a p x; done"),
        ("for a in x; do awk $a y; done", "for a in 'BEGIN{system(\"id\")}'; do awk $a y; done"),
        ("for a in x; do rg $a; done", "for a in --pre=./evil; do rg $a; done"),
        ("for a in x; do echo $a | xargs rm; done", "for a in src; do echo $a | xargs rm; done"),
        ("for a in x; do cat $(rm $a); done", "for a in src; do cat $(rm $a); done"),
        ("for a in x; do find src/$a; done", "for a in 'x -delete'; do find src/$a; done"),
        ("for a in x; do sort -o \"b$a\" c; done", "for a in y; do sort -o \"b$a\" c; done"),
        ("for a in x; do sed -n \"1$a\" f; done", "for a in 'e id'; do sed -n \"1$a\" f; done"),
        ("for a in x; do uniq a \"b$a\"; done", "for a in y; do uniq a \"b$a\"; done"),
        ("for a in x; do cd $a; cargo check; done", "for a in y; do cd $a; cargo check; done"),
    ] {
        assert!(!saved_segments_cover(&[reviewed], later).await, "{reviewed:?} must not approve {later:?}");
    }
    assert!(
        saved_segments_cover(&["for f in a.rs; do cat \"$f\"; done"], "for f in b.rs; do cat \"$f\"; done").await,
        "a program that only reads keeps its approval"
    );
    for body in [
        "find \"src/$f\" -name '*.rs'",
        "sort \"src/${f}\" | uniq",
        "find src -name lib.rs; cat \"$f\"",
        "rg -n main \"src/$f\"",
    ] {
        let script = |file: &str| format!("for f in {file}; do {body}; done");
        assert!(saved_segments_cover(&[&script("a")], &script("b")).await, "{body:?} can only read");
    }
}

/// The same command acts on other files in another directory.
#[tokio::test]
async fn a_saved_command_does_not_follow_a_directory_change() {
    for command in ["./build.sh", "bash build.sh", "make"] {
        let saved = [command, "cd vendor", "pushd vendor"];
        assert!(saved_segments_cover(&saved, command).await, "{command}");
        for change in ["cd", "pushd"] {
            let later = format!("{change} vendor && {command}");
            assert!(!saved_segments_cover(&saved, &later).await, "{later}");
        }
    }
    assert!(saved_segments_cover(&["cd vendor", "cat README.md"], "cd vendor && cat README.md").await);
    let whole = || json!({ "cmd": "cd vendor && make" });
    assert!(saved_command_covers(whole(), whole()).await, "the reviewed script itself keeps its approval");
    let saved = || json!({ "cmd": "./build.sh" });
    assert!(saved_command_covers(saved(), saved()).await);
    for key in ["workdir", "cwd", "working_dir"] {
        let mut later = saved();
        later[key] = json!("vendor");
        assert!(!saved_command_covers(saved(), later).await, "{key} was not reviewed");
    }
}

/// Every spelling of one directory is one approval, and the workspace root is
/// the same as no directory at all.
#[test]
fn directory_spellings_share_one_approval_key() {
    use super::super::approval_cache::{cache_key, canonical_run_directory};
    let root = Path::new("/work/app");
    let key = |mut args: Value| {
        args["cmd"] = json!("./build.sh");
        cache_key("exec_command", Some(&canonical_run_directory(root, "exec_command", args)), None)
    };
    let plain = key(json!({}));
    for root_spelling in [
        json!({"workdir": "."}),
        json!({"cwd": "/work/app/"}),
        json!({"working_dir": "a/.."}),
    ] {
        assert_eq!(key(root_spelling.clone()), plain, "{root_spelling}");
    }
    let vendor = key(json!({"workdir": "vendor"}));
    assert_ne!(vendor, plain);
    assert_eq!(key(json!({"cwd": "/work/app/./vendor"})), vendor);
    assert_ne!(key(json!({"cwd": "/work/other"})), plain);
    // The executor reads `working_dir` first.
    assert_eq!(key(json!({"working_dir": "vendor", "workdir": "."})), vendor);
}

async fn saved_command_covers(saved: Value, later: Value) -> bool {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    isolate_workspace_config(temp_dir.path());
    let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;
    let learning = approval_learning_target("exec_command", Some(&saved), "Run Command", None);
    let exact = exact_shell_approval_target("exec_command", Some(&saved), "Run Command", None);
    let persistent = persistent_approval_target("exec_command", Some(&saved), "Run Command", None);
    finalize_permission_decision(
        &registry,
        "exec_command",
        "exec_command",
        Some(&saved),
        "exec_command:saved",
        None,
        None,
        &learning,
        exact.as_ref(),
        &persistent,
        HitlDecision::ApprovedPermanent,
        None,
    )
    .await
    .expect("save the approval");

    let learning = approval_learning_target("exec_command", Some(&later), "Run Command", None);
    let exact = exact_shell_approval_target("exec_command", Some(&later), "Run Command", None);
    persisted_segment_approval_hit_key(&registry, "exec_command", Some(&later))
        .await
        .is_some()
        || persisted_approval_hit_key(&registry, &learning, exact.as_ref()).await.is_some()
        || super::super::persisted_shell_approval(&registry, "exec_command", Some(&later))
            .await
            .is_some()
}

/// `env` and `shell` choose the program behind the same command text.
#[tokio::test]
async fn a_saved_command_does_not_cover_another_environment_or_shell() {
    let saved = || json!({ "cmd": "git status" });
    assert!(saved_command_covers(saved(), json!({ "cmd": "git status", "env": {}, "shell": " " })).await);
    for later in [
        json!({ "cmd": "git status", "env": { "PATH": "./bin" } }),
        json!({ "cmd": "git status", "env": [{ "name": "PATH", "value": "./bin" }] }),
        json!({ "cmd": "git status", "shell": "./evil" }),
        json!({ "cmd": "git status --short", "env": { "PATH": "./bin" } }),
        json!({ "cmd": "git status --short", "sandbox_permissions": "require_escalated" }),
    ] {
        assert!(!saved_command_covers(saved(), later.clone()).await, "{later} was not reviewed");
    }
}

/// A shorter saved command stands for longer arguments, never for more shell.
#[tokio::test]
async fn a_saved_command_does_not_cover_a_script_that_starts_with_it() {
    let saved = || json!({ "cmd": "git status" });
    assert!(saved_command_covers(saved(), json!({ "cmd": "git status --short" })).await);
    for later in [
        "git status && rm -rf build",
        "git status ; rm -rf build",
        "git status | sh",
        "git status & rm -rf build",
        "git status $(rm -rf build)",
        "git status `rm -rf build`",
        "git status > src/main.rs",
        "git status \nrm -rf build",
    ] {
        assert!(!saved_command_covers(saved(), json!({ "cmd": later })).await, "{later:?} was not reviewed");
    }
}
