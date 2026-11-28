//! Subagent summary parsing and memory aggregation.

use super::*;

#[test]
fn parse_subagent_summary_markdown_reads_fixed_contract() {
    let parsed = parse_subagent_summary_markdown(
        "## Summary\n- Investigated compaction flow\n\n## Facts\n- `context.dynamic.retained_user_messages` defaults to 4\n- `read_file` duplicates are deduped locally\n\n## Touched Files\n- src/agent/runloop/unified/turn/compaction.rs\n\n## Verification\n- Run cargo check\n\n## Open Questions\n- Should batch reads be deduped too?\n",
    )
    .expect("structured summary should parse");

    assert_eq!(parsed.summary, vec!["Investigated compaction flow"]);
    assert_eq!(
        parsed.facts,
        vec![
            "`context.dynamic.retained_user_messages` defaults to 4",
            "`read_file` duplicates are deduped locally",
        ]
    );
    assert_eq!(parsed.touched_files, vec!["src/agent/runloop/unified/turn/compaction.rs"]);
    assert_eq!(parsed.verification, vec!["Run cargo check"]);
    assert_eq!(parsed.open_questions, vec!["Should batch reads be deduped too?"]);
}

#[test]
fn parse_subagent_summary_markdown_treats_none_sections_as_empty() {
    let parsed = parse_subagent_summary_markdown(
        "## Summary\n- None\n\n## Facts\n- None\n\n## Touched Files\n- None\n\n## Verification\n- None\n\n## Open Questions\n- None\n",
    )
    .expect("structured summary should parse");

    assert!(parsed.summary.is_empty());
    assert!(parsed.facts.is_empty());
    assert!(parsed.touched_files.is_empty());
    assert!(parsed.verification.is_empty());
    assert!(parsed.open_questions.is_empty());
}

#[test]
fn parse_subagent_summary_markdown_rejects_unstructured_text() {
    assert!(parse_subagent_summary_markdown("plain paragraph without headings").is_none());
}

#[test]
fn build_subagent_memory_update_aggregates_structured_child_results() {
    let output = serde_json::json!({
        "completed": true,
        "entry": {
            "agent_name": "reviewer",
            "summary": "## Summary\n- Investigated compaction flow\n- Confirmed contract\n\n## Facts\n- Local compaction dedupes repeated reads\n\n## Touched Files\n- src/agent/runloop/unified/turn/compaction.rs\n\n## Verification\n- Run cargo check\n\n## Open Questions\n- None\n"
        }
    });

    let update = build_subagent_memory_update(&output).expect("update");

    assert_eq!(
        update.grounded_facts,
        vec![GroundedFactRecord {
            fact: "Local compaction dedupes repeated reads".to_string(),
            source: "subagent:reviewer".to_string(),
        }]
    );
    assert_eq!(update.touched_files, vec!["src/agent/runloop/unified/turn/compaction.rs".to_string()]);
    assert_eq!(update.verification_todo, vec!["Run cargo check".to_string()]);
    assert_eq!(
        update.delegation_notes,
        vec!["reviewer: Investigated compaction flow | Confirmed contract".to_string()]
    );
}

#[test]
fn build_subagent_memory_update_ignores_background_subprocess_entries() {
    // `agent wait` returns managed background subprocess entries with the same
    // `completed`/`entry` envelope as delegated children. Their readiness text
    // is not a delegated summary and must not enter session memory.
    let output = serde_json::json!({
        "completed": true,
        "entry": {
            "agent_name": "background-demo",
            "desired_enabled": false,
            "status": "stopped",
            "summary": "[demo-background-subagent] ready pid=123"
        }
    });

    assert!(
        build_subagent_memory_update(&output).is_none(),
        "background subprocess completion must not become a delegated memory note"
    );
}

#[test]
fn build_subagent_memory_update_falls_back_to_raw_summary() {
    let output = serde_json::json!({
        "status": "completed",
        "agent_name": "worker",
        "summary": "plain child summary"
    });

    let update = build_subagent_memory_update(&output).expect("update");

    assert!(update.grounded_facts.is_empty());
    assert!(update.touched_files.is_empty());
    assert_eq!(update.delegation_notes, vec!["worker: plain child summary".to_string()]);
}

#[test]
fn build_subagent_memory_update_ignores_empty_structured_summary() {
    let output = serde_json::json!({
        "status": "completed",
        "agent_name": "worker",
        "summary": "## Summary\n- None\n\n## Facts\n- None\n\n## Touched Files\n- None\n\n## Verification\n- None\n\n## Open Questions\n- None\n"
    });

    assert!(build_subagent_memory_update(&output).is_none());
}
