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
        "MCP::X::SPAWN_AGENT",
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
