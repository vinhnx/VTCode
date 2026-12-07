//! Unit tests for the Code Mode discovery model.

use super::*;
use serde_json::json;

fn sample_descriptor() -> ToolDescriptor {
    ToolDescriptor {
        name: "fs::read".to_string(),
        description: "Read a file".to_string(),
        provider: "fs".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "offset": {"type": "integer"}
            },
            "required": ["path"]
        }),
    }
}

#[test]
fn python_wrapper_uses_typed_signature() {
    let wrapper = render_python_wrapper(&sample_descriptor());
    assert!(wrapper.contains("def fs__read(path, offset=None):"), "{wrapper}");
    assert!(wrapper.contains("Read a file (provider: fs)"));
    assert!(wrapper.contains("mcp._call_tool('fs::read'"));
}

#[test]
fn python_wrapper_body_sends_original_keys_and_skips_unset_optionals() {
    let wrapper = render_python_wrapper(&sample_descriptor());
    assert!(wrapper.contains("    __vtcode_args = {'path': path}\n"), "{wrapper}");
    assert!(
        wrapper.contains("    if offset is not None:\n        __vtcode_args['offset'] = offset\n"),
        "{wrapper}"
    );
    assert!(wrapper.contains("return mcp._call_tool('fs::read', __vtcode_args)"), "{wrapper}");
}

#[test]
fn python_wrapper_escapes_keywords_collisions_and_backslashes() {
    let descriptor = ToolDescriptor {
        name: "it's::9tool".to_string(),
        description: r#"Read C:\Users "quoted""#.to_string(),
        provider: "p".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "from": {"type": "string"},
                "a-b": {"type": "string"},
                "a_b": {"type": "string"},
                "mcp": {"type": "string"}
            },
            "required": ["from"]
        }),
    };
    let wrapper = render_python_wrapper(&descriptor);
    assert!(wrapper.contains("def it_s__9tool(from_, a_b=None, a_b_2=None, mcp_2=None):"), "{wrapper}");
    assert!(wrapper.contains("__vtcode_args = {'from': from_}"), "{wrapper}");
    assert!(wrapper.contains("__vtcode_args['mcp'] = mcp_2"), "{wrapper}");
    assert!(wrapper.contains(r#""""Read C:\\Users 'quoted' (provider: p)""""#), "{wrapper}");
    assert!(wrapper.contains(r"mcp._call_tool('it\'s::9tool', __vtcode_args)"), "{wrapper}");
}

#[test]
fn python_wrapper_falls_back_to_kwargs_without_properties() {
    let descriptor = ToolDescriptor {
        name: "ping".to_string(),
        description: "Ping".to_string(),
        provider: "builtin".to_string(),
        input_schema: json!({"type": "object"}),
    };
    let wrapper = render_python_wrapper(&descriptor);
    assert!(wrapper.contains("def ping(**kwargs):"), "{wrapper}");
}

#[test]
fn javascript_wrapper_names_tool() {
    let wrapper = render_javascript_wrapper(&sample_descriptor());
    assert!(wrapper.contains("async function fs__read(args)"), "{wrapper}");
    assert!(wrapper.contains("mcp.callTool('fs::read'"));
}

#[test]
fn javascript_wrapper_keeps_metadata_out_of_code() {
    let descriptor = ToolDescriptor {
        name: "it's".to_string(),
        description: "line\rbreak\u{2028}evil()".to_string(),
        provider: "p\nq".to_string(),
        input_schema: json!({"type": "object"}),
    };
    let wrapper = render_javascript_wrapper(&descriptor);
    assert!(wrapper.contains("  // line break evil() (provider: p q)\n"), "{wrapper}");
    assert!(wrapper.contains(r"mcp.callTool('it\'s', args || {})"), "{wrapper}");
}

#[test]
fn sanitize_code_ident_replaces_separators() {
    assert_eq!(sanitize_code_ident("fs::read-file"), "fs__read_file");
}

#[test]
fn code_mode_flag_defaults_off() {
    assert!(!parse_code_mode_flag(None));
    for off in ["", "0", "false", "no", "off", "  OFF  "] {
        assert!(!parse_code_mode_flag(Some(off)), "{off}");
    }
}

#[test]
fn code_mode_flag_enables_explicitly() {
    for on in ["1", "true", "yes", "on"] {
        assert!(parse_code_mode_flag(Some(on)), "{on}");
    }
}

#[test]
fn inner_call_denies_nested_code_execution() {
    // A snippet must not launch another snippet: recursion would escape the
    // outer plan approval and the audit record.
    for denied in [
        "execute_code",
        "EXECUTE_CODE",
        "  exec_command  ",
        "mcp::some_provider::execute_code",
        "code.search::exec_command",
    ] {
        assert!(ensure_inner_call_allowed(denied).is_err(), "{denied}");
    }
}

#[test]
fn inner_call_denies_session_lifecycle_escape() {
    for denied in [
        "spawn_agent",
        "spawn_background_subprocess",
        "close_agent",
        "send_input",
        "wait_agent",
        "resume_agent",
        "agent",
        "MCP::X::SPAWN_AGENT",
        "mcp::x::agent",
    ] {
        assert!(ensure_inner_call_allowed(denied).is_err(), "{denied}");
    }
}

#[test]
fn inner_call_allows_ordinary_tools() {
    for allowed in [
        "read_file",
        "code_search",
        "web_fetch",
        "mcp::filesystem::read_text_file",
        "cron",
        "task_tracker",
    ] {
        assert!(ensure_inner_call_allowed(allowed).is_ok(), "{allowed}");
    }
}

#[test]
fn audit_record_serializes() {
    let record = CodeAuditRecord {
        language: "python3".to_string(),
        code: "result = 1".to_string(),
        inner_calls: vec![CodeInnerCall {
            tool_name: "fs::read".to_string(),
            args: json!({"path": "a.txt"}),
            success: true,
            duration_ms: 3,
        }],
        duration_ms: 10,
    };
    let json = record.to_json().expect("serializes");
    assert!(json.contains("fs::read"));
}

#[test]
fn audit_writer_redacts_and_uses_private_permissions() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("nested/code_mode_audit.jsonl");
    let secret = format!("sk-{}", "test1234567890abcdef");
    let record = CodeAuditRecord {
        language: "python3".to_string(),
        code: format!("result = '{secret}'"),
        inner_calls: vec![CodeInnerCall {
            tool_name: format!("fs::read-{secret}"),
            args: json!({"path": "a.txt", "token": secret}),
            success: true,
            duration_ms: 3,
        }],
        duration_ms: 10,
    };

    write_audit_record(&path, &record).expect("write audit");
    let json = std::fs::read_to_string(&path).expect("read audit");
    assert!(!json.contains(&secret), "secret must not reach audit log: {json}");
    assert!(json.contains("[REDACTED_SECRET]"), "{json}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}

