use std::io::{BufReader, Cursor};

use super::*;

const THREAD_EVENT_TRACE: &str = r#"{"type":"turn.started"}
{"type":"item.completed","item":{"id":"1","type":"tool_invocation","tool_name":"exec_command","status":"completed"}}
{"type":"item.completed","item":{"id":"2","type":"tool_invocation","tool_name":"exec_command","status":"failed","outcome":"timeout"}}
{"type":"turn.completed","usage":{"input_tokens":8,"cached_input_tokens":3,"cache_creation_tokens":1,"output_tokens":5}}
{"type":"item.completed","item":{"id":"3","type":"tool_output","output":"private output"}}
"#;

#[test]
fn summarizes_deepseek_baseline_without_retaining_raw_text() {
    let trace = r#"
{"step":1,"tool":"exec_command","latency_ms":12,"output":"secret command output","tokens":{"input":100,"output":20,"cached":40}}
{"step":2,"tool":"read_file","latency_ms":20,"error":"timeout"}
"#;

    let summary = analyze_jsonl(trace).expect("trace should parse");

    assert_eq!(summary.steps, 2);
    assert_eq!(summary.tool_calls, 2);
    assert_eq!(summary.tool_counts["exec_command"], 1);
    assert_eq!(summary.tool_counts["read_file"], 1);
    assert_eq!(summary.error_categories["timeout"], 1);
    assert_eq!(summary.output_bytes, 21);
    assert_eq!(summary.token_usage.input_tokens, 100);
    assert_eq!(summary.token_usage.output_tokens, 20);
    assert_eq!(summary.token_usage.cached_input_tokens, 40);
    assert!(
        !serde_json::to_string(&summary)
            .expect("summary should serialize")
            .contains("secret command output")
    );
}

#[test]
fn skill_tools_keep_their_names_for_trigger_grading() {
    // Skill-trigger evals grade `expected_tools: ["load_skill"]` against
    // tool_counts, so the skill tools must not collapse into other_tool.
    let trace = r#"{"type":"item.completed","item":{"id":"1","type":"tool_invocation","tool_name":"list_skills","status":"completed"}}
{"type":"item.completed","item":{"id":"2","type":"tool_invocation","tool_name":"load_skill","status":"completed"}}
{"type":"item.completed","item":{"id":"3","type":"tool_invocation","tool_name":"load_skill_resource","status":"completed"}}
"#;
    let summary = analyze_jsonl(trace).expect("trace should parse");
    assert_eq!(summary.tool_counts["list_skills"], 1);
    assert_eq!(summary.tool_counts["load_skill"], 1);
    assert_eq!(summary.tool_counts["load_skill_resource"], 1);
    assert!(!summary.tool_counts.contains_key(OTHER_TOOL_LABEL));
}

#[test]
fn matches_known_deepseek_baseline_counts_with_compact_fixture() {
    let mut trace = String::new();
    for step in 1..=453 {
        trace.push_str(&format!(
            r#"{{"step":{step},"tool":"exec_command"}}
"#
        ));
    }
    trace.push_str(
        r#"{"tool":"exec_command"}
{"tool":"read_file"}
{"tool":"read_file"}
{"tool":"write_file"}
{"tool":"write_file"}
{"tool":"search"}
{"tool":"search"}
{"tool":"search"}
{"tool":"search"}
{"tool":"search"}
{"tool":"search"}
{"tool":"search"}
{"tool":"search"}
{"tool":"search"}
{"tool":"search"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
{"error":"timeout"}
"#,
    );

    let summary = analyze_jsonl(&trace).expect("baseline fixture should parse");

    assert_eq!(summary.steps, 453);
    assert_eq!(summary.tool_calls, 468);
    assert_eq!(summary.error_categories.values().sum::<u64>(), 20);
}

#[test]
fn parses_thread_events_and_skips_bad_or_unknown_lines() {
    let input = format!("{}\nnot json\n{{\"future\":true}}\n", THREAD_EVENT_TRACE);
    let summary = analyze_jsonl(&input).expect("trace should parse");

    assert_eq!(summary.turns, 1);
    assert_eq!(summary.steps, 2);
    assert_eq!(summary.tool_calls, 2);
    assert_eq!(summary.repeated_calls, 1);
    assert_eq!(summary.error_categories["timeout"], 1);
    assert_eq!(summary.output_bytes, 14);
    assert_eq!(summary.token_usage.input_tokens, 8);
    assert_eq!(summary.token_usage.cached_input_tokens, 3);
    assert_eq!(summary.malformed_lines, 1);
    assert_eq!(summary.unrecognized_lines, 1);
}

#[test]
fn reports_latency_statistics_and_file_errors_with_context() {
    let summary = analyze_jsonl(
        "{\"step\":1,\"latency_ms\":30}\n{\"step\":2,\"latency_ms\":10}\n{\"step\":3,\"latency_ms\":20}\n",
    )
    .expect("latency trace should parse");
    assert_eq!(summary.latency.count, 3);
    assert_eq!(summary.latency.total_ms, 60);
    assert_eq!(summary.latency.p50_ms, Some(20));
    assert_eq!(summary.latency.p95_ms, Some(30));

    let missing = analyze_jsonl_file("/path/that/does/not/exist.jsonl").expect_err("missing file should fail");
    assert!(missing.to_string().contains("read trace file"));
}

#[test]
fn redacts_untrusted_labels_and_counts_event_errors_once() {
    let input = r#"{"type":"error","error":"secret command output timeout"}
{"type":"turn.failed","error_category":"FS_STALE_VERSION","error":"private details"}
{"step":1,"tool":"rm /sensitive/project","error":{"type":"secret_error"}}
"#;

    let summary = analyze_jsonl(input).expect("trace should parse");
    let serialized = serde_json::to_string(&summary).expect("summary should serialize");

    assert_eq!(summary.error_categories.values().sum::<u64>(), 3);
    assert_eq!(summary.error_categories["timeout"], 1);
    assert_eq!(summary.error_categories["fs_stale_version"], 1);
    assert_eq!(summary.error_categories["error"], 1);
    assert_eq!(summary.tool_counts["other_tool"], 1);
    assert!(!serialized.contains("secret command output"));
    assert!(!serialized.contains("/sensitive/project"));
    assert!(!serialized.contains("secret_error"));
}

#[test]
fn classifies_unrelated_goal_text_by_its_actual_error() {
    let summary = analyze_jsonl(
        r#"{"error":"goal timeout"}
{"error":"invalid goal update"}
"#,
    )
    .expect("trace should parse");

    assert_eq!(summary.error_categories["timeout"], 1);
    assert_eq!(summary.error_categories["invalid_goal_update"], 1);
}

#[test]
fn saturates_latency_total_on_overflow() {
    let input = format!("{{\"latency_ms\":{0}}}\n{{\"latency_ms\":{0}}}\n", u64::MAX);

    let summary = analyze_jsonl(&input).expect("trace should parse");

    assert_eq!(summary.latency.total_ms, u64::MAX);
    assert_eq!(summary.latency.max_ms, Some(u64::MAX));
}

#[test]
fn prefers_per_turn_usage_over_thread_aggregate_and_reads_thread_turn_count() {
    let input = r#"{"type":"turn.completed","usage":{"input_tokens":3,"cached_input_tokens":1,"output_tokens":2}}
{"type":"thread.completed","num_turns":7,"usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":8},"result":"private assistant result"}
"#;

    let summary = analyze_jsonl(input).expect("trace should parse");

    assert_eq!(summary.turns, 7);
    assert_eq!(summary.token_usage.input_tokens, 3);
    assert_eq!(summary.token_usage.cached_input_tokens, 1);
    assert_eq!(summary.token_usage.output_tokens, 2);
    assert_eq!(summary.output_bytes, 0);
}

#[test]
fn falls_back_to_thread_aggregate_usage_when_turn_usage_is_missing() {
    let input = r#"{"type":"thread.completed","num_turns":4,"usage":{"input_tokens":10,"cached_input_tokens":4,"cache_creation_tokens":2,"output_tokens":8}}
"#;

    let summary = analyze_jsonl(input).expect("trace should parse");

    assert_eq!(summary.turns, 4);
    assert_eq!(summary.token_usage.input_tokens, 10);
    assert_eq!(summary.token_usage.cached_input_tokens, 4);
    assert_eq!(summary.token_usage.cache_creation_tokens, 2);
    assert_eq!(summary.token_usage.output_tokens, 8);
}

#[test]
fn buffered_reader_api_matches_text_analysis() {
    let input = "{\"step\":1,\"tool\":\"read_file\",\"latency_ms\":12}\n";

    let from_text = analyze_jsonl(input).expect("text trace should parse");
    let from_reader =
        analyze_jsonl_reader(BufReader::new(Cursor::new(input.as_bytes()))).expect("buffered trace should parse");

    assert_eq!(from_reader, from_text);
}

#[test]
fn parses_nested_deepseek_envelopes_and_camel_case_usage() {
    let input = r#"{"type":"turn/start","time":100,"data":{"turn":1}}
{"type":"step/start","time":110,"data":{"step":1,"turn":1}}
{"type":"assistant/message","data":{"step":1,"usage":{"inputTokens":100,"outputTokens":20,"cacheReadTokens":40,"reasoningTokens":7}}}
{"type":"tool/call","time":120,"data":{"name":"read_file","arguments":"private arguments","step":1,"turn":1}}
{"type":"tool/result","time":150,"data":{"step":1,"turn":1,"message":{"content":[{"type":"text","content":["private output"],"isError":true}]}}}
{"type":"step/end","time":180,"data":{"step":1,"turn":1}}
{"type":"turn/end","time":200,"data":{"turn":1,"reason":{}}}
"#;

    let summary = analyze_jsonl(input).expect("nested trace should parse");
    let serialized = serde_json::to_string(&summary).expect("summary should serialize");

    assert_eq!(summary.turns, 1);
    assert_eq!(summary.steps, 1);
    assert_eq!(summary.tool_calls, 1);
    assert_eq!(summary.tool_counts["read_file"], 1);
    assert_eq!(summary.error_categories["tool_error"], 1);
    assert_eq!(summary.output_bytes, 14);
    assert_eq!(summary.latency.total_ms, 70);
    assert_eq!(summary.token_usage.input_tokens, 100);
    assert_eq!(summary.token_usage.output_tokens, 20);
    assert_eq!(summary.token_usage.cached_input_tokens, 40);
    assert_eq!(summary.token_usage.reasoning_tokens, 7);
    assert!(!serialized.contains("private arguments"));
    assert!(!serialized.contains("private output"));
}

#[test]
fn parses_versioned_vtcode_event_envelopes() {
    let input = r#"{"schema_version":"0.11.0","event":{"type":"turn.started"}}
{"schema_version":"0.11.0","event":{"type":"item.completed","item":{"id":"1","type":"tool_invocation","tool_name":"read_file","status":"completed"}}}
{"schema_version":"0.11.0","event":{"type":"turn.completed","usage":{"input_tokens":8,"output_tokens":2}}}
"#;

    let summary = analyze_jsonl(input).expect("versioned trace should parse");

    assert_eq!(summary.turns, 1);
    assert_eq!(summary.steps, 1);
    assert_eq!(summary.tool_counts["read_file"], 1);
    assert_eq!(summary.token_usage.input_tokens, 8);
    assert_eq!(summary.token_usage.output_tokens, 2);
    assert_eq!(summary.unrecognized_lines, 0);
}

#[test]
fn terminal_usage_takes_precedence_over_intermediate_and_thread_usage() {
    let input = r#"{"type":"assistant/message","data":{"usage":{"inputTokens":100,"outputTokens":20}}}
{"type":"turn/end","data":{"usage":{"inputTokens":3,"outputTokens":2}}}
{"type":"thread.completed","num_turns":1,"usage":{"input_tokens":10,"output_tokens":8}}
"#;

    let summary = analyze_jsonl(input).expect("usage trace should parse");

    assert_eq!(summary.token_usage.input_tokens, 3);
    assert_eq!(summary.token_usage.output_tokens, 2);
}

#[test]
fn parses_nested_provider_token_details() {
    let input = r#"{"usage":{"prompt_tokens":100,"completion_tokens":20,"prompt_cache_hit_tokens":40,"input_tokens_details":{"cached_tokens":5},"output_tokens_details":{"reasoning_tokens":7}}}
"#;

    let summary = analyze_jsonl(input).expect("provider usage should parse");

    assert_eq!(summary.token_usage.input_tokens, 100);
    assert_eq!(summary.token_usage.output_tokens, 20);
    assert_eq!(summary.token_usage.cached_input_tokens, 40);
    assert_eq!(summary.token_usage.reasoning_tokens, 7);
}

#[test]
fn rejects_oversized_records_without_blocking_following_lines() {
    let input =
        format!("{{\"payload\":\"{}\"}}\n{{\"step\":1,\"tool\":\"read_file\"}}\n", "x".repeat(MAX_TRACE_LINE_BYTES));

    let summary = analyze_jsonl(&input).expect("oversized trace should parse");

    assert_eq!(summary.malformed_lines, 1);
    assert_eq!(summary.steps, 1);
    assert_eq!(summary.tool_calls, 1);
}

#[test]
fn failed_invocations_count_as_attempts_not_successes() {
    let trace = r#"{"type":"item.completed","item":{"id":"1","type":"tool_invocation","tool_name":"load_skill","status":"failed","outcome":"error"}}
{"type":"item.completed","item":{"id":"2","type":"tool_invocation","tool_name":"load_skill","status":"completed"}}
{"type":"item.completed","item":{"id":"3","type":"command_execution","status":"failed"}}
"#;
    let summary = analyze_jsonl(trace).expect("trace should parse");
    assert_eq!(summary.tool_counts["load_skill"], 2);
    assert_eq!(summary.successful_tool_counts["load_skill"], 1);
    assert_eq!(summary.tool_counts["command_execution"], 1);
    assert!(!summary.successful_tool_counts.contains_key("command_execution"));
}

#[test]
fn failure_shapes_do_not_count_as_successful() {
    // Synthetic record carrying its own error field.
    let synthetic = analyze_jsonl("{\"tool\":\"load_skill\",\"error\":\"timeout\"}\n").expect("parse");
    assert_eq!(synthetic.tool_counts["load_skill"], 1);
    assert!(!synthetic.successful_tool_counts.contains_key("load_skill"));

    // status says completed, outcome says error.
    let conflict = analyze_jsonl(
        "{\"type\":\"item.completed\",\"item\":{\"id\":\"1\",\"type\":\"tool_invocation\",\"tool_name\":\"load_skill\",\"status\":\"completed\",\"outcome\":\"error\"}}\n",
    )
    .expect("parse");
    assert!(!conflict.successful_tool_counts.contains_key("load_skill"));

    // Non-terminal command status, and completed with a nonzero exit code.
    let commands = analyze_jsonl(
        "{\"type\":\"item.completed\",\"item\":{\"id\":\"1\",\"type\":\"command_execution\",\"status\":\"in_progress\"}}\n\
         {\"type\":\"item.completed\",\"item\":{\"id\":\"2\",\"type\":\"command_execution\",\"status\":\"completed\",\"exit_code\":1}}\n\
         {\"type\":\"item.completed\",\"item\":{\"id\":\"3\",\"type\":\"command_execution\",\"status\":\"completed\",\"exit_code\":0}}\n",
    )
    .expect("parse");
    assert_eq!(commands.tool_counts["command_execution"], 3);
    assert_eq!(commands.successful_tool_counts["command_execution"], 1);
}

#[test]
fn paired_output_failure_retracts_invocation_success() {
    let failed_output = analyze_jsonl(
        "{\"type\":\"item.completed\",\"item\":{\"id\":\"call-1\",\"type\":\"tool_invocation\",\"tool_name\":\"bash\",\"status\":\"completed\"}}\n\
         {\"type\":\"item.completed\",\"item\":{\"id\":\"out-1\",\"type\":\"tool_output\",\"call_id\":\"call-1\",\"status\":\"completed\",\"exit_code\":1}}\n",
    )
    .expect("parse");
    assert_eq!(failed_output.tool_counts["bash"], 1);
    assert!(!failed_output.successful_tool_counts.contains_key("bash"), "failed output must retract success");

    let ok_output = analyze_jsonl(
        "{\"type\":\"item.completed\",\"item\":{\"id\":\"call-1\",\"type\":\"tool_invocation\",\"tool_name\":\"bash\",\"status\":\"completed\"}}\n\
         {\"type\":\"item.completed\",\"item\":{\"id\":\"out-1\",\"type\":\"tool_output\",\"call_id\":\"call-1\",\"status\":\"completed\",\"exit_code\":0}}\n",
    )
    .expect("parse");
    assert_eq!(ok_output.successful_tool_counts["bash"], 1);

    // Outcome-only failure and float exit codes retract too.
    for output in [
        "{\"type\":\"tool_output\",\"call_id\":\"call-1\",\"status\":\"completed\",\"outcome\":\"failed\"}",
        "{\"type\":\"tool_output\",\"call_id\":\"call-1\",\"status\":\"completed\",\"exit_code\":1.0}",
    ] {
        let trace = format!(
            "{{\"type\":\"item.completed\",\"item\":{{\"id\":\"call-1\",\"type\":\"tool_invocation\",\"tool_name\":\"bash\",\"status\":\"completed\"}}}}\n{{\"type\":\"item.completed\",\"item\":{output}}}\n"
        );
        let summary = analyze_jsonl(&trace).expect("parse");
        assert!(!summary.successful_tool_counts.contains_key("bash"), "output {output} must retract");
    }
}

#[test]
fn namespaced_mcp_tools_bucket_as_mcp_tool_call() {
    let summary = analyze_jsonl(
        "{\"type\":\"item.completed\",\"item\":{\"id\":\"1\",\"type\":\"tool_invocation\",\"tool_name\":\"mcp::time::get_current_time\",\"status\":\"completed\"}}\n",
    )
    .expect("parse");
    assert_eq!(summary.tool_counts["mcp_tool_call"], 1);
    assert_eq!(summary.successful_tool_counts["mcp_tool_call"], 1);
    assert!(!summary.tool_counts.contains_key(OTHER_TOOL_LABEL));

    // Legacy single-underscore spelling the runtime still dispatches.
    let legacy = analyze_jsonl(
        "{\"type\":\"item.completed\",\"item\":{\"id\":\"2\",\"type\":\"tool_invocation\",\"tool_name\":\"mcp_time_get_current_time\",\"status\":\"completed\"}}\n",
    )
    .expect("parse");
    assert_eq!(legacy.tool_counts["mcp_tool_call"], 1);
}

#[test]
fn string_typed_usage_is_not_usage_evidence() {
    let summary = analyze_jsonl(
        "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":\"999999\",\"output_tokens\":\"5\"}}\n",
    )
    .expect("parse");
    assert!(!summary.saw_usage);
    assert_eq!(summary.token_usage.input_tokens, 0);
}

#[test]
fn saw_usage_distinguishes_unreported_from_zero() {
    let without_usage = analyze_jsonl("{\"type\":\"turn.started\"}\n").expect("trace should parse");
    assert!(!without_usage.saw_usage);
    let empty = analyze_jsonl("").expect("empty trace should parse");
    assert!(!empty.saw_usage);
    assert_eq!(empty.turns, 0);
    assert_eq!(empty.tool_calls, 0);
    let with_usage =
        analyze_jsonl("{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":8,\"output_tokens\":5}}\n")
            .expect("trace should parse");
    assert!(with_usage.saw_usage);
}
