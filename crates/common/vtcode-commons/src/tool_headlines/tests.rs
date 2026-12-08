use super::*;
use serde_json::json;
use std::path::Path;

#[test]
fn lookup_trims_and_rejects_blanks() {
    let args = json!({ "path": "  src/main.rs  ", "blank": "   ", "num": 7 });
    assert_eq!(lookup_string(&args, "path").as_deref(), Some("src/main.rs"));
    assert_eq!(lookup_string(&args, "blank"), None);
    assert_eq!(lookup_string(&args, "num"), None);
    assert_eq!(lookup_string(&args, "missing"), None);
    // Multi-key form scans in order and skips blanks for the first usable value.
    let args = json!({ "a": "  ", "b": " second " });
    assert_eq!(lookup_first_string(&args, &["a", "b"]).as_deref(), Some("second"));
    assert_eq!(lookup_first_string(&args, &["a", "missing"]), None);
}

#[test]
fn relativize_matches_workspace_membership() {
    let root = Path::new("/ws");
    assert_eq!(relativize_to_workspace("/ws/src/main.rs", Some(root)), "src/main.rs");
    // Asymmetric: outside the root, the root itself, and relative inputs survive verbatim.
    assert_eq!(relativize_to_workspace("/elsewhere/a.rs", Some(root)), "/elsewhere/a.rs");
    assert_eq!(relativize_to_workspace("/ws", Some(root)), "/ws");
    assert_eq!(relativize_to_workspace("src/main.rs", Some(root)), "src/main.rs");
    assert_eq!(relativize_to_workspace("/ws/src/main.rs", None), "/ws/src/main.rs");
}

#[test]
fn humanize_key_capitalizes_first_letter_only() {
    assert_eq!(humanize_key("timeout_secs"), "Timeout secs");
    assert_eq!(humanize_key("url"), "Url");
    assert_eq!(humanize_key(""), "");
}

#[test]
fn humanize_tool_name_splits_word_boundaries() {
    for (raw, pretty) in [
        ("diagram_render", "Diagram Render"),
        ("DiagramCommand", "Diagram Command"),
        ("diagramRender", "Diagram Render"),
        ("read_file", "Read File"),
        ("mcp__server__diagram_render", "Diagram Render"),
        ("mcp::server::read_file", "Read File"),
    ] {
        assert_eq!(humanize_tool_name(raw), pretty, "{raw} prettifies");
    }
    // Asymmetric: acronyms and versions keep casing, wordless names echo.
    assert_eq!(humanize_tool_name("MCPTool"), "MCPTool");
    assert_eq!(humanize_tool_name("task_tracker_v2"), "Task Tracker V2");
    assert_eq!(humanize_tool_name("___"), "___");
    assert_eq!(humanize_tool_name(""), "");
}

#[test]
fn strip_mcp_prefix_is_total() {
    assert_eq!(strip_mcp_prefix("mcp__server__tool"), "tool");
    assert_eq!(strip_mcp_prefix("mcp::provider::tool"), "tool");
    assert_eq!(strip_mcp_prefix("mcp_fetch"), "fetch");
    assert_eq!(strip_mcp_prefix("fetch"), "fetch");
}

#[test]
fn mcp_tool_display_name_handles_all_spellings() {
    assert_eq!(mcp_tool_display_name("mcp__server__tool"), Some("tool"));
    assert_eq!(mcp_tool_display_name("mcp__tool"), Some("tool"));
    assert_eq!(mcp_tool_display_name("mcp::provider::tool"), Some("tool"));
    assert_eq!(mcp_tool_display_name("mcp_fetch"), Some("fetch"));
    assert_eq!(mcp_tool_display_name("fetch"), None);
}

#[test]
fn summarize_list_shows_two_plus_overflow() {
    assert_eq!(summarize_list(&[]), "");
    assert_eq!(summarize_list(&["a".to_string()]), "a");
    assert_eq!(summarize_list(&["a".to_string(), "b".to_string()]), "a, b");
    assert_eq!(summarize_list(&["a".to_string(), "b".to_string(), "c".to_string()]), "a, b +1 more");
}

#[test]
fn verbose_keys_match_command_and_content_keys() {
    for key in [
        "command",
        "cmd",
        "raw_command",
        "bash_command",
        "old_str",
        "new_str",
        "content",
        "new_content",
        "text",
        "patch",
        "code",
    ] {
        assert!(is_verbose_key(key), "{key} is verbose");
    }
    assert!(!is_verbose_key("path"));
    assert!(!is_verbose_key("pattern"));
}

#[test]
fn is_noise_param_matches_expected_keys() {
    assert!(is_noise_param("timeout_secs"));
    assert!(is_noise_param("max_bytes"));
    assert!(is_noise_param("debug_query"));
    assert!(is_noise_param("strictness"));
    assert!(is_noise_param("case_sensitive"));
    assert!(is_noise_param("context_lines"));
    assert!(is_noise_param("shell"));
    assert!(is_noise_param("sandbox_permissions"));
    assert!(is_noise_param("action")); // Redundant with summary headline
    // Output caps are plumbing like the size limits above.
    assert!(is_noise_param("max_output_tokens"));
    assert!(is_noise_param("max_tokens"));
    // Session plumbing is folded by `exec_session_param_detail` instead.
    assert!(!is_noise_param("session_id"));
    assert!(!is_noise_param("chars"));
    assert!(!is_noise_param("wait_timeout_seconds"));
    // Read file params should pass through (not noise)
    assert!(!is_noise_param("offset"));
    assert!(!is_noise_param("limit"));
    assert!(!is_noise_param("head_lines"));
    assert!(!is_noise_param("tail_lines"));
    assert!(!is_noise_param("start_line"));
    assert!(!is_noise_param("end_line"));
    // Meaningful params should pass through
    assert!(!is_noise_param("pattern"));
    assert!(!is_noise_param("path"));
    assert!(!is_noise_param("mode"));
    // A query string is content in every consumer (search tools, skill
    // search, MCP capability search), never plumbing.
    assert!(!is_noise_param("query"));
}

#[test]
fn collect_param_details_skips_noise_params() {
    let args = json!({
        "action": "grep",
        "pattern": "agent loop",
        "strictness": "relaxed",
        "debug_query": "pattern",
        "detail_level": "full",
        "max_results": 20,
        "context_lines": 2,
        "scope": "repo",
        "max_bytes": 6000,
        "timeout_secs": 120
    });
    let details = collect_param_details("grep", &args, &["pattern"], None);
    // Only detail_level, max_results, and scope should remain;
    // pattern is skipped (headline-consumed), noise params (including action) are skipped.
    for detail in &details {
        assert!(
            !detail.contains("Timeout")
                && !detail.contains("Max bytes")
                && !detail.contains("Debug query")
                && !detail.contains("Strictness")
                && !detail.contains("Context lines")
                && !detail.contains("Action"),
            "Noise param leaked through: {detail}"
        );
    }
}

#[test]
fn collect_param_details_skips_zero_numbers() {
    let args = json!({
        "action": "read",
        "path": "src/main.rs",
        "start_line": 1,
        "end_line": 200,
        "offset": 0,
        "limit": 0
    });
    let details = collect_param_details("read_file", &args, &["path"], None);
    for detail in &details {
        assert!(
            !detail.contains("Offset") && !detail.contains("Limit"),
            "Zero-valued param leaked through: {detail}"
        );
    }
    assert!(details.iter().any(|d| d.contains("Start line: 1")));
    assert!(details.iter().any(|d| d.contains("End line: 200")));
}

#[test]
fn collect_param_details_empty_skipped_shows_all_displayable() {
    let args = json!({ "path": "src/main.rs", "pattern": "TODO" });
    let details = collect_param_details("grep_file", &args, &[], None);
    assert!(details.iter().any(|d| d.contains("Path: src/main.rs")), "{details:?}");
    assert!(details.iter().any(|d| d.contains("Pattern: TODO")), "{details:?}");
}

#[test]
fn collect_param_details_shows_unconsumed_search_aliases() {
    // When the headline phrases a sibling alias, the query value still shows
    // instead of vanishing as noise: no alias value may be invisible in both
    // the title and the details.
    let details = collect_param_details("grep", &json!({"pattern": "B", "query": "A"}), &["pattern"], None);
    assert!(details.iter().any(|detail| detail == "Query: A"), "{details:?}");
    // Asymmetric: a headline-consumed query still hides (no title echo).
    let details = collect_param_details("code_search", &json!({"query": "A"}), &["query"], None);
    assert!(details.is_empty(), "{details:?}");
}

#[test]
fn collect_param_details_exempts_text_only_for_search_queries() {
    // `text` is an accepted query alias for code_search: unconsumed, it shows.
    let details = collect_param_details("code_search", &json!({"pattern": "B", "text": "T"}), &["pattern"], None);
    assert_eq!(details, vec!["Text: T".to_string()]);
    // MCP-qualified search tools exempt identically.
    let details =
        collect_param_details("mcp__x__code_search", &json!({"pattern": "B", "text": "T"}), &["pattern"], None);
    assert_eq!(details, vec!["Text: T".to_string()]);
    // Asymmetric: edit bodies stay hidden, and consumed text stays hidden.
    let details = collect_param_details("edit_file", &json!({"path": "f", "text": "body"}), &["path"], None);
    assert!(details.iter().all(|detail| !detail.contains("Text")), "{details:?}");
    let details = collect_param_details("code_search", &json!({"text": "T"}), &["text"], None);
    assert!(details.is_empty(), "{details:?}");
}

#[test]
fn exec_session_param_detail_keeps_session_and_wait_only() {
    let args = json!({
        "session_id": "run-2d5752f2",
        "chars": "y\n",
        "yield_time_ms": 1000,
        "wait_timeout_seconds": 600,
        "max_output_tokens": 4000,
        "max_tokens": 4000
    });
    // Token caps, the yield window, and the raw stdin payload must not each
    // become their own tree row.
    assert_eq!(exec_session_param_detail(&args).as_deref(), Some("Session run-2d5752f2 · wait up to 600s"));
}

#[test]
fn exec_session_param_detail_accepts_timeout_alias() {
    let args = json!({ "session_id": "run-abc", "timeout_seconds": 30 });
    assert_eq!(exec_session_param_detail(&args).as_deref(), Some("Session run-abc · wait up to 30s"));
}

#[test]
fn exec_session_param_detail_skips_zero_and_missing_wait() {
    let args = json!({ "session_id": "run-abc", "wait_timeout_seconds": 0 });
    assert_eq!(exec_session_param_detail(&args).as_deref(), Some("Session run-abc"));
}

#[test]
fn exec_session_param_detail_none_without_session_or_wait() {
    assert!(exec_session_param_detail(&json!({ "chars": "y\n", "max_output_tokens": 4000 })).is_none());
    assert!(exec_session_param_detail(&json!({ "path": "AGENTS.md" })).is_none());
}

#[test]
fn describe_computer_use_phrases_task_gist_with_fallback() {
    assert_eq!(
        describe_computer_use(&json!({ "task": "take a screenshot" })),
        ("Computer use: take a screenshot".to_string(), &["task"][..])
    );
    assert_eq!(describe_computer_use(&json!({ "other": 1 })), ("Use computer".to_string(), &[][..]));
    assert_eq!(
        verb_callout_headline("computer_use", &json!({ "task": "open settings" }), None),
        "Computer use: open settings"
    );
}

#[test]
fn describe_computer_use_phrases_approval_batch_without_task() {
    // Approval-shaped payloads (no task key) stay specific: count plus the
    // summarized kinds. Each arm reports exactly the keys it consumed so
    // detail lines never echo the title.
    assert_eq!(
        describe_computer_use(&json!({ "action_count": 3, "action_kinds": ["click", "type", "screenshot"] })),
        ("Computer use: 3 actions (click, type +1 more)".to_string(), &["action_count", "action_kinds"][..])
    );
    assert_eq!(
        describe_computer_use(&json!({ "action_count": 1, "action_kinds": [] })),
        ("Computer use: 1 action".to_string(), &["action_count"][..])
    );
    assert_eq!(
        describe_computer_use(&json!({ "action_kinds": ["screenshot"] })),
        ("Computer use: screenshot".to_string(), &["action_kinds"][..])
    );
    // Asymmetric: a blank task falls through to the batch arm, and the task
    // arm wins when both shapes are present (the merged dispatcher args).
    assert_eq!(
        describe_computer_use(&json!({ "task": "  ", "action_count": 2 })),
        ("Computer use: 2 actions".to_string(), &["action_count"][..])
    );
    assert_eq!(
        describe_computer_use(&json!({ "task": "open settings", "action_count": 2 })),
        ("Computer use: open settings".to_string(), &["task"][..])
    );
    assert_eq!(
        verb_callout_headline("computer_use", &json!({ "action_count": 2, "action_kinds": ["click"] }), None),
        "Computer use: 2 actions (click)"
    );
}

#[test]
fn computer_use_running_status_matches_prefix_only() {
    // The runloop sets this footer text at turn start; the TUI input reads
    // it back to paint the running accent. Task gists and stage suffixes
    // ride after the prefix and never affect detection.
    for running in [
        "Running Computer use: take a screenshot",
        "Running Computer use — launching preview…",
        "  Running Computer use: padded",
    ] {
        assert!(status_is_computer_use_running(running), "{running:?} marks a running turn");
    }
    for idle in [
        "",
        "Running tool: computer_use",
        "Running command: computer_use",
        "Computer use: on",
        "running computer use: lowercase",
    ] {
        assert!(!status_is_computer_use_running(idle), "{idle:?} must not mark a running turn");
    }
}

#[test]
fn describe_list_files_phrases_location_then_patterns() {
    assert_eq!(
        describe_list_files(&json!({ "path": "checkpoints" }), None),
        Some(("List files in checkpoints".to_string(), &["path"][..]))
    );
    assert_eq!(
        describe_list_files(&json!({ "path": "." }), None),
        Some(("List files in workspace root".to_string(), &["path"][..]))
    );
    assert_eq!(
        describe_list_files(&json!({ "name_pattern": "*.rs" }), None),
        Some(("Find files named *.rs".to_string(), &["name_pattern"][..]))
    );
    assert_eq!(
        describe_list_files(&json!({ "content_pattern": "TODO" }), None),
        Some(("Search files for TODO".to_string(), &["content_pattern"][..]))
    );
    // Location wins over patterns when both are present.
    assert_eq!(
        describe_list_files(&json!({ "path": "src", "name_pattern": "*.rs" }), None)
            .as_ref()
            .map(|(title, _)| title.as_str()),
        Some("List files in src")
    );
    assert_eq!(describe_list_files(&json!({ "other": 1 }), None), None);
    // Workspace relativization applies to headline paths.
    let root = Path::new("/ws");
    assert_eq!(
        describe_list_files(&json!({ "path": "/ws/checkpoints" }), Some(root))
            .as_ref()
            .map(|(title, _)| title.as_str()),
        Some("List files in checkpoints")
    );
}

#[test]
fn describe_grep_file_requires_pattern_and_adds_scope() {
    assert_eq!(
        describe_grep_file(&json!({ "pattern": "TODO" }), None),
        Some(("Grep TODO".to_string(), &["pattern"][..]))
    );
    assert_eq!(
        describe_grep_file(&json!({ "pattern": "TODO", "path": "src/main.rs" }), None),
        Some(("Grep TODO in src/main.rs".to_string(), &["pattern", "path"][..]))
    );
    assert_eq!(describe_grep_file(&json!({ "path": "src/main.rs" }), None), None);
    assert_eq!(describe_grep_file(&json!({}), None), None);
}

#[test]
fn describe_code_search_marks_query_used() {
    let args = json!({ "query": "agent loop implementation", "max_results": 15 });
    let (summary, used) = describe_code_search(&args).expect("code search summary");
    assert_eq!(summary, "Search code for agent loop implementation");
    assert!(used.contains(&"query"));
    assert!(!used.contains(&"max_results"));
}

#[test]
fn describe_code_search_accepts_query_aliases() {
    // A valid search must never degrade to a generic header when the
    // query arrives under an alias key. The used set must record the
    // actual key so the value is not duplicated as a detail line.
    for key in ["pattern", "q", "text"] {
        let args = json!({ key: "core agent loop", "file_types": ["rs"] });
        let (summary, used) = describe_code_search(&args).expect("alias query should describe");
        assert_eq!(summary, "Search code for core agent loop");
        assert!(used.contains(&key), "used should record the matched key, got {used:?}");
    }
}

#[test]
fn describe_fetch_action_shows_full_url_or_bare_verb() {
    assert_eq!(
        describe_fetch_action(&json!({ "url": "https://x.y/z" })),
        ("Fetch https://x.y/z".to_string(), &["url"][..])
    );
    assert_eq!(describe_fetch_action(&json!({})), ("Use Fetch".to_string(), &[][..]));
}

#[test]
fn preview_command_multiline_script_folds_in_content() {
    // Screenshot 2026-09-02: `• Ran python3 -c "` with `tur…ool_calls`
    // continuations. A prefix-only first line must fold in script lines so
    // the header shows real content instead of a dangling quote.
    let command = "python3 -c \"\nimport json\nwith open('.vtcode/checkpoints/turn_1032.json') as f:\n    pass\n\"";
    let preview = preview_command(command, 70);
    assert!(
        preview.starts_with("python3 -c \"import json"),
        "prefix-only line should fold in script, got: {preview}"
    );
    assert!(!preview.contains("tur…ool"), "mid-string ellipsis leaked: {preview}");
    assert_ne!(preview, "python3 -c \"");
}

#[test]
fn preview_command_unclosed_first_line_appends_continuation() {
    // `python3 -c "import json` (unclosed, partial content) must also pull
    // the next line instead of rendering a dangling open quote.
    let command = "python3 -c \"import json\nwith open('a.json') as f: pass\"";
    let preview = preview_command(command, 70);
    assert!(preview.contains("import json"), "got: {preview}");
    assert!(preview.contains("with open"), "got: {preview}");
}

#[test]
fn preview_command_windows_style_runner_folds_in_content() {
    // Windows-style separators must still be recognized as script runners
    // so the header folds in the script instead of a dangling
    // `python.exe -c "` first line.
    let command = "C:\\Python\\python.exe -c \"\nimport json\nprint('hi')\n\"";
    let preview = preview_command(command, 70);
    assert!(
        preview.starts_with("C:\\Python\\python.exe -c \"import json"),
        "windows runner should fold in script, got: {preview}"
    );
}

#[test]
fn preview_command_plain_multiline_keeps_first_line() {
    // Ordinary multi-line shell still previews only the first line.
    assert_eq!(preview_command("ls -R\npwd", 70), "ls -R");
}

#[test]
fn preview_command_ignores_contractions_and_non_runners() {
    // `echo don't` has an apostrophe but no runner flag: never fold.
    assert_eq!(preview_command("echo don't\nnext-line", 70), "echo don't");
    // `grep -c` / `--code-review` are substring traps, not script runners.
    assert_eq!(preview_command("grep -c 'pat\nnext-line", 70), "grep -c 'pat");
    assert_eq!(preview_command("tool --code-review\nnext-line", 70), "tool --code-review");
    // Balanced runner script with a contraction inside stays single-line.
    assert_eq!(preview_command("python3 -c \"print('hi') # don't\"", 70), "python3 -c \"print('hi') # don't\"");
}

#[test]
fn preview_command_long_command_head_truncates_at_word_boundary() {
    // 30-char budget: the 29-char cut lands inside "epsilon", but the last
    // space (index 27) is past half the budget, so it is honored.
    let command = "echo alpha beta gamma delta epsilon zeta eta theta iota";
    assert_eq!(preview_command(command, 30), "echo alpha beta gamma delta…");
}

#[test]
fn preview_full_command_never_truncates() {
    // Transcript surfaces (expanded `• Ran`, live PTY headers) show the
    // command in full; only compact previews truncate. Exact screenshot
    // bytes (`||`, `\.backup`) round-trip unchanged.
    let command = "grep -rn \"@vinhnx/vtcode|bun add -g||bunx @vinhnx\" docs | grep -v node_modules | grep -v package-lock | grep -v \"\\.backup\"";
    let full = preview_full_command(command);
    assert_eq!(full, command);
    assert!(!full.contains('…'));
}

#[test]
fn preview_command_keeps_half_budget_when_first_space_is_early() {
    // Cut lands inside "epsilon" with the only space at index 4, well under
    // half the 29-char budget: fall back to a hard cut instead of collapsing
    // the preview to "echo…".
    let command = "echo alpha-beta-gamma-delta-epsilon zeta";
    assert_eq!(preview_command(command, 30), "echo alpha-beta-gamma-delta-e…");
}

#[test]
fn preview_command_short_command_unchanged() {
    assert_eq!(preview_command("git status --short", 70), "git status --short");
    assert_eq!(preview_command("   ", 70), "");
    assert_eq!(preview_command("echo hi", 0), "");
}

#[test]
fn unified_exec_labels_route_followups_and_launches() {
    assert_eq!(unified_exec_action_label(&json!({"command": "ls"})), "Run command");
    assert_eq!(unified_exec_action_label(&json!({})), "Run command");
    assert_eq!(unified_exec_action_label(&json!({"code": "1"})), "Run code");
    assert_eq!(unified_exec_action_label(&json!({"session_id": "s", "action": "wait"})), "Wait for command session");
    assert_eq!(unified_exec_action_label(&json!({"session_id": "s", "action": "poll"})), "Read command session");
    assert_eq!(unified_exec_action_label(&json!({"session_id": "s", "action": "bogus"})), "Exec action");
    // Case-insensitive like the dispatcher.
    assert_eq!(unified_exec_action_label(&json!({"action": "WAIT"})), "Wait for command session");
}

#[test]
fn write_stdin_distinguishes_wait_send_and_poll() {
    assert_eq!(write_stdin_action_label(&json!({"session_id": "s", "action": "wait"})), "Wait for command session");
    assert_eq!(write_stdin_action_label(&json!({"session_id": "s", "chars": "y\n"})), "Send command input");
    assert_eq!(write_stdin_action_label(&json!({"session_id": "s"})), "Read command session");
    // Explicit write with empty/missing input polls instead of sending.
    assert_eq!(write_stdin_action_label(&json!({"action": "write", "chars": ""})), "Read command session");
    // Whitespace-only chars are still stdin bytes.
    assert_eq!(write_stdin_action_label(&json!({"chars": "   "})), "Send command input");
    assert!(!has_session_input(&json!({"chars": ""})));
    assert!(!has_session_input(&json!({})));
}

#[test]
fn verb_callout_headlines_mirror_completed_rows() {
    use serde_json::json;
    let call = |name: &str, args: Value| verb_callout_headline(name, &args, None);
    // Read/Edit verb the basename, runs lead with Ran, searches phrase the query.
    assert_eq!(call("read_file", json!({"path": "src/main.rs"})), "Read main.rs");
    assert_eq!(call("edit_file", json!({"path": "/ws/src/main.rs"})), "Edited main.rs");
    assert_eq!(call("exec_command", json!({"command": "cargo check --locked"})), "Ran cargo check --locked");
    assert_eq!(call("code_search", json!({"query": "Widget"})), "Search code for Widget");
    assert_eq!(call("grep_file", json!({"pattern": "TODO", "path": "src"})), "Grep TODO in src");
    assert_eq!(call("list_files", json!({"path": "checkpoints"})), "List files in checkpoints");
    assert_eq!(call("web_fetch", json!({"url": "https://x.y/z"})), "Fetch https://x.y/z");
    // Session follow-ups take the action-aware label; launches show the command.
    assert_eq!(call("write_stdin", json!({"session_id": "s"})), "Read command session");
    assert_eq!(call("command_session_internal", json!({"action": "poll"})), "Read command session");
    assert_eq!(call("command_session_internal", json!({"command": "ls -la src"})), "Ran ls -la src");
    // MCP-qualified names phrase identically; unknown names prettify.
    assert_eq!(call("mcp__fs__read_file", json!({"path": "a.rs"})), "Read a.rs");
    assert_eq!(call("DiagramCommand", json!({})), "Diagram Command");
    // Multi-line commands preview to the first line like completed rows,
    // including that line's arguments.
    assert_eq!(call("exec_command", json!({"command": "ls -la\npwd"})), "Ran ls -la");
    // Workspace-relative list and grep headlines mirror the describers.
    assert_eq!(
        verb_callout_headline("list_files", &json!({"path": "/ws/checkpoints"}), Some(Path::new("/ws"))),
        "List files in checkpoints"
    );
    assert_eq!(
        verb_callout_headline(
            "grep_file",
            &json!({"pattern": "TODO", "path": "/ws/src/main.rs"}),
            Some(Path::new("/ws"))
        ),
        "Grep TODO in src/main.rs"
    );
}

#[test]
fn compact_command_headline_hides_arguments_and_directories() {
    assert_eq!(compact_command_headline("sed -n '1,20p' /work/src/main.rs | head -c 99"), "sed main.rs");
    assert_eq!(compact_command_headline("cargo check --locked"), "cargo");
    assert_eq!(compact_command_headline("echo hello && cat secret.txt"), "echo");
    assert_eq!(compact_command_headline("echo;cat secret.txt"), "echo");
    assert_eq!(compact_command_headline("echo hi;cat secret.txt"), "echo");
    assert_eq!(compact_command_headline("python3 -c 'unfinished"), "python3");
    assert_eq!(compact_command_headline("python3 -c 'print(\"secret.txt\")'"), "python3");
    assert_eq!(compact_command_headline(""), "command");
    assert_eq!(command_text(&json!({"cmd": "echo first\necho second"})).as_deref(), Some("echo first\necho second"));
}

#[test]
fn command_headline_with_args_preserves_arguments_and_shell_segments() {
    // Asymmetric fixtures: short command, long pipe, quoted pipe chars, and
    // script-runner prefix folding must all keep the actual arguments.
    assert_eq!(command_headline_with_args("cargo check --locked"), "cargo check --locked");
    assert_eq!(command_headline_with_args("  cargo   check   --locked "), "cargo check --locked");
    assert_eq!(
        command_headline_with_args("grep -rn \"a|b\" docs | grep -v node_modules"),
        "grep -rn \"a|b\" docs | grep -v node_modules"
    );
    assert_eq!(
        command_headline_with_args("python3 -c \"\nprint('secret.txt')\""),
        "python3 -c \"print('secret.txt')\""
    );
    assert_eq!(command_headline_with_args("ls -la\npwd"), "ls -la");
    assert_eq!(command_headline_with_args("   "), "command");
}

#[test]
fn command_headline_single_line_keeps_both_ends() {
    let command = "cargo nextest run --locked -p vtcode-core -E test(tool_headlines)";
    let short = command_headline_single_line(command, 20);
    assert!(short.chars().count() <= 20, "{short}");
    assert!(short.starts_with("cargo nex"), "head lost: {short}");
    assert!(short.ends_with("eadlines)"), "tail lost: {short}");
    assert_eq!(command_headline_single_line("cargo fmt", 20), "cargo fmt");
}

#[test]
fn harness_visibility_pins_every_kind() {
    use vtcode_exec_events::HarnessEventKind::*;
    // Routine telemetry stays out of the transcript …
    for kind in [
        ToolLatencyRecorded,
        PlanningStarted,
        PlanningCompleted,
        ContinuationStarted,
        ContinuationSkipped,
        EvaluationStarted,
        EvaluationPassed,
        RevisionStarted,
        VerificationStarted,
        VerificationPassed,
        SnapshotCreated,
        DelegatedAgentStatus,
        SessionMessageSent,
        SessionMessageReceived,
        SkillCommandCompleted,
    ] {
        assert!(!harness_is_user_visible(&kind), "{kind:?} stays out of the transcript");
    }
    // … while anything the user can act on stays visible.
    for kind in [
        SessionMessageExpired,
        TurnBlocked,
        BlockedRecoveryStarted,
        BlockedRecoveryFinished,
        BlockedHandoffWritten,
        BlockedHandoffResolved,
        EvaluationFailed,
        EscalationTriggered,
        EscalationBypassed,
        VerificationFailed,
        ErrorRecovered,
        ToolRetryAttempted,
        SnapshotRestored,
        SessionToolLimitIncreased,
        ToolLoopLimitIncreased,
        BackgroundSubprocessCompleted,
    ] {
        assert!(harness_is_user_visible(&kind), "{kind:?} stays visible");
    }
}

#[test]
fn tool_activity_phrases_running_calls_without_raw_identifiers() {
    let call = |name: &str, args: Value, root: Option<&Path>| tool_activity(name, &args, root);
    // The screenshot's raw name becomes an action-aware phrase; each action
    // differs so a wrong action cannot pass by reusing the same fixture.
    assert_eq!(call("task_tracker", json!({"action": "update"}), None).callout(), "Updating task tracker");
    assert_eq!(call("task_tracker", json!({"action": "create"}), None).callout(), "Creating task tracker");
    assert_eq!(call("task_tracker", json!({"action": "list"}), None).callout(), "Reading task tracker");
    assert_eq!(call("task_tracker", json!({}), None).callout(), "Updating task tracker");
    assert_eq!(call("task_tracker", json!({"action": "update"}), None).object(), "task tracker");

    // Command calls keep the full argument gist, like the completed row.
    assert_eq!(
        call("exec_command", json!({"command": "cargo check --locked"}), None).callout(),
        "Running command: cargo check --locked"
    );
    assert_eq!(call("exec_command", json!({"command": "ls\npwd"}), None).callout(), "Running command: ls");
    assert_eq!(call("exec_command", json!({}), None).callout(), "Running command");
    assert_eq!(
        call("command_session_internal", json!({"command": ["ls", "-la"]}), None).callout(),
        "Running command: ls -la"
    );
    assert_eq!(call("execute_code", json!({"code": "print(1)"}), None).callout(), "Running code: print(1)");

    // Reads, edits, searches, lists, fetches and computer use all phrase the
    // object rather than echoing the tool id.
    assert_eq!(call("read_file", json!({"path": "src/main.rs"}), None).callout(), "Reading main.rs");
    assert_eq!(call("read_file", json!({}), None).callout(), "Reading file");
    assert_eq!(call("apply_patch", json!({"path": "/ws/a.patch"}), None).callout(), "Patching a.patch");
    assert_eq!(call("search_replace", json!({"path": "a.rs"}), None).callout(), "Searching and replacing in a.rs");
    assert_eq!(call("code_search", json!({"query": "Widget"}), None).callout(), "Searching code for Widget");
    assert_eq!(call("grep_file", json!({"pattern": "TODO"}), None).callout(), "Searching files for TODO");
    assert_eq!(
        call("list_files", json!({"path": "/ws/checkpoints"}), Some(Path::new("/ws"))).callout(),
        "Listing files in checkpoints"
    );
    assert_eq!(call("web_fetch", json!({"url": "https://x.y/z"}), None).callout(), "Fetching https://x.y/z");
    assert_eq!(
        call("computer_use", json!({"task": "open settings"}), None).callout(),
        "Running Computer use: open settings"
    );

    // Action-aware dispatchers and session follow-ups reuse the canonical labels.
    assert_eq!(
        call("file_operation_internal", json!({"action": "write", "path": "a.rs"}), None).callout(),
        "Writing a.rs"
    );
    assert_eq!(
        call("file_operation_internal", json!({"action": "read", "path": "a.rs"}), None).callout(),
        "Reading a.rs"
    );
    assert_eq!(
        call("file_operation_internal", json!({"action": "unknown"}), None).callout(),
        "Running file operation"
    );
    assert_eq!(
        call("write_stdin", json!({"session_id": "s", "action": "wait"}), None).callout(),
        "Wait for command session"
    );
    assert_eq!(call("write_stdin", json!({"session_id": "s"}), None).callout(), "Read command session");
    assert_eq!(call("write_stdin", json!({"session_id": "s"}), None).object(), "command session");

    // MCP-qualified and unknown tools prettify; a wordless name is never blank.
    assert_eq!(call("mcp__fs__read_file", json!({"path": "a.rs"}), None).callout(), "Reading a.rs");
    assert_eq!(call("DiagramCommand", json!({}), None).callout(), "Running Diagram Command");
    assert_eq!(call("diagram_render", json!({}), None).callout(), "Running Diagram Render");
    assert_eq!(call("___", json!({}), None).callout(), "Running ___");
}

#[test]
fn agent_headlines_name_the_action_and_its_targets() {
    let past = |name: &str, args: Value| verb_callout_headline(name, &args, None);
    let present = |name: &str, args: Value| tool_activity(name, &args, None).callout();

    assert_eq!(
        past("agent", json!({"action": "spawn", "agent_type": "explorer", "message": "map the module"})),
        "Delegated to explorer"
    );
    assert_eq!(present("agent", json!({"action": "spawn", "message": "x"})), "Delegating to a subagent");
    assert_eq!(
        past("agent", json!({"action": "send_input", "id": "agent-7", "message": "stop"})),
        "Messaged agent-7"
    );
    assert_eq!(
        past(
            "agent",
            json!({"action": "send_input", "id": "agent-1", "ids": ["agent-1", "agent-2", "agent-3"], "message": "hold", "interrupt": true})
        ),
        "Messaged 3 agents (interrupt)",
        "id and ids are deduplicated"
    );
    assert_eq!(present("agent", json!({"action": "wait", "ids": ["agent-1", "agent-2"]})), "Waiting on 2 agents");
    assert_eq!(past("agent", json!({"action": "close", "id": "agent-9"})), "Closed agent-9");
    assert_eq!(past("agent", json!({"action": "resume", "id": "agent-9"})), "Resumed agent-9");
    assert_eq!(
        past("agent", json!({"action": "spawn_subprocess", "agent_type": "watcher"})),
        "Started background watcher"
    );
}

#[test]
fn agent_headlines_cover_legacy_aliases_shape_inference_and_mcp_prefixes() {
    let past = |name: &str, args: Value| verb_callout_headline(name, &args, None);

    assert_eq!(past("send_input", json!({"id": "agent-2", "message": "go"})), "Messaged agent-2");
    assert_eq!(past("wait_agent", json!({"ids": ["agent-2"]})), "Waited on agent-2");
    assert_eq!(past("spawn_agent", json!({"agent_type": "worker"})), "Delegated to worker");
    assert_eq!(past("close_agent", json!({})), "Closed subagent");
    // `agent` without `action` follows the executor's shape inference.
    assert_eq!(past("agent", json!({"ids": ["agent-1"], "message": "go"})), "Messaged agent-1");
    assert_eq!(past("agent", json!({"ids": ["agent-1", "agent-4"]})), "Waited on 2 agents");
    assert_eq!(past("agent", json!({"task": "audit"})), "Delegated to a subagent");
    assert_eq!(past("mcp__local__agent", json!({"action": "close", "id": "agent-3"})), "Closed agent-3");
    // Undeterminable or unknown actions keep the generic tool name.
    assert_eq!(past("agent", json!({})), "Agent");
    assert_eq!(past("agent", json!({"action": "teleport"})), "Agent");
    let long = "agent-".to_owned() + &"x".repeat(80);
    assert!(past("agent", json!({"action": "close", "id": long})).chars().count() < 60, "ids are bounded");
}
