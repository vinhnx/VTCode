use super::{LLMError, LLMErrorMetadata, PersistentDeadline, ToolCall, Usage};
use serde_json::json;

#[test]
fn parsed_arguments_accepts_trailing_characters() {
    let call = ToolCall::function(
        "call_read".to_string(),
        "exec_command".to_string(),
        r#"{"path":"src/main.rs"} trailing text"#.to_string(),
    );

    let parsed = call.parsed_arguments().expect("arguments with trailing text should recover");
    assert_eq!(parsed, json!({"path":"src/main.rs"}));
}

#[test]
fn parsed_arguments_accepts_code_fenced_json() {
    let call = ToolCall::function(
        "call_read".to_string(),
        "exec_command".to_string(),
        "```json\n{\"path\":\"src/lib.rs\",\"limit\":25}\n```".to_string(),
    );

    let parsed = call.parsed_arguments().expect("code-fenced arguments should recover");
    assert_eq!(parsed, json!({"path":"src/lib.rs","limit":25}));
}

#[test]
fn parsed_arguments_recovers_truncated_json_missing_closing_brace() {
    let call = ToolCall::function(
        "call_search".to_string(),
        "code_search".to_string(),
        r#"{"query":"context","path":".","file_types":["rust"],"result_types":["definition"],"max_results":20"#
            .to_string(),
    );

    let parsed = call
        .parsed_arguments()
        .expect("truncated JSON missing closing brace should recover");
    assert_eq!(
        parsed,
        json!({
            "query": "context",
            "path": ".",
            "file_types": ["rust"],
            "result_types": ["definition"],
            "max_results": 20
        })
    );
}

#[test]
fn parsed_arguments_rejects_incomplete_json() {
    let call = ToolCall::function(
        "call_read".to_string(),
        "exec_command".to_string(),
        r#"{"path":"src/main.rs","limit""#.to_string(),
    );

    assert!(call.parsed_arguments().is_err());
}

/// An output limit can stop a call in the middle of a value. Running it would
/// save half a file or act on a shortened path.
#[test]
fn parsed_arguments_rejects_a_value_that_was_cut_off() {
    for arguments in [
        r#"{"path":"src/main.rs","content":"fn main() {\n    let a = "#,
        r#"{"command":"rm -rf build"#,
        r#"{"command":"echo \"#,
        r#"{"paths":["a.rs","b"#,
    ] {
        let call = ToolCall::function("call".to_string(), "write_file".to_string(), arguments.to_string());
        let error = call.execution_arguments().expect_err(arguments);
        assert!(error.to_string().contains("cut off"), "{arguments}: {error}");
    }
}

/// Markup may stand where a closing quote belongs, but not inside an escape:
/// the value before it is then incomplete.
#[test]
fn parsed_arguments_rejects_markup_after_an_unfinished_escape() {
    for (arguments, accepted) in [
        (r#"{"path":"a.txt","content":"abc\</parameter>"#, false),
        (r#"{"path":"a.txt","content":"abc\\</parameter>"#, true),
        (r#"{"path":"a.txt","content":"abc</parameter>"#, true),
    ] {
        let call = ToolCall::function("call".to_string(), "write_file".to_string(), arguments.to_string());
        assert_eq!(call.execution_arguments().is_ok(), accepted, "{arguments}");
    }
}

/// A file may contain the text of a marker. The value ends at a marker only when
/// nothing but closing markup follows it.
#[test]
fn parsed_arguments_rejects_a_cut_off_value_that_contains_markup() {
    for arguments in [
        r#"{"path":"doc.md","content":"Close with </parameter> and then"#,
        r#"{"path":"doc.md","content":"Close with </parameter> and then</parameter>"#,
        r#"{"path":"doc.md","content":"</parameter>\n</invoke>\n"#,
        r#"{"path":"doc.md","content":"Start with <tool_call> and"#,
        r#"{"path":"run.sh","content":"cat <</dev/null; echo"#,
        r#"{"path":"run.sh","content":"cat <</"#,
        // The second value would be lost without a word.
        r#"{"path":"doc.md</parameter><parameter name="content">text</parameter>"#,
    ] {
        let call = ToolCall::function("call".to_string(), "write_file".to_string(), arguments.to_string());
        assert!(call.execution_arguments().is_err(), "{arguments}");
    }
}

#[test]
fn parsed_arguments_accepts_only_closing_markup_after_a_value() {
    for tail in [
        "</parameter>",
        "</parameter>\n</invoke>\n</minimax:tool_call>",
        "</parameter>\n<</invoke>",
        "</parameter>\n</inv",
        "</tool_call>",
        "</parameter>\n\"}",
    ] {
        let arguments = format!(r#"{{"path":"a.txt{tail}"#);
        let call = ToolCall::function("call".to_string(), "read_file".to_string(), arguments.clone());
        assert_eq!(call.execution_arguments().expect(&arguments), json!({"path": "a.txt"}), "{arguments}");
    }
}

#[test]
fn llm_error_debug_and_json_redact_provider_secrets() {
    let secret = concat!("sk-", "test1234567890abcdefghij");
    let error = LLMError::Provider {
        message: format!("response body api_key={secret} bearer Bearer abcdefghijklmnop"),
        metadata: Some(LLMErrorMetadata::new(
            "OpenAI",
            Some(401),
            Some("invalid_api_key".to_owned()),
            Some("req-123".to_owned()),
            None,
            None,
            Some(format!("{}={}", "AWS_SECRET_ACCESS_KEY", "cloud-secret-value")),
        )),
    };

    let debug = format!("{error:?}");
    let json = serde_json::to_string(&error).expect("LLM errors should serialize");

    assert!(!debug.contains(secret));
    assert!(!debug.contains("cloud-secret-value"));
    assert!(!json.contains(secret));
    assert!(!json.contains("cloud-secret-value"));
    assert!(json.contains("req-123"));
    assert!(json.contains("401"));
}

#[test]
fn parsed_arguments_closes_nested_truncation_innermost_first() {
    // Truncated inside an array that sits inside an object: the array must
    // close before the object, or the repair is not valid JSON.
    let call = ToolCall::function(
        "call_search".to_string(),
        "code_search".to_string(),
        r#"{"query":"ctx","file_types":["rust","toml""#.to_string(),
    );

    let parsed = call.parsed_arguments().expect("nested truncation should recover");
    assert_eq!(parsed, json!({"query":"ctx","file_types":["rust","toml"]}));

    let deeper =
        ToolCall::function("call_edit".to_string(), "code_search".to_string(), r#"[{"a":{"b":[1,2"#.to_string());
    assert_eq!(
        deeper.parsed_arguments().expect("three-level truncation should recover"),
        json!([{"a":{"b":[1,2]}}])
    );
}

#[test]
fn parsed_arguments_recovers_truncated_minimax_markup() {
    let call = ToolCall::function(
        "call_search".to_string(),
        "code_search".to_string(),
        "{\"query\":\"persistent_memory\",\"file_types\":[\"rust\"],\"result_types\":[\"text\"],\"max_results\":20,\"path\":\"crates/codegen/vtcode-core/src</parameter>\n<</invoke>\n</minimax:tool_call>".to_string(),
    );

    let parsed = call.parsed_arguments().expect("minimax markup spillover should recover");
    assert_eq!(
        parsed,
        json!({
            "query": "persistent_memory",
            "path": "crates/codegen/vtcode-core/src",
            "file_types": ["rust"],
            "result_types": ["text"],
            "max_results": 20
        })
    );
}

#[test]
fn function_call_serializes_optional_namespace() {
    let call = ToolCall::function_with_namespace(
        "call_read".to_string(),
        Some("workspace".to_string()),
        "exec_command".to_string(),
        r#"{"path":"src/main.rs"}"#.to_string(),
    );

    let json = serde_json::to_value(&call).expect("tool call should serialize");
    assert_eq!(json["function"]["namespace"], "workspace");
    assert_eq!(json["function"]["name"], "exec_command");
}

#[test]
fn custom_tool_call_exposes_raw_execution_arguments() {
    let patch = "*** Begin Patch\n*** End Patch\n".to_string();
    let call = ToolCall::custom("call_patch".to_string(), "apply_patch".to_string(), patch.clone());

    assert!(call.is_custom());
    assert_eq!(call.tool_name(), Some("apply_patch"));
    assert_eq!(call.raw_input(), Some(patch.as_str()));
    assert_eq!(call.execution_arguments().expect("custom arguments"), json!(patch));
    assert!(call.parsed_arguments().is_err(), "custom tool payload should stay freeform rather than JSON");
}

#[test]
fn metadata_accessor_covers_every_variant() {
    // Every `LLMError` variant exposes its metadata through one accessor so
    // callers never re-spell the five-variant match.
    let meta = LLMErrorMetadata::new(
        "OpenAI",
        Some(429),
        Some("rate_limit_error".to_string()),
        None,
        None,
        Some("3".to_string()),
        Some("too many requests".to_string()),
    );

    assert!(
        LLMError::Authentication {
            message: "a".to_string(),
            metadata: Some(meta.clone())
        }
        .metadata()
        .is_some()
    );
    assert!(LLMError::RateLimit { metadata: Some(meta.clone()) }.metadata().is_some());
    assert!(
        LLMError::InvalidRequest {
            message: "b".to_string(),
            metadata: Some(meta.clone())
        }
        .metadata()
        .is_some()
    );
    assert!(
        LLMError::Network {
            message: "c".to_string(),
            metadata: Some(meta.clone())
        }
        .metadata()
        .is_some()
    );
    assert!(
        LLMError::Provider { message: "d".to_string(), metadata: Some(meta) }
            .metadata()
            .is_some()
    );

    // Absent metadata returns `None` rather than panicking.
    assert!(LLMError::RateLimit { metadata: None }.metadata().is_none());
    assert!(
        LLMError::Network { message: "no meta".to_string(), metadata: None }
            .metadata()
            .is_none()
    );
}

#[test]
fn function_call_parsed_arguments_match_the_execution_parse() {
    // History stores raw model text; readers that re-parse a stored
    // `FunctionCall` must recover the same arguments execution used.
    for raw in [
        r#"{"path":"src/main.rs"}"#,
        "```json\n{\"path\":\"src/main.rs\"}\n```",
        r#"{"path":"src/main.rs"} trailing"#,
        r#"{"path":"src/main.rs""#,
    ] {
        let call = ToolCall::function("call_1".to_string(), "read_file".to_string(), raw.to_string());
        let function = call.function.as_ref().expect("function call");
        let parsed = function.parsed_arguments().expect(raw);
        assert_eq!(parsed, json!({"path": "src/main.rs"}), "{raw}");
        assert_eq!(call.parsed_arguments().expect(raw), parsed, "{raw}");
    }
    let unparseable = ToolCall::function("call_2".to_string(), "read_file".to_string(), "not json".to_string());
    assert!(
        unparseable
            .function
            .as_ref()
            .expect("function call")
            .parsed_arguments()
            .is_err()
    );
}

#[test]
fn cache_helpers_fall_back_to_cached_prompt_tokens() {
    let usage = Usage {
        prompt_tokens: 1_000,
        completion_tokens: 200,
        total_tokens: 1_200,
        cached_prompt_tokens: Some(600),
        cache_creation_tokens: Some(150),
        cache_read_tokens: None,
        iterations: None,
    };

    assert_eq!(usage.cache_read_tokens_or_fallback(), 600);
    assert_eq!(usage.cache_creation_tokens_or_zero(), 150);
    assert_eq!(usage.total_cache_tokens(), 750);
    assert_eq!(usage.is_cache_hit(), Some(true));
    assert_eq!(usage.is_cache_miss(), Some(false));
    assert_eq!(usage.cache_savings_ratio(), Some(0.6));
    assert_eq!(usage.cache_hit_rate(), Some(80.0));
}

#[test]
fn cache_helpers_preserve_unknown_without_metrics() {
    let usage = Usage {
        prompt_tokens: 1_000,
        completion_tokens: 200,
        total_tokens: 1_200,
        cached_prompt_tokens: None,
        cache_creation_tokens: None,
        cache_read_tokens: None,
        iterations: None,
    };

    assert_eq!(usage.total_cache_tokens(), 0);
    assert_eq!(usage.is_cache_hit(), None);
    assert_eq!(usage.is_cache_miss(), None);
    assert_eq!(usage.cache_savings_ratio(), None);
    assert_eq!(usage.cache_hit_rate(), None);
}

#[test]
fn has_any_cache_metrics_distinguishes_reported_zero_from_absent() {
    // Presence is the signal cache-health monitoring needs: Some(0) is a
    // measurable miss, None is a provider that does not report metrics.
    for reported in [
        Usage { cache_read_tokens: Some(0), ..Default::default() },
        Usage {
            cached_prompt_tokens: Some(0),
            ..Default::default()
        },
        Usage {
            cache_creation_tokens: Some(0),
            ..Default::default()
        },
        Usage { cache_read_tokens: Some(9), ..Default::default() },
    ] {
        assert!(reported.has_any_cache_metrics(), "{reported:?}");
    }
    assert!(!Usage::default().has_any_cache_metrics());
}

#[test]
fn billable_totals_aggregate_recognized_iterations() {
    let usage = Usage {
        prompt_tokens: 10,
        completion_tokens: 1,
        total_tokens: 11,
        cached_prompt_tokens: None,
        cache_creation_tokens: Some(2),
        cache_read_tokens: Some(3),
        iterations: Some(vec![
            json!({
                "type": "compaction",
                "input_tokens": 50,
                "output_tokens": 5,
                "cache_creation_input_tokens": 4,
                "cache_read_input_tokens": 6,
            }),
            json!({
                "type": "message",
                "input_tokens": 10,
                "output_tokens": 2,
                "cache_creation_input_tokens": 1,
                "cache_read_input_tokens": 2,
            }),
        ]),
    };

    assert_eq!(
        usage.billable_totals(),
        super::UsageTotals {
            prompt_tokens: 60,
            completion_tokens: 7,
            total_tokens: 67,
            cache_read_tokens: 8,
            cache_creation_tokens: 5,
        }
    );
}

#[test]
fn billable_totals_fall_back_to_top_level_without_known_iterations() {
    let usage = Usage {
        prompt_tokens: 10,
        completion_tokens: 1,
        total_tokens: 11,
        cached_prompt_tokens: Some(4),
        cache_creation_tokens: Some(2),
        cache_read_tokens: None,
        iterations: Some(vec![json!({"type": "future_iteration"})]),
    };

    assert_eq!(
        usage.billable_totals(),
        super::UsageTotals {
            prompt_tokens: 10,
            completion_tokens: 1,
            total_tokens: 11,
            cache_read_tokens: 4,
            cache_creation_tokens: 2,
        }
    );
}

#[test]
fn reported_output_tokens_distinguishes_reported_from_absent() {
    assert_eq!(Usage::default().reported_output_tokens(), None);
    assert_eq!(Usage { completion_tokens: 5, ..Usage::default() }.reported_output_tokens(), Some(5));
    // Explicit zero in an iteration payload is a reported zero.
    let explicit_zero = Usage {
        iterations: Some(vec![json!({"type": "message", "input_tokens": 3, "output_tokens": 0})]),
        ..Usage::default()
    };
    assert_eq!(explicit_zero.reported_output_tokens(), Some(0));
    // Iterations without output keys fall back to the top-level count.
    let silent_iterations = Usage {
        completion_tokens: 7,
        iterations: Some(vec![json!({"type": "message", "input_tokens": 3})]),
        ..Usage::default()
    };
    assert_eq!(silent_iterations.reported_output_tokens(), Some(7));
    // Iteration-summed output wins over the top-level field.
    let summed = Usage {
        completion_tokens: 1,
        iterations: Some(vec![
            json!({"type": "message", "input_tokens": 3, "output_tokens": 5}),
            json!({"type": "message", "input_tokens": 2, "output_tokens": 2}),
        ]),
        ..Usage::default()
    };
    assert_eq!(summed.reported_output_tokens(), Some(7));
    // Unrecognized iteration types and null counts establish no presence,
    // matching billable_totals recognition.
    let future_type = Usage {
        iterations: Some(vec![json!({"type": "future_iteration", "output_tokens": 5})]),
        ..Usage::default()
    };
    assert_eq!(future_type.reported_output_tokens(), None);
    let null_output = Usage {
        iterations: Some(vec![json!({"type": "message", "input_tokens": 3, "output_tokens": null})]),
        ..Usage::default()
    };
    assert_eq!(null_output.reported_output_tokens(), None);
    let untyped = Usage {
        iterations: Some(vec![json!({"output_tokens": 0})]),
        ..Usage::default()
    };
    assert_eq!(untyped.reported_output_tokens(), None);
}

#[test]
fn persistent_deadline_extracts_last_timing_item() {
    let items = vec![
        json!({"type": "reasoning_deadline", "id": "rd_1", "deadline": "2026-12-08T14:00:00Z", "reason": "activated"}),
        json!({"type": "current_time_reminder", "current_time": "2026-12-07T14:00:00Z"}),
        json!({"type": "reasoning_deadline", "id": "rd_2", "deadline": "2026-12-09T15:30:00Z", "reason": "updated"}),
        json!({"type": "reasoning_deadline", "deadline": "not-a-date", "reason": "activated"}),
    ];
    let deadline = PersistentDeadline::from_output_items(&items).expect("deadline");
    // 2026-12-09T15:30:00Z unix secs, independently derived.
    assert_eq!(deadline.cutoff_unix_secs, 1_796_830_200);
    assert_eq!(deadline.reason, "updated");
    // 2026-12-07T14:00:00Z is 49.5h earlier: 2d1h left.
    assert_eq!(deadline.remaining_secs(1_796_652_000), 178_200);
    assert_eq!(deadline.remaining_label(1_796_652_000), "2d1h left");
    assert_eq!(deadline.remaining_label(deadline.cutoff_unix_secs), "deadline passed");
    assert_eq!(deadline.remaining_label(deadline.cutoff_unix_secs - 60), "1m left");
    assert_eq!(deadline.remaining_label(deadline.cutoff_unix_secs - 30), "under a minute left");
}

#[test]
fn persistent_deadline_round_trips_through_reasoning_details() {
    let details = vec![
        "{\"type\":\"message\"}".to_string(),
        "not json".to_string(),
        "{\"type\":\"reasoning_deadline\",\"deadline\":\"2026-12-08T14:00:00Z\",\"reason\":\"turn_start\"}".to_string(),
    ];
    let deadline = PersistentDeadline::from_reasoning_details(&details).expect("deadline");
    assert_eq!(deadline.cutoff_unix_secs, 1_796_738_400);
    assert_eq!(deadline.reason, "turn_start");
    assert!(PersistentDeadline::from_reasoning_details(&[]).is_none());
}
