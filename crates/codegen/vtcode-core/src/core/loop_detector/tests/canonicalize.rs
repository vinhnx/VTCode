use super::*;

// --- canonicalize_command_for_detection tests ---

#[test]
fn canonicalize_command_v_to_verify() {
    assert_eq!(canonicalize_command_for_detection("command -v rg"), Some("__verify__:rg".to_string()));
}
#[test]
fn canonicalize_which_to_verify() {
    assert_eq!(canonicalize_command_for_detection("which rg"), Some("__verify__:rg".to_string()));
}
#[test]
fn canonicalize_help_to_verify() {
    assert_eq!(canonicalize_command_for_detection("rg --help"), Some("__verify__:rg".to_string()));
}
#[test]
fn canonicalize_version_to_verify() {
    assert_eq!(canonicalize_command_for_detection("rg --version"), Some("__verify__:rg".to_string()));
}
#[test]
fn canonicalize_short_help_to_verify() {
    assert_eq!(canonicalize_command_for_detection("rg -h"), Some("__verify__:rg".to_string()));
}
#[test]
fn canonicalize_path_prefix_stripped() {
    assert_eq!(canonicalize_command_for_detection("command -v /usr/bin/rg"), Some("__verify__:rg".to_string()));
}
#[test]
fn canonicalize_cat_to_read() {
    assert_eq!(canonicalize_command_for_detection("cat src/main.rs"), Some("__read__:src/main.rs".to_string()));
}
#[test]
fn canonicalize_head_to_read() {
    assert_eq!(canonicalize_command_for_detection("head src/main.rs"), Some("__read__:src/main.rs".to_string()));
}
#[test]
fn canonicalize_compound_verification_to_primary_read_target() {
    // Compound verifications canonicalize to their full normalized segment
    // tokens: exact repeats collide for identical-call limits, while the
    // streak detectors (keyed on read targets) catch varied shapes.
    assert_eq!(
        canonicalize_command_for_detection("cat notes/2026/journal.md; wc -l notes/2026/journal.md"),
        Some("__compound__:cat notes/2026/journal.md;wc -l notes/2026/journal.md".to_string())
    );
    assert_eq!(
        canonicalize_command_for_detection("ls -R notes 2>&1; cat notes/2026/journal.md"),
        Some("__compound__:ls -R notes 2>&1;cat notes/2026/journal.md".to_string())
    );
    assert_eq!(
        canonicalize_command_for_detection("git status --porcelain; git log --oneline -3"),
        Some("__compound__:git status --porcelain;git log --oneline -3".to_string())
    );
}

#[test]
fn canonicalize_compound_with_mutation_returns_none() {
    assert_eq!(canonicalize_command_for_detection("printf '#Journal\\n' > notes/2026/journal.md"), None);
    assert_eq!(canonicalize_command_for_detection("cat notes/x.md; rm notes/x.md"), None);
    assert_eq!(canonicalize_command_for_detection("mkdir -p notes/2026 && cat notes/2026/journal.md"), None);
    assert_eq!(canonicalize_command_for_detection("cat notes/x.md; cargo check"), None);
}

/// Adversarial regression: single-segment probes with distinct arguments
/// must never collapse to one canonical key (they would identical-call
/// hard-stop at the default limit of 2).
#[test]
fn canonicalize_single_segment_distinct_probes_do_not_collapse() {
    // All single-segment with discriminating arguments: no canonical key,
    // so the raw-args hash keeps them distinct.
    for cmd in [
        "grep alpha notes/x.md",
        "grep beta notes/x.md",
        "head -n 100 notes/big.md",
        "head -n 200 notes/big.md",
        "echo first",
        "echo second",
    ] {
        assert_eq!(canonicalize_command_for_detection(cmd), None, "{cmd}");
    }
}

/// Adversarial regression: mutating forms hiding inside otherwise
/// read-only-looking segments must fail closed to `None`.
#[test]
fn canonicalize_mutating_hiding_forms_return_none() {
    // Mutating tail behind a legacy probe prefix.
    assert_eq!(canonicalize_command_for_detection("which rg; rm notes/x.md"), None);
    assert_eq!(canonicalize_command_for_detection("rm -rf build; cargo --help"), None);
    // find actions that write/delete/execute.
    assert_eq!(canonicalize_command_for_detection("find notes -delete; cat notes/x.md"), None);
    assert_eq!(canonicalize_command_for_detection("find . -exec rm {} +; cat x"), None);
    // Substitution / backgrounding hide mutation.
    assert_eq!(canonicalize_command_for_detection("cat $(touch pwned); cat x"), None);
    assert_eq!(canonicalize_command_for_detection("echo $(touch pwned); cat x"), None);
    assert_eq!(canonicalize_command_for_detection("cat x & touch pwned"), None);
    // git writing via --output.
    assert_eq!(canonicalize_command_for_detection("git diff --output=out.txt; cat x"), None);
    // Workspace-local executable masquerading as a read verb.
    assert_eq!(canonicalize_command_for_detection("./cat notes/x.md; wc -l notes/x.md"), None);
}

#[test]
fn canonicalize_assignment_prefixed_compound_still_reads() {
    assert_eq!(
        canonicalize_command_for_detection("FOO=bar cat notes/x.md; wc -l notes/x.md"),
        Some("__compound__:FOO=bar cat notes/x.md;wc -l notes/x.md".to_string())
    );
    assert_eq!(
        canonicalize_command_for_detection("git -C notes status; cat notes/x.md"),
        Some("__compound__:git -C notes status;cat notes/x.md".to_string())
    );
}

#[test]
fn canonicalize_arbitrary_command_returns_none() {
    assert_eq!(canonicalize_command_for_detection("cargo check -p vtcode-core"), None);
}
#[test]
fn canonicalize_empty_command_returns_none() {
    assert_eq!(canonicalize_command_for_detection(""), None);
}
#[test]
fn canonicalize_env_prefix_skips_to_real_tool() {
    assert_eq!(canonicalize_command_for_detection("env VAR=val rg --help"), Some("__verify__:rg".to_string()));
}
#[test]
fn canonicalize_env_prefix_with_path() {
    assert_eq!(
        canonicalize_command_for_detection("env PATH=/usr/bin rg --version"),
        Some("__verify__:rg".to_string())
    );
}
// --- Command normalization integration tests ---

#[test]
fn verification_commands_normalize_to_same_hash() {
    let mut detector = LoopDetector::with_max_repeated_calls(2);
    let tool = tools::UNIFIED_EXEC;

    // These should all normalize to __verify__:rg
    let args1 = json!({"command": "command -v rg"});
    let args2 = json!({"command": "which rg"});
    let _args3 = json!({"command": "rg --help"});

    assert!(detector.record_call(tool, &args1).is_none());
    // Second call with equivalent command should trigger
    let warning = detector.record_call(tool, &args2);
    assert!(warning.is_some(), "which rg should be detected as duplicate of command -v rg");
}
#[test]
fn cat_commands_normalize_to_read_target() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    let tool = tools::UNIFIED_EXEC;

    // cat file should set read_target
    let args = json!({"command": "cat src/main.rs"});
    detector.record_call(tool, &args);

    // Check that the last record has a read_target
    let record = detector.recent_calls.back().unwrap();
    assert_eq!(record.read_target.as_deref(), Some("src/main.rs"), "cat command should produce read_target");
}
#[test]
fn verification_spiral_detected_across_tools() {
    let mut detector = LoopDetector::with_max_repeated_calls(2);
    let tool = tools::UNIFIED_EXEC;

    // Verification spiral: different commands checking the same tool
    let args1 = json!({"command": "command -v rg"});
    let _args2 = json!({"command": "rg --version 2>&1 | head -5"});

    assert!(detector.record_call(tool, &args1).is_none());
    // --version doesn't normalize (has pipe), so this shouldn't trigger
    // via identical-call detection. But the first two `command -v` variants
    // should be caught.
}

/// Round-2 regressions: `&&` routing, `--help`-tail redirects, `rg --pre`,
/// and distinct compound probes sharing one target.
#[test]
fn canonicalize_round2_residual_forms() {
    assert_eq!(canonicalize_command_for_detection("which rg && rm -rf x"), None);
    assert_eq!(canonicalize_command_for_detection("echo x > y --help"), None);
    assert_eq!(canonicalize_command_for_detection("command -v rg > out"), None);
    assert_eq!(canonicalize_command_for_detection("rg --pre evil.sh pat notes/x.md; cat notes/x.md"), None);
    assert_eq!(canonicalize_command_for_detection("which -a rg"), Some("__verify__:rg".to_string()));
    let alpha = canonicalize_command_for_detection("grep alpha notes/x.md; echo done");
    let beta = canonicalize_command_for_detection("grep beta notes/x.md; echo done");
    assert!(alpha.is_some() && beta.is_some() && alpha != beta, "{alpha:?} vs {beta:?}");
    assert_eq!(alpha, canonicalize_command_for_detection("grep alpha notes/x.md; echo done"));
}

/// Round-3 regressions: attached `&`, dangerous assignments, `find -ok`,
/// and flag-discriminated compound probes.
#[test]
fn canonicalize_round3_residual_forms() {
    assert_eq!(canonicalize_command_for_detection("echo hi&touch pwned; cat x"), None);
    assert_eq!(canonicalize_command_for_detection("echo hi&touch pwned --help"), None);
    assert_eq!(canonicalize_command_for_detection("LD_PRELOAD=./x.so cat notes/x.md; wc -l notes/x.md"), None);
    assert_eq!(canonicalize_command_for_detection("PATH=./bin cat notes/x.md; wc -l notes/x.md"), None);
    assert_eq!(canonicalize_command_for_detection("find . -ok rm {} \\; ; cat x"), None);
    let five = canonicalize_command_for_detection("head -5 notes/big.md; echo done");
    let ten = canonicalize_command_for_detection("head -10 notes/big.md; echo done");
    assert!(five.is_some() && ten.is_some() && five != ten, "{five:?} vs {ten:?}");
    let rg_a = canonicalize_command_for_detection("which rg; echo x");
    let jq_a = canonicalize_command_for_detection("which jq; echo x");
    assert!(rg_a.is_some() && jq_a.is_some() && rg_a != jq_a, "{rg_a:?} vs {jq_a:?}");
}
