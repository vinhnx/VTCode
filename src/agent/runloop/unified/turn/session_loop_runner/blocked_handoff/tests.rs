    use super::{
        NO_ARCHIVE_RESUME_EXPLANATION, TRANSCRIPT_BLOCK_REASON_LIMIT, blocked_action_line, blocked_status_label,
        blocker_summary_with_diagnostics, is_plan_mode_mutation_block, is_verification_pending_block,
        plan_mode_switch_guidance_line, truncated_block_reason, verification_auto_recovery_follow_up,
        verification_auto_recovery_status_line, verification_exhausted_handoff_reason,
    };
    use crate::agent::runloop::unified::state::{VerificationFailureSummary, is_follow_up_prompt_like};
    use std::path::Path;
    use vtcode_core::core::agent::snapshots::SnapshotTurnDiagnostics;
    use vtcode_core::tools::tool_intent::{GENERIC_VERIFIER_DESCRIPTION, VERIFIER_SHELL_FORM_NOTE};

    const BASE: &str = "Turn blocked after repeated unverified assistant responses; verification is still pending.";

    #[test]
    fn auto_recovery_follow_up_names_resolved_verifier_in_calm_prose() {
        let follow_up = verification_auto_recovery_follow_up(Some("go test ./..."));

        assert!(is_follow_up_prompt_like(&follow_up));
        assert!(follow_up.contains("`go test ./...` to run with `exec_command`"));
        assert!(follow_up.contains("One corrective pass"));
        assert!(follow_up.contains("edits remain available"));
        assert!(follow_up.contains(VERIFIER_SHELL_FORM_NOTE));
        assert!(!follow_up.contains("no pipes"), "piping into head/tail alone counts: {follow_up}");
        assert!(!follow_up.contains("Do not"), "states the consequence instead: {follow_up}");
    }

    #[test]
    fn auto_recovery_follow_up_without_verifier_names_generic_description() {
        let follow_up = verification_auto_recovery_follow_up(None);

        assert!(follow_up.contains(&format!("requires {GENERIC_VERIFIER_DESCRIPTION} to run")));
        assert!(!follow_up.contains("once `cargo check --locked`"), "no single command is presumed: {follow_up}");
    }

    #[test]
    fn auto_recovery_status_line_does_not_claim_a_retry_without_verifier() {
        assert_eq!(
            verification_auto_recovery_status_line(Some("bun test"), 1, 2),
            "[i] Verification gate auto-recovery turn 1/2: retrying `bun test` without manual `continue`."
        );
        let generic = verification_auto_recovery_status_line(None, 2, 2);
        assert!(generic.contains("2/2"));
        assert!(!generic.contains("retrying `"), "{generic}");
    }

    #[test]
    fn exhausted_handoff_with_verifier_reports_harness_attempt() {
        let reason = verification_exhausted_handoff_reason(BASE, Some("pytest -q"), 2, 2, None);

        assert!(reason.starts_with(BASE));
        assert!(reason.contains("recovery was exhausted after 2/2 auto-recovery turns"));
        assert!(reason.contains("harness auto-verification already tried `pytest -q`"));
        assert!(reason.contains("Run `pytest -q` standalone or as a pure `&&` chain"));
        assert!(!reason.contains("no pipes"));
    }

    #[test]
    fn exhausted_handoff_without_verifier_does_not_claim_harness_attempt() {
        let reason = verification_exhausted_handoff_reason(BASE, None, 2, 2, None);

        assert!(reason.contains("no project verifier was detected, so harness auto-verification did not run"));
        assert!(!reason.contains("already tried"));
        assert!(reason.contains(&format!("Run {GENERIC_VERIFIER_DESCRIPTION} standalone")));
        assert!(!reason.contains("`cargo check --locked` standalone"));

        let disabled = verification_exhausted_handoff_reason(BASE, None, 0, 0, None);
        assert!(disabled.contains("with cross-turn auto-recovery disabled"));
        assert!(!disabled.contains("0/0"));
    }

    #[test]
    fn budget_stop_retains_previous_failure_without_claiming_another_attempt() {
        let base = "Tool wall-clock budget exhausted for this turn (600s). Changes remain unverified; no additional verifier was scheduled.";
        let failure = VerificationFailureSummary {
            command: "rg -o 'View all contributors' README.md".into(),
            exit_code: Some(1),
            consecutive_failures: 1,
            excerpt_tail: "no match".into(),
            shape: vtcode_commons::verification_signal::extract_verification_failure_shape("no match"),
            fingerprint_streak: 1,
        };
        let reason = verification_exhausted_handoff_reason(base, Some("unused"), 1, 1, Some(&failure));
        assert!(reason.starts_with(base));
        assert!(reason.contains("Previous check `rg -o"));
        assert!(reason.contains("terminal exit 1. Last output tail:\nno match"));
        assert!(!reason.contains("so autonomous recovery stopped"));
        assert!(!reason.contains("already tried"));
        assert!(!reason.contains("then run"));
        assert!(!is_verification_pending_block(&reason));
        assert!(blocked_status_label(&reason).contains("wall-clock budget exhausted"));
        let final_text = crate::agent::runloop::unified::turn::turn_loop::format_blocked_turn_final_response(&reason);
        assert!(final_text.starts_with("The turn stopped: tool wall-clock"));
        assert!(!final_text.contains("Inspection-only"));
        assert!(!final_text.contains("bounded autonomous recovery"));
        assert_eq!(verification_exhausted_handoff_reason(base, Some("unused"), 0, 0, None), base);
    }

    #[test]
    fn exhausted_handoff_after_escalation_carries_failure_tail() {
        let failure = VerificationFailureSummary {
            exit_code: Some(1),
            command: "cargo nextest run".to_string(),
            excerpt_tail: "error[E0308]: mismatched types".to_string(),
            consecutive_failures: 3,
            shape: vtcode_commons::verification_signal::extract_verification_failure_shape(
                "error[E0308]: mismatched types\n  --> src/lib.rs:12:5",
            ),
            fingerprint_streak: 3,
        };
        let reason = verification_exhausted_handoff_reason(BASE, Some("cargo nextest run"), 1, 2, Some(&failure));

        assert!(reason.contains("`cargo nextest run` failed 3 time(s) consecutively"));
        assert!(reason.contains("Last output tail:\nerror[E0308]: mismatched types\n"));
        assert!(reason.contains("Failure shape: compile at lib.rs:12 (fingerprint "), "{reason}");
        assert!(reason.contains("has repeated 3 times consecutively"), "{reason}");
        assert!(reason.contains("change your approach"), "{reason}");
        assert!(reason.contains("then run `cargo nextest run` standalone or as a pure `&&` chain"));
        assert!(!reason.contains("environment problem"), "genuine failures keep the repair recipe: {reason}");
    }

    #[test]
    fn exhausted_handoff_names_missing_executable_as_environmental() {
        // A missing executable leaves no allowlisted marker: the realistic
        // production state is the unrecognized shape with a streak of 1.
        let failure = VerificationFailureSummary {
            exit_code: Some(1),
            command: "python3 scripts/check_markdown.py".to_string(),
            excerpt_tail: "FileNotFoundError: [Errno 2] No such file or directory: 'bunx'".to_string(),
            consecutive_failures: 2,
            shape: vtcode_commons::verification_signal::extract_verification_failure_shape(
                "FileNotFoundError: [Errno 2] No such file or directory: 'bunx'",
            ),
            fingerprint_streak: 1,
        };
        let reason = verification_exhausted_handoff_reason(
            BASE,
            Some("python3 scripts/check_markdown.py"),
            1,
            2,
            Some(&failure),
        );

        assert!(reason.contains("failed 2 time(s) consecutively"));
        assert!(reason.contains("`bunx` was not found on PATH"), "handoff names the binary: {reason}");
        assert!(reason.contains("environment problem"), "handoff reframes as environmental: {reason}");
        assert!(reason.contains("Failure shape: other."), "unrecognized failures are labeled, not silent: {reason}");
        assert!(!reason.contains("change your approach"), "no fingerprint means no anti-thrash: {reason}");
    }

    #[test]
    fn quiet_handoff_resume_explanation_is_non_empty() {
        assert!(!NO_ARCHIVE_RESUME_EXPLANATION.trim().is_empty());
        assert!(NO_ARCHIVE_RESUME_EXPLANATION.contains("Resume is unavailable"));
    }

    #[test]
    fn short_block_reason_is_rendered_verbatim() {
        assert_eq!(
            truncated_block_reason("provider 429 rate limited", ".vtcode/tasks/current_blocked.md"),
            "provider 429 rate limited"
        );
    }

    #[test]
    fn long_block_reason_is_truncated_with_full_reason_pointer() {
        let path = ".vtcode/tasks/current_blocked.md";
        let summary = "x".repeat(2000);
        let truncated = truncated_block_reason(&summary, path);
        assert!(
            truncated.chars().count() <= TRANSCRIPT_BLOCK_REASON_LIMIT,
            "transcript reason must stay bounded: {} chars",
            truncated.chars().count()
        );
        assert!(truncated.ends_with(&format!("… — full reason: {path}")));
        assert!(truncated.starts_with("xxx"), "truncation must keep the reason prefix");
        assert!(truncated.contains("xxx…"), "the ellipsis must mark the elided middle");
    }

    #[test]
    fn truncation_respects_multibyte_char_boundaries() {
        let summary = "é".repeat(1500);
        let truncated = truncated_block_reason(&summary, "h.md");
        assert!(truncated.chars().count() <= TRANSCRIPT_BLOCK_REASON_LIMIT);
        assert!(truncated.ends_with("full reason: h.md"));
        assert!(truncated.contains('é'), "multi-byte chars must survive intact");
    }

    #[test]
    fn transcript_reason_strips_diagnostics_footer_keeps_headline() {
        let summary = "Turn ended with a recovery fallback; the requested work was not confirmed.\n\n# Last-Turn Diagnostics\n\nElapsed: 12916ms\nTools used this session (8): apply_patch, code_search\nTurn usage: prompt=85173 cached=0 completion=542";
        let truncated = truncated_block_reason(summary, ".vtcode/tasks/current_blocked.md");
        assert_eq!(truncated, "Turn ended with a recovery fallback; the requested work was not confirmed.");
        assert!(!truncated.contains("Elapsed:"), "agent forensics stay file-only: {truncated}");
        assert!(!truncated.contains("Tools used"), "agent forensics stay file-only: {truncated}");
        assert!(!truncated.contains("Turn usage"), "agent forensics stay file-only: {truncated}");
        assert!(!truncated.contains("# Last-Turn Diagnostics"), "footer marker leaks: {truncated}");
    }

    #[test]
    fn transcript_reason_uses_headline_for_multiline_reason() {
        let single = truncated_block_reason("provider 429 rate limited", "h.md");
        assert_eq!(single, "provider 429 rate limited");

        let multi = truncated_block_reason(
            "Turn blocked: verification is still pending.\nSecond line with verifier detail.\nThird line.",
            "h.md",
        );
        assert_eq!(multi, "Turn blocked: verification is still pending.");
        assert!(!multi.contains("Second line"), "only headline shows in TUI: {multi}");
    }

    #[test]
    fn blocker_summary_without_diagnostics_is_verbatim() {
        let summary = blocker_summary_with_diagnostics("stalled", None, &[]);
        assert_eq!(summary, "stalled");
    }

    #[test]
    fn blocker_summary_appends_bounded_diagnostics_footer() {
        let diagnostics = SnapshotTurnDiagnostics {
            elapsed_ms: 12_345,
            requested_tool_calls: 32,
            admitted_tool_calls: 28,
            failed_tool_calls: 3,
            denied_tool_calls: 1,
            preflight_failures: 2,
            model_visible_tool_preview_budget_exhausted: true,
            suppressed_tool_previews: 5,
            ..Default::default()
        };
        let summary = blocker_summary_with_diagnostics(
            "repeated unverified responses",
            Some(&diagnostics),
            &["exec_command".to_string(), "code_search".to_string()],
        );
        assert!(summary.starts_with("repeated unverified responses\n\n# Last-Turn Diagnostics"));
        assert!(summary.contains("requested=32 admitted=28 failed=3 denied=1 preflight_failures=2"));
        assert!(summary.contains("Preview budget exhausted: true"));
        assert!(summary.contains("exec_command"));
    }

    #[test]
    fn mutation_block_detection_is_case_insensitive_and_asymmetric() {
        assert!(is_plan_mode_mutation_block(
            "Mutation blocked until verification: 2 mutating command(s) await a verifier."
        ));
        assert!(is_plan_mode_mutation_block("Tool 'apply_patch' execution failed: tool denied by planning workflow"));
        assert!(!is_plan_mode_mutation_block(
            "Turn blocked after repeated assistant responses reached the safety cap; the latest response was preserved."
        ));
        assert!(!is_plan_mode_mutation_block("provider 429 rate limited"));
        // Regression guard: verifier output mentioning a read-only filesystem
        // must not select the mutation header — the generic plan-mode header
        // is correct there.
        assert!(!is_plan_mode_mutation_block(
            "Turn blocked waiting for verification; auto-recovery turn scheduled. Last output tail:\nerror: read-only file system"
        ));
    }

    #[test]
    fn plan_mode_guidance_is_one_action_line_splitting_mutation_from_generic() {
        let mutation = plan_mode_switch_guidance_line(true);
        let generic = plan_mode_switch_guidance_line(false);
        assert!(mutation.contains("read-only"));
        assert!(mutation.contains("/mode build"));
        assert!(generic.contains("continue"));
        assert!(generic.contains("/mode build"));
        assert_ne!(mutation, generic, "mutation vs generic actions must differ");
        assert!(!mutation.contains('\n'), "stays one line: {mutation}");
        assert!(!generic.contains('\n'), "stays one line: {generic}");
    }

    #[test]
    fn blocked_status_label_shortens_recovery_fallback_reasons() {
        let fallback = "Turn ended with a recovery fallback; the requested work was not confirmed. The current plan and task state were retained.";
        assert_eq!(blocked_status_label(fallback), "Turn blocked: recovery fallback");
        assert!(
            !blocked_status_label(fallback).contains("was not confirmed"),
            "R4: do not repeat the assistant-published reason"
        );

        let planning = "Planning turn ended via recovery fallback without confirming an approval-ready plan; planning remains active.";
        assert_eq!(blocked_status_label(planning), "Turn blocked: planning recovery fallback");

        assert_eq!(blocked_status_label(BASE), "Turn blocked: verification pending");
        assert_eq!(blocked_status_label("provider 429 rate limited"), "Turn blocked: provider 429 rate limited");
    }

    #[test]
    fn blocked_status_label_truncates_long_headlines_instead_of_dropping() {
        let long = format!("provider rejected the request: {}", "x".repeat(200));
        let label = blocked_status_label(&long);
        assert!(label.starts_with("Turn blocked: provider rejected"));
        assert!(label.ends_with('…'), "long reasons keep a truncated signal: {label}");
        assert!(label.chars().count() <= "Turn blocked: ".len() + 80);
    }

    #[test]
    fn blocked_action_line_is_one_line_with_relative_details_resume_and_archive() {
        let workspace = Path::new("/work/proj");
        let handoff = Path::new("/work/proj/.vtcode/tasks/current_blocked.md");
        let archive = Path::new("/work/proj/.vtcode/tasks/blockers/session-vtcode-20260924t041604z-deadbeef.md");
        let action = blocked_action_line(
            workspace,
            handoff,
            archive,
            Some("session-vtcode-20260924T040254Z_398045-69092"),
            false,
            false,
            false,
        );

        assert!(action.starts_with("  • "));
        assert!(!action.contains('\n'), "2-line contract: action stays single-line: {action}");
        assert!(action.contains("`vtcode --resume session-vtcode-20260924T040254Z_398045-69092`"));
        assert!(action.contains("details: .vtcode/tasks/current_blocked.md"));
        assert!(
            action.contains("archive: .vtcode/tasks/blockers/session-vtcode-20260924t041604z-deadbeef.md"),
            "durable archive pointer must survive live-pointer clear: {action}"
        );
        assert!(!action.contains("/work/proj/.vtcode"), "no absolute workspace path: {action}");
    }

    #[test]
    fn blocked_action_line_verification_leads_with_verifier_step() {
        let workspace = Path::new("/work/proj");
        let handoff = Path::new("/work/proj/.vtcode/tasks/current_blocked.md");
        let archive = Path::new("/work/proj/.vtcode/tasks/blockers/a.md");
        let action = blocked_action_line(workspace, handoff, archive, None, false, false, true);
        assert!(action.contains("Run the verifier standalone"));
        assert!(action.contains("details: .vtcode/tasks/current_blocked.md"));
        assert!(action.contains("archive: .vtcode/tasks/blockers/a.md"));
        assert!(!action.contains('\n'));
    }

    #[test]
    fn blocked_action_line_plan_mode_folds_switch_guidance() {
        let workspace = Path::new("/work/proj");
        let handoff = Path::new("/work/proj/.vtcode/tasks/current_blocked.md");
        let archive = Path::new("/work/proj/.vtcode/tasks/blockers/a.md");
        let action = blocked_action_line(workspace, handoff, archive, None, true, true, false);
        assert!(action.contains("/mode build"));
        assert!(action.contains("read-only"));
        assert!(!action.contains('\n'), "R7: plan-mode guidance folds into the one action line");
    }

    #[test]
    fn blocked_action_line_keeps_plan_verb_when_verification_also_pending() {
        let workspace = Path::new("/work/proj");
        let handoff = Path::new("/work/proj/.vtcode/tasks/current_blocked.md");
        let archive = Path::new("/work/proj/.vtcode/tasks/blockers/a.md");
        let action = blocked_action_line(workspace, handoff, archive, None, true, true, true);
        assert!(action.contains("Run the verifier standalone"));
        assert!(action.contains("/mode build"), "plan guidance must not be dropped: {action}");
        assert!(!action.contains('\n'));
    }

    #[test]
    fn verification_matcher_is_shared() {
        assert!(is_verification_pending_block(BASE));
        assert!(is_verification_pending_block("Turn blocked: verification is still pending."));
        assert!(!is_verification_pending_block("provider 429 rate limited"));
    }
