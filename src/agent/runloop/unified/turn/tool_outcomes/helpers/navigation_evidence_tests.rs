use super::*;
use serde_json::json;
use vtcode_core::config::constants::tools;

fn success(output: serde_json::Value) -> ToolPipelineOutcome {
    ToolPipelineOutcome::from_status(ToolExecutionStatus::Success {
        output,
        stdout: None,
        modified_files: vec![],
        command_success: true,
    })
}

fn search_row(line: usize, text: &str) -> serde_json::Value {
    json!({"result_type":"text", "path":"README.md", "line":line, "snippet":text})
}

#[test]
fn concentrated_novel_queries_get_coaching_without_counting_as_churn() {
    let mut tracker = LoopTracker::new();
    for index in 0..12 {
        update_repetition_tracker(
            &mut tracker,
            &success(json!({"results":[search_row(index + 1, &format!("new fact {index}"))]})),
            tools::CODE_SEARCH,
            &json!({"query":format!("q{index}"),"path":"README.md"}),
        );
        assert_eq!(tracker.take_focused_search_notice(), index == 5);
        assert!(!tracker.take_redundant_navigation_notice());
        assert_eq!(tracker.low_signal_tool_calls, 0);
        assert_eq!(tracker.max_low_signal_count(), 0);
    }
    let mut diverse = LoopTracker::new();
    for index in 0..12 {
        update_repetition_tracker(
            &mut diverse,
            &success(
                json!({"results":[{"result_type":"text","path":format!("file{index}.rs"),"line":1,"snippet":"new source"}]}),
            ),
            tools::CODE_SEARCH,
            &json!({"query":"new source"}),
        );
        assert!(!diverse.take_focused_search_notice());
    }
}

#[test]
fn different_queries_with_retained_rows_are_redundant_but_new_rows_are_productive() {
    let mut tracker = LoopTracker::new();
    for (query, rows, redundant) in [
        ("Overview", vec![search_row(10, "## Overview")], false),
        ("#", vec![search_row(10, "## Overview")], true),
        ("Contents", vec![search_row(10, "## Overview"), search_row(30, "## Contents")], false),
        ("headings", vec![search_row(30, "## Contents")], true),
        ("changed", vec![search_row(10, "## Updated overview")], false),
    ] {
        let previous = tracker.low_signal_tool_calls;
        update_repetition_tracker(
            &mut tracker,
            &success(json!({"results":rows})),
            tools::CODE_SEARCH,
            &json!({"query":query, "path":"README.md"}),
        );
        assert_eq!(tracker.low_signal_tool_calls - previous, u32::from(redundant));
        assert!(!tracker.verification_is_pending());
    }
    assert!(tracker.take_redundant_navigation_notice());
    tracker.reset_after_balancer_recovery();
    let previous = tracker.low_signal_tool_calls;
    update_repetition_tracker(
        &mut tracker,
        &success(json!({"results":[search_row(30,"## Contents")]})),
        tools::CODE_SEARCH,
        &json!({"query":"another query"}),
    );
    assert_eq!(tracker.low_signal_tool_calls, previous + 1, "retained evidence stays redundant after synthesis");
    assert!(!tracker.take_redundant_navigation_notice(), "coaching stays once per turn");
}

#[test]
fn overlapping_sed_pages_only_count_as_redundant_when_all_lines_were_seen() {
    let mut tracker = LoopTracker::new();
    for (command, output, redundant) in [
        ("sed -n '30,32p' .vtcode/context/tool_outputs/check.txt", "alpha\nbeta\ngamma\n", false),
        ("sed -n '31,32p' .vtcode/context/tool_outputs/check.txt", "beta\ngamma\n", true),
        ("sed -n '32,33p' .vtcode/context/tool_outputs/check.txt", "gamma\ndelta\n", false),
        ("sed -n '30,33p' .vtcode/context/tool_outputs/check.txt", "alpha\nbeta\ngamma\ndelta\n", true),
    ] {
        let previous = tracker.low_signal_tool_calls;
        update_repetition_tracker(
            &mut tracker,
            &success(json!({"output":output,"exit_code":0})),
            tools::EXEC_COMMAND,
            &json!({"cmd":command}),
        );
        assert_eq!(tracker.low_signal_tool_calls - previous, u32::from(redundant));
    }
    let previous = tracker.low_signal_tool_calls;
    update_repetition_tracker(
        &mut tracker,
        &success(json!({"output":"beta\ngamma\n","exit_code":0})),
        tools::EXEC_COMMAND,
        &json!({"cmd":"sed -n '31,32p' .vtcode/context/tool_outputs/check.txt", "workdir":"other"}),
    );
    assert_eq!(tracker.low_signal_tool_calls, previous, "a different cwd is different evidence");
}

#[test]
fn running_sed_chunks_do_not_establish_positioned_evidence() {
    let args = json!({"cmd":"sed -n '10,12p' README.md"});
    for output in [
        json!({"output":"alpha\n", "session_id":"running"}),
        json!({"output":"alpha\n", "exit_code":null}),
    ] {
        let mut tracker = LoopTracker::new();
        for _ in 0..4 {
            update_repetition_tracker(&mut tracker, &success(output.clone()), tools::EXEC_COMMAND, &args);
        }
        assert!(!tracker.take_redundant_navigation_notice());
        assert_eq!(tracker.low_signal_tool_calls, 0);
        update_repetition_tracker(
            &mut tracker,
            &success(json!({"output":"alpha\n", "exit_code":0})),
            tools::EXEC_COMMAND,
            &args,
        );
        assert!(!tracker.take_redundant_navigation_notice(), "terminal output must supply fresh evidence");
        assert_eq!(tracker.low_signal_tool_calls, 0);
    }
}

#[test]
fn incomplete_failed_or_unpositioned_results_cannot_establish_redundant_evidence() {
    for output in [
        json!({"results":[search_row(10,"Overview")], "truncated":true}),
        json!({"results":[search_row(10,"Overview")], "spool_path":".vtcode/context/tool_outputs/search.txt"}),
        json!({"results":[search_row(10,"Overview")], "error":"failed"}),
        json!({"results":[{"path":"README.md","snippet":"Overview"}]}),
        json!({"results":[search_row(10,"Overview"), {"result_type":"definition"}]}),
    ] {
        let mut tracker = LoopTracker::new();
        update_repetition_tracker(&mut tracker, &success(output), tools::CODE_SEARCH, &json!({"query":"Overview"}));
        update_repetition_tracker(
            &mut tracker,
            &success(json!({"results":[search_row(10,"Overview")]})),
            tools::CODE_SEARCH,
            &json!({"query":"another"}),
        );
        assert!(!tracker.take_redundant_navigation_notice());
    }
    for status in [
        ToolExecutionStatus::Cancelled,
        ToolExecutionStatus::Failure {
            error: vtcode_core::tools::registry::ToolExecutionError::policy_violation(tools::CODE_SEARCH, "denied"),
        },
    ] {
        let mut tracker = LoopTracker::new();
        update_repetition_tracker(
            &mut tracker,
            &ToolPipelineOutcome::from_status(status),
            tools::CODE_SEARCH,
            &json!({"query":"Overview"}),
        );
        assert!(!tracker.take_redundant_navigation_notice());
        assert_eq!(tracker.low_signal_tool_calls, 0);
    }
}

#[test]
fn spooled_preview_and_model_reduction_cannot_establish_positioned_evidence() {
    use crate::agent::runloop::unified::turn::tool_outcomes::response_content::maybe_inline_spooled;
    use vtcode_core::core::agent::result_reducers::reduce_tool_result;

    let args = json!({"cmd":"sed -n '1,2100p' README.md"});
    let spooled = json!({
        "output":"row-1\nrow-2\n", "exit_code":0,
        "spool_path":".vtcode/context/tool_outputs/inspection.txt"
    });
    let model_payload: serde_json::Value =
        serde_json::from_str(&maybe_inline_spooled(tools::EXEC_COMMAND, &spooled)).unwrap();
    assert!(model_payload.get("output").is_none());

    let long = json!({"output":(1..=2100).map(|line| format!("row-{line}\n")).collect::<String>(), "exit_code":0});
    let reduced = reduce_tool_result(tools::EXEC_COMMAND, long.clone());
    assert_eq!(reduced["is_truncated"], true);
    let wide = json!({"output":format!("{}\nrow-2\n", "x".repeat(33_000)), "exit_code":0});
    assert_eq!(reduce_tool_result(tools::EXEC_COMMAND, wide.clone())["is_truncated"], true);
    for (input, fresh_args, fresh_output) in [
        (spooled, "sed -n '1,2p' README.md", "row-1\nrow-2\n"),
        (long, "sed -n '2001,2002p' README.md", "row-2001\nrow-2002\n"),
        (wide, "sed -n '2p' README.md", "row-2\n"),
        (json!({"output":"row-1\n", "exit_code":0, "is_truncated":true}), "sed -n '1p' README.md", "row-1\n"),
    ] {
        let mut tracker = LoopTracker::new();
        update_repetition_tracker(&mut tracker, &success(input), tools::EXEC_COMMAND, &args);
        let fresh = success(json!({"output":fresh_output, "exit_code":0}));
        let fresh_args = json!({"cmd":fresh_args});
        update_repetition_tracker(&mut tracker, &fresh, tools::EXEC_COMMAND, &fresh_args);
        assert!(!tracker.take_redundant_navigation_notice());
        update_repetition_tracker(&mut tracker, &fresh, tools::EXEC_COMMAND, &fresh_args);
        assert!(tracker.take_redundant_navigation_notice());
    }
}

#[test]
fn successful_docs_edit_invalidates_retained_search_evidence() {
    let mut tracker = LoopTracker::new();
    let hit = success(json!({"results":[search_row(10,"## Overview")]}));
    let args = json!({"query":"Overview", "path":"README.md"});
    update_repetition_tracker(&mut tracker, &hit, tools::CODE_SEARCH, &args);
    update_repetition_tracker(
        &mut tracker,
        &success(json!({"success":true})),
        tools::APPLY_PATCH,
        &json!({"input":"*** Begin Patch\n*** Update File: README.md\n@@\n-old\n+new\n*** End Patch\n"}),
    );
    update_repetition_tracker(&mut tracker, &hit, tools::CODE_SEARCH, &args);
    assert_eq!(tracker.low_signal_tool_calls, 0);
    assert!(!tracker.take_redundant_navigation_notice());
}

#[test]
fn spool_page_is_distinct_from_source_without_provenance() {
    let mut tracker = LoopTracker::new();
    let result = success(json!({"output":"alpha\nbeta\n", "exit_code":0}));
    for command in [
        "sed -n '1,2p' README.md",
        "sed -n '1,2p' .vtcode/context/tool_outputs/output.txt",
    ] {
        update_repetition_tracker(&mut tracker, &result, tools::EXEC_COMMAND, &json!({"cmd":command}));
        assert!(!tracker.take_redundant_navigation_notice());
    }
    update_repetition_tracker(
        &mut tracker,
        &result,
        tools::EXEC_COMMAND,
        &json!({"cmd":"sed -n '1,2p' .vtcode/context/tool_outputs/output.txt"}),
    );
    assert!(tracker.take_redundant_navigation_notice());
}

#[test]
fn failed_patch_preserves_evidence_and_changed_fresh_read_is_usable() {
    let mut tracker = LoopTracker::new();
    let args = json!({"cmd":"sed -n '4,5p' README.md"});
    let original = success(json!({"output":"old\ncontext\n", "exit_code":0}));
    update_repetition_tracker(&mut tracker, &original, tools::EXEC_COMMAND, &args);
    update_repetition_tracker(
        &mut tracker,
        &success(json!({"success":false,"conflict":true})),
        tools::APPLY_PATCH,
        &json!({"input":"*** Begin Patch\n*** Update File: README.md\n@@\n-old\n+new\n*** End Patch\n"}),
    );
    let changed = success(json!({"output":"new disk content\ncontext\n", "exit_code":0}));
    update_repetition_tracker(&mut tracker, &changed, tools::EXEC_COMMAND, &args);
    assert!(!tracker.take_redundant_navigation_notice());
    update_repetition_tracker(&mut tracker, &changed, tools::EXEC_COMMAND, &args);
    assert!(tracker.take_redundant_navigation_notice());
}

#[test]
fn context_compaction_discards_evidence_without_replenishing_notices_or_verifier_state() {
    let mut tracker = LoopTracker::with_verification_snapshot((true, 1));
    let signatures = vec!["retained line".to_string()];
    assert!(!tracker.record_navigation_evidence(&signatures));
    assert!(tracker.record_navigation_evidence(&signatures));
    assert!(tracker.take_redundant_navigation_notice());
    tracker.clear_navigation_evidence();
    assert!(tracker.verification_is_pending());

    assert!(!tracker.record_navigation_evidence(&signatures), "cleared context needs fresh evidence");
    assert!(tracker.record_navigation_evidence(&signatures));
    assert!(!tracker.take_redundant_navigation_notice(), "compaction cannot replenish coaching");
}

#[test]
fn completed_verification_invalidates_positioned_evidence() {
    let mut tracker = LoopTracker::new();
    let read_args = json!({"cmd":"sed -n '7,8p' README.md"});
    let read = success(json!({"output":"seventh\neighth\n", "exit_code":0}));
    update_repetition_tracker(&mut tracker, &read, tools::EXEC_COMMAND, &read_args);
    update_repetition_tracker(
        &mut tracker,
        &success(json!({"output":"ok", "exit_code":0})),
        tools::EXEC_COMMAND,
        &json!({"cmd":"cargo check --locked"}),
    );
    update_repetition_tracker(&mut tracker, &read, tools::EXEC_COMMAND, &read_args);
    assert!(!tracker.take_redundant_navigation_notice());
    update_repetition_tracker(&mut tracker, &read, tools::EXEC_COMMAND, &read_args);
    assert!(tracker.take_redundant_navigation_notice());
}

#[test]
fn bounded_evidence_ledger_keeps_unrecorded_rows_productive() {
    let mut tracker = LoopTracker::new();
    let signatures: Vec<_> = (0..4100).map(|n| format!("row{n}")).collect();
    assert!(!tracker.record_navigation_evidence(&signatures));
    assert!(tracker.record_navigation_evidence(&signatures[..4096]));
    assert!(!tracker.record_navigation_evidence(&signatures[4096..]));
}

#[test]
fn balancer_recovery_preserves_retained_evidence_but_resets_churn() {
    // Synthesis leaves context available, so it must not make an unchanged
    // read novel. Only churn counters reset before the bounded execution phase.
    let mut tracker = LoopTracker::new();
    let signatures = vec!["retained line".to_string()];
    assert!(!tracker.record_navigation_evidence(&signatures));
    assert!(tracker.record_navigation_evidence(&signatures));
    tracker.reset_after_balancer_recovery();
    assert!(tracker.record_navigation_evidence(&signatures), "post-recovery resume must remember retained rows");
}

#[test]
fn readme_session_inspection_replay() {
    // Model-facing range lines are replaced by stable anonymous row IDs.
    // Other outputs retain status and truncation metadata, not their content.
    let fixture: Vec<serde_json::Value> = serde_json::from_str(include_str!("readme_inspection_fixture.json")).unwrap();
    let mut tracker = LoopTracker::new();
    let mut notices = Vec::new();
    let mut observed = Vec::new();
    for step in fixture {
        let index = step["index"].as_u64().unwrap();
        update_repetition_tracker(
            &mut tracker,
            &success(step["output"].clone()),
            step["name"].as_str().unwrap(),
            &step["args"],
        );
        if [45, 47, 49, 57, 63, 65, 70, 101, 124, 126, 132].contains(&index) {
            observed.push((index, tracker.evidence_count_for_test()));
        }
        if tracker.take_redundant_navigation_notice() {
            notices.push(index);
        }
    }
    assert_eq!(
        observed,
        vec![
            (45, 120),
            (47, 260),
            (49, 260),
            (57, 350),
            (63, 350),
            (65, 0),
            (70, 111),
            (101, 0),
            (124, 120),
            (126, 180),
            (132, 0)
        ]
    );
    assert!(notices.is_empty());
}

fn ranged_read(command: &str, marker: &str) -> (serde_json::Value, ToolPipelineOutcome) {
    // Unique filler per call so row fingerprinting (which keys on text) can
    // never fire here: deltas below prove the range-coverage ledger alone.
    let output = (1..=8)
        .map(|line| format!("{marker} filler line {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    (json!({"cmd":command}), success(json!({"output":output, "exit_code":0})))
}

/// Condensed replay of session 20261202T043557Z turn 3, whose seven
/// overlapping README reads (all textually unique `;`-chains or narrowed
/// ranges) tripped no guard: row fingerprints need bare commands, exact
/// families never repeat, and coarse families cover only listings.
#[test]
fn chained_and_narrowed_rereads_flag_once_ranges_are_covered() {
    let mut tracker = LoopTracker::new();
    for (index, (command, redundant)) in [
        ("sed -n '1,120p' README.md; echo '==='; sed -n '1,120p' docs/README.md", false),
        ("sed -n '1,60p' README.md; echo '==='; sed -n '1,60p' docs/README.md; echo '==='; sed -n '1,100p' docs/tools/tool_specs.md", false),
        ("head -n 60 README.md", true),
        ("sed -n '24,60p' README.md", true),
        ("sed -n '1,110p' README.md", true),
        ("sed -n '95,145p' docs/README.md", false),
        ("sed -n '215,232p' docs/README.md", false),
        ("sed -n '1,10p' docs/README.md; echo '==='; sed -n '215,232p' docs/README.md", true),
    ]
    .into_iter()
    .enumerate()
    {
        let previous = tracker.low_signal_tool_calls;
        let (args, outcome) = ranged_read(command, command);
        update_repetition_tracker(&mut tracker, &outcome, tools::EXEC_COMMAND, &args);
        assert_eq!(tracker.low_signal_tool_calls - previous, u32::from(redundant), "{command}");
        if index == 2 {
            // `head` has no row fingerprint: this latch proves the range path.
            assert!(tracker.take_redundant_navigation_notice());
        }
    }
    assert!(!tracker.take_redundant_navigation_notice(), "coaching stays once per turn");
}

#[test]
fn chained_then_bare_narrowing_flags_on_ranges_despite_identical_text() {
    // Row fingerprints only see bare commands, so the chained read below
    // establishes no rows: the narrowed re-read must still flag on ranges
    // even though every returned line is byte-identical.
    let mut tracker = LoopTracker::new();
    let output = success(json!({"output":"same\nlines\nhere\n", "exit_code":0}));
    update_repetition_tracker(
        &mut tracker,
        &output,
        tools::EXEC_COMMAND,
        &json!({"cmd":"sed -n '1,120p' README.md; echo '==='; sed -n '1,10p' docs/README.md"}),
    );
    let previous = tracker.low_signal_tool_calls;
    update_repetition_tracker(&mut tracker, &output, tools::EXEC_COMMAND, &json!({"cmd":"sed -n '1,60p' README.md"}));
    assert_eq!(tracker.low_signal_tool_calls, previous + 1);
    assert!(tracker.take_redundant_navigation_notice());
}

#[test]
fn reread_ranges_veto_novel_segments_but_still_record() {
    let mut tracker = LoopTracker::new();
    // A covered read beside a fresh search: ranges union, no flag.
    for (command, redundant) in [
        ("sed -n '1,120p' README.md", false),
        ("sed -n '1,60p' README.md; rg -n tool README.md | head -n 40", false),
        ("head -n 60 README.md", true),
    ] {
        let previous = tracker.low_signal_tool_calls;
        let (args, outcome) = ranged_read(command, command);
        update_repetition_tracker(&mut tracker, &outcome, tools::EXEC_COMMAND, &args);
        assert_eq!(tracker.low_signal_tool_calls - previous, u32::from(redundant), "{command}");
    }
    // Awk computes its output: same range, distinct programs, never a re-read.
    let mut awk = LoopTracker::new();
    for command in [
        "awk 'NR>=1 && NR<=5 {print $1}' README.md",
        "awk 'NR>=1 && NR<=5 {print $2}' README.md",
    ] {
        let previous = awk.low_signal_tool_calls;
        let (args, outcome) = ranged_read(command, command);
        update_repetition_tracker(&mut awk, &outcome, tools::EXEC_COMMAND, &args);
        assert_eq!(awk.low_signal_tool_calls, previous, "{command}");
    }
}

#[test]
fn reread_ranges_skip_truncated_output_and_cd_commands() {
    let mut tracker = LoopTracker::new();
    // Truncated output may not have served every line: record nothing.
    update_repetition_tracker(
        &mut tracker,
        &success(json!({"output":"partial\n", "exit_code":0, "output_truncated":true})),
        tools::EXEC_COMMAND,
        &json!({"cmd":"sed -n '1,120p' README.md"}),
    );
    let (args, outcome) = ranged_read("head -n 60 README.md", "after-truncation");
    let previous = tracker.low_signal_tool_calls;
    update_repetition_tracker(&mut tracker, &outcome, tools::EXEC_COMMAND, &args);
    assert_eq!(tracker.low_signal_tool_calls, previous, "truncated reads establish no coverage");

    // `cd` makes path identity ambiguous: record nothing, flag nothing.
    let mut cwd = LoopTracker::new();
    let (cd_args, cd_outcome) = ranged_read("cd docs && sed -n '1,60p' README.md", "cd-read");
    update_repetition_tracker(&mut cwd, &cd_outcome, tools::EXEC_COMMAND, &cd_args);
    let (args, outcome) = ranged_read("sed -n '1,60p' README.md", "after-cd");
    let previous = cwd.low_signal_tool_calls;
    update_repetition_tracker(&mut cwd, &outcome, tools::EXEC_COMMAND, &args);
    assert_eq!(cwd.low_signal_tool_calls, previous, "cd reads establish no coverage");

    // Same path under another workdir is a different file.
    let mut dirs = LoopTracker::new();
    let (args, outcome) = ranged_read("sed -n '1,60p' README.md", "root-read");
    update_repetition_tracker(&mut dirs, &outcome, tools::EXEC_COMMAND, &args);
    let previous = dirs.low_signal_tool_calls;
    update_repetition_tracker(
        &mut dirs,
        &outcome,
        tools::EXEC_COMMAND,
        &json!({"cmd":"sed -n '1,60p' README.md", "workdir":"other"}),
    );
    assert_eq!(dirs.low_signal_tool_calls, previous, "a different cwd is different evidence");
}

#[test]
fn reread_ranges_clear_on_mutation() {
    let mut tracker = LoopTracker::new();
    let (args, outcome) = ranged_read("sed -n '1,60p' README.md", "before-edit");
    update_repetition_tracker(&mut tracker, &outcome, tools::EXEC_COMMAND, &args);
    update_repetition_tracker(
        &mut tracker,
        &success(json!({"success":true})),
        tools::APPLY_PATCH,
        &json!({"input":"*** Begin Patch\n*** Update File: README.md\n@@\n-old\n+new\n*** End Patch\n"}),
    );
    let (args, outcome) = ranged_read("sed -n '1,60p' README.md", "after-edit");
    let previous = tracker.low_signal_tool_calls;
    update_repetition_tracker(&mut tracker, &outcome, tools::EXEC_COMMAND, &args);
    assert_eq!(tracker.low_signal_tool_calls, previous, "edits invalidate served ranges");
    update_repetition_tracker(&mut tracker, &outcome, tools::EXEC_COMMAND, &args);
    assert_eq!(tracker.low_signal_tool_calls, previous + 1, "second post-edit read is redundant again");
}

#[test]
fn reread_ranges_ignore_piped_reads_that_served_no_positioned_lines() {
    // Piped stages transform output downstream, so the requested range is
    // not positioned file evidence (mirrors the row-fingerprint verbatim
    // gate): `| head` serves only a prefix, `| wc -l` serves zero lines.
    // Crediting the full range flags later genuine reads of never-served
    // lines and trips the turn balancer's early recovery.
    let mut piped = LoopTracker::new();
    for command in [
        "sed -n '1,200p' README.md | head -n 60",
        "sed -n '61,120p' README.md",
        "sed -n '1,120p' README.md | wc -l",
        "sed -n '1,60p' README.md",
    ] {
        let previous = piped.low_signal_tool_calls;
        let (args, outcome) = ranged_read(command, command);
        update_repetition_tracker(&mut piped, &outcome, tools::EXEC_COMMAND, &args);
        assert_eq!(piped.low_signal_tool_calls, previous, "{command} must not flag");
    }
    assert!(!piped.take_redundant_navigation_notice());

    // Control: the same ranges read bare still flag as redundant. `head`
    // has no row fingerprint, so this latch proves the range path (bare
    // sed narrowing with identical text flags via retained rows instead,
    // covered by overlapping_sed_pages_only_count_as_redundant_when_all_lines_were_seen).
    let mut bare = LoopTracker::new();
    for (command, redundant) in [("sed -n '1,120p' README.md", false), ("head -n 60 README.md", true)] {
        let previous = bare.low_signal_tool_calls;
        let (args, outcome) = ranged_read(command, command);
        update_repetition_tracker(&mut bare, &outcome, tools::EXEC_COMMAND, &args);
        assert_eq!(bare.low_signal_tool_calls - previous, u32::from(redundant), "{command}");
    }
    assert!(bare.take_redundant_navigation_notice());
}

#[test]
fn shell_read_coverage_handles_subset_partial_and_degenerate_ranges() {
    let mut tracker = LoopTracker::new();
    let r = |path: &str, start: usize, end: usize| (path.to_string(), start, end);
    assert!(!tracker.record_shell_read_coverage("", &[r("a.md", 1, 120)]));
    assert!(tracker.record_shell_read_coverage("", &[r("a.md", 1, 60)]));
    assert!(tracker.record_shell_read_coverage("", &[r("a.md", 24, 44)]));
    assert!(!tracker.record_shell_read_coverage("", &[r("a.md", 100, 140)]), "partial overlap stays novel");
    assert!(!tracker.record_shell_read_coverage("", &[r("b.md", 1, 60)]), "other paths stay novel");
    assert!(!tracker.record_shell_read_coverage("", &[]), "no reads, no verdict");
    assert!(!tracker.record_shell_read_coverage("", &[r("a.md", 60, 24)]), "inverted ranges claim nothing");
    assert!(!tracker.record_shell_read_coverage("", &[r("a.md", 0, 5)]), "line 0 serves nothing");
    // Degenerate ranges record nothing: on a fresh ledger, line 1 is novel
    // even after a (0, 5) report.
    let mut degenerate = LoopTracker::new();
    assert!(!degenerate.record_shell_read_coverage("", &[r("a.md", 0, 5)]));
    assert!(!degenerate.record_shell_read_coverage("", &[r("a.md", 1, 5)]));
    // Adjacent served ranges compose: 1-60 then 61-120 covers 1-120.
    let mut adjacent = LoopTracker::new();
    assert!(!adjacent.record_shell_read_coverage("", &[r("a.md", 1, 60)]));
    assert!(!adjacent.record_shell_read_coverage("", &[r("a.md", 61, 120)]));
    assert!(adjacent.record_shell_read_coverage("", &[r("a.md", 1, 120)]));
}
