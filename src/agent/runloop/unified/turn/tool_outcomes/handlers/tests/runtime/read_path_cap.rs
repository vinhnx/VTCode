use super::*;
use crate::agent::runloop::unified::turn::tool_outcomes::handlers::record_spool_provenance;

#[tokio::test]
async fn path_cap_shares_counter_across_spellings_and_resets_on_write() {
    let mut backing = TestContextBacking::new().await;
    let sample_path = backing.sample_file.to_string_lossy().to_string();
    let mut ctx = backing.turn_processing_context();

    // Alternate absolute and workspace-relative spellings of the same file
    // with overlapping slices (so the identical-slice family guard stays
    // out and exploration counting does not exempt them): all six count
    // toward ONE normalized counter.
    // Seven overlapping reads: the first extent is free under
    // overlap-aware counting, so this puts the counter at the cap.
    for idx in 0..7 {
        let spelling = if idx % 2 == 0 {
            sample_path.clone()
        } else {
            "sample.txt".to_string()
        };
        let args = json!({"path": spelling, "offset": 1, "limit": 2 + idx});
        let outcome =
            enforce_repeated_read_only_call_guard(&mut ctx, &format!("read_{idx}"), tool_names::READ_FILE, &args, true);
        assert!(outcome.is_none(), "read {idx} must pass (shared counter at {})", idx);
    }

    // Seventh read trips the shared cap; the message keeps the raw spelling
    // the model used, matching the read-after-write guard's display choice.
    let tripped = enforce_repeated_read_only_call_guard(
        &mut ctx,
        "read_tripped",
        tool_names::READ_FILE,
        &json!({"path": "sample.txt", "offset": 1, "limit": 8}),
        true,
    );
    assert!(matches!(tripped, Some(ValidationResult::ReadCapBlocked)));
    assert!(
        ctx.working_history
            .iter()
            .any(|message| message.content.as_text().contains("Repeated reads of 'sample.txt'")),
        "block message must show the spelling the model used"
    );

    // A successful write resets this path's counter: post-write reads are
    // verification of new content, not pagination.
    ctx.harness_state.record_written_file(&sample_path);
    let after_write = enforce_repeated_read_only_call_guard(
        &mut ctx,
        "read_after_write",
        tool_names::READ_FILE,
        &json!({"path": sample_path, "offset": 1, "limit": 1}),
        true,
    );
    assert!(after_write.is_none(), "post-write verification read must pass");
}

/// Session 20261126T034753Z: after `transcript_render.rs` hit the path cap,
/// the model re-read the spooled output of an earlier compound read of it six
/// times. A spool read now charges the files the spool was read from.
#[tokio::test]
async fn spool_copy_of_capped_path_is_blocked_and_charges_its_sources() {
    let mut backing = TestContextBacking::new().await;
    let workspace = backing.sample_file.parent().expect("sample file has a parent").to_path_buf();
    let mut ctx = backing.turn_processing_context();
    let spool = ".vtcode/context/tool_outputs/write_stdin_run-b7d9e0b9.txt";
    let source_command = "sed -n '474,635p' sample.txt | cat\necho \"===LOCALES===\"\nsed -n '1,40p' other.txt";
    record_spool_provenance(
        ctx.harness_state,
        &workspace,
        tool_names::EXEC_COMMAND,
        &json!({"cmd": source_command}),
        &json!({"output": "...", "spool_path": spool}),
    );

    // Six overlapping direct reads of the source (first extent free), then
    // one spool read: six charges, at the cap but not over it.
    for idx in 0..6 {
        let args = json!({"path": "sample.txt", "offset": 1, "limit": 2 + idx});
        let outcome =
            enforce_repeated_read_only_call_guard(&mut ctx, &format!("read_{idx}"), tool_names::READ_FILE, &args, true);
        assert!(outcome.is_none(), "direct read {idx} must pass");
    }
    let spool_read = |range: &str| json!({"cmd": format!("sed -n '{range}p' {spool}")});
    let first_copy_read = enforce_repeated_read_only_call_guard(
        &mut ctx,
        "spool_0",
        tool_names::EXEC_COMMAND,
        &spool_read("1,200"),
        true,
    );
    assert!(first_copy_read.is_none(), "the sixth charge is still within the cap");

    let blocked = enforce_repeated_read_only_call_guard(
        &mut ctx,
        "spool_1",
        tool_names::EXEC_COMMAND,
        &spool_read("100,200"),
        true,
    );
    assert!(matches!(blocked, Some(ValidationResult::ReadCapBlocked)));
    assert!(
        ctx.working_history
            .iter()
            .any(|message| message.content.as_text().contains("is a saved copy of 'sample.txt'")),
        "block message must name the capped source: {:?}",
        ctx.working_history
            .iter()
            .map(|message| message.content.as_text())
            .collect::<Vec<_>>()
    );

    // The other source only received spool charges, so a direct read of it
    // still passes: blocking is per source, not per spool.
    let other = enforce_repeated_read_only_call_guard(
        &mut ctx,
        "other",
        tool_names::READ_FILE,
        &json!({"path": "other.txt"}),
        true,
    );
    assert!(other.is_none());
}

#[tokio::test]
async fn spool_without_recorded_sources_keeps_its_own_path_count_only() {
    let mut backing = TestContextBacking::new().await;
    let workspace = backing.sample_file.parent().expect("sample file has a parent").to_path_buf();
    let mut ctx = backing.turn_processing_context();
    let spool = ".vtcode/context/tool_outputs/write_stdin_run-cafe.txt";
    // `cargo check` output is not a copy of any workspace file.
    record_spool_provenance(
        ctx.harness_state,
        &workspace,
        tool_names::EXEC_COMMAND,
        &json!({"cmd": "cargo check --locked"}),
        &json!({"output": "...", "spool_path": spool}),
    );
    for idx in 0..6 {
        let args = json!({"path": "sample.txt", "offset": idx + 1, "limit": 1});
        assert!(
            enforce_repeated_read_only_call_guard(&mut ctx, &format!("read_{idx}"), tool_names::READ_FILE, &args, true)
                .is_none()
        );
    }
    let spool_read = json!({"cmd": format!("sed -n '1,80p' {spool}")});
    let outcome = enforce_repeated_read_only_call_guard(&mut ctx, "spool", tool_names::EXEC_COMMAND, &spool_read, true);
    assert!(outcome.is_none(), "an unrelated spool must stay readable after another path is capped");
}
