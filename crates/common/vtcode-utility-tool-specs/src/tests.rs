use serde_json::json;

use super::*;

#[test]
fn apply_patch_parameter_schema_keeps_alias_and_guidance_consistent() {
    let schema = apply_patch_parameter_schema("Patch in VT Code format");

    // Both `input` and `patch` alias fields now carry the format
    // description AND the semantic-anchor guidance, preventing the model
    // from placing a unified diff in `patch` (see checkpoint turn_615).
    assert_eq!(
        schema["properties"]["patch"]["description"],
        with_semantic_anchor_guidance(APPLY_PATCH_ALIAS_DESCRIPTION)
    );
    let patch_description = schema["properties"]["patch"]["description"]
        .as_str()
        .expect("patch description");
    assert!(patch_description.contains("*** Begin Patch"));
    assert!(patch_description.contains("unified diff"));
    assert!(patch_description.contains(SEMANTIC_ANCHOR_GUIDANCE));

    let input_description = schema["properties"]["input"]["description"]
        .as_str()
        .expect("input description");
    assert!(input_description.contains(SEMANTIC_ANCHOR_GUIDANCE));
}

#[test]
fn computer_use_schema_requires_task_and_states_the_contract() {
    let schema = computer_use_parameters();
    assert_eq!(schema["type"], json!("object"));
    assert_eq!(schema["required"], json!(["task"]));
    assert_eq!(schema["additionalProperties"], json!(false));
    let task = schema["properties"]["task"].as_object().expect("task property");
    assert_eq!(task["type"], json!("string"));
    assert!(
        task["description"].as_str().is_some_and(|text| text.contains("Plain-words")),
        "task description must steer phrasing"
    );
    assert_eq!(schema["properties"]["url"]["type"], json!("string"));
    assert_eq!(schema["properties"]["view"]["enum"], json!(["small", "side_pane"]));
    // Prerequisites (master switch, browser target, computer-use model)
    // stay out of the description on purpose: the model cannot verify
    // them, unverifiable preconditions route around the tool, and the
    // fail-closed `Disabled` outcomes guide the off-state instead.
    for absent in ["master switch", "browser target", "Needs the"] {
        assert!(
            !COMPUTER_USE_DESCRIPTION.contains(absent),
            "description must not state unverifiable prerequisite {absent}"
        );
    }
    for needle in [
        "human approval",
        "never reach the transcript",
        "screenshot",
        "isolated browser preview",
        "no network access",
        "capture pages with a headless browser",
        "automate native apps, go through the shell",
        "the user approves each site",
        "cannot fill in passwords",
    ] {
        assert!(COMPUTER_USE_DESCRIPTION.contains(needle), "description must state {needle}");
    }
}

#[test]
fn search_tools_schema_documents_limit_and_detail_level_defaults() {
    let schema = search_tools_parameters();
    let limit = &schema["properties"]["limit"];
    assert_eq!(limit["default"], json!(5));
    assert_eq!(limit["maximum"], json!(25));
    let limit_description = limit["description"].as_str().expect("limit description");
    assert!(limit_description.contains("default: 5"));
    assert!(limit_description.contains("max: 25"));

    let detail_level = &schema["properties"]["detail_level"];
    assert_eq!(detail_level["default"], json!("name_description"));
    let detail_description = detail_level["description"].as_str().expect("detail_level description");
    for level in ["name", "name_description", "full"] {
        assert!(detail_description.contains(level), "{level}");
    }

    assert!(SEARCH_TOOLS_DESCRIPTION.contains("deferred"));
    assert!(SEARCH_TOOLS_DESCRIPTION.contains("next request"));
    assert!(SEARCH_TOOLS_DESCRIPTION.contains("MCP"));
    assert!(SEARCH_TOOLS_DESCRIPTION.contains("not needed"));
}

#[test]
fn apply_patch_tool_description_leads_with_format_and_stays_calm() {
    assert!(APPLY_PATCH_TOOL_DESCRIPTION.starts_with("Apply a patch in VT Code format (*** Begin Patch"));
    assert!(APPLY_PATCH_TOOL_DESCRIPTION.contains("unified diffs"));
    assert!(APPLY_PATCH_TOOL_DESCRIPTION.contains("workspace-relative"));
    assert!(APPLY_PATCH_TOOL_DESCRIPTION.contains("permission checks"));
    assert!(APPLY_PATCH_TOOL_DESCRIPTION.contains("JSON calls use input (patch is an alias)"));
    assert!(APPLY_PATCH_TOOL_DESCRIPTION.contains("preserving internal whitespace"));
    assert!(APPLY_PATCH_TOOL_DESCRIPTION.contains("one fresh bounded file read range"));
    for description in [
        APPLY_PATCH_TOOL_DESCRIPTION,
        APPLY_PATCH_ALIAS_DESCRIPTION,
        DEFAULT_APPLY_PATCH_INPUT_DESCRIPTION,
    ] {
        assert!(!description.contains("IMPORTANT"), "{description}");
        assert!(!description.contains("NOT"), "{description}");
        assert!(!description.contains("never"), "{description}");
    }
}

#[test]
fn common_output_limit_parameter_preserves_strict_schema() {
    let schema = with_max_output_tokens_parameter(json!({
        "type": "object",
        "properties": {"query": {"type": "string"}},
        "additionalProperties": false
    }));
    assert_eq!(schema["additionalProperties"], json!(false));
    assert_eq!(schema["properties"]["max_output_tokens"]["default"], json!(DEFAULT_MAX_OUTPUT_TOKENS));
    assert_eq!(schema["properties"]["max_output_tokens"]["minimum"], json!(MIN_MAX_OUTPUT_TOKENS));
    assert_eq!(schema["properties"]["max_output_tokens"]["maximum"], json!(MAX_MAX_OUTPUT_TOKENS));
}

#[test]
fn codex_baseline_exec_schemas_use_public_names_shape() {
    let exec_params = exec_command_parameters();
    assert_eq!(exec_params["required"], json!(["cmd"]));
    assert!(exec_params["properties"]["cmd"].is_object());
    let workdir = exec_params["properties"]["workdir"]["description"]
        .as_str()
        .expect("exec workdir description");
    assert!(workdir.contains("Defaults to the workspace root"), "{workdir}");
    assert!(workdir.contains("`cd` does not persist"), "{workdir}");
    assert!(
        exec_params["properties"]["yield_time_ms"]["description"]
            .as_str()
            .expect("exec yield description")
            .contains("session_id")
    );
    assert!(
        exec_params["properties"]["yield_time_ms"]["description"]
            .as_str()
            .expect("exec yield description")
            .contains("single-call long run")
    );
    assert!(
        exec_params["properties"]["max_output_tokens"]["description"]
            .as_str()
            .expect("exec max output description")
            .contains("spool_path")
    );
    assert_eq!(exec_params["properties"]["tty"]["type"], "boolean");
    assert_eq!(exec_params["properties"]["tty"]["default"], false);
    assert_eq!(exec_params["properties"]["background"]["type"], "boolean");
    assert_eq!(exec_params["properties"]["background"]["default"], false);
    assert_eq!(exec_params["properties"]["monitor_filter"]["type"], "string");
    assert!(
        exec_params["properties"]["monitor_filter"]["description"]
            .as_str()
            .expect("monitor_filter description")
            .contains("monitor_digest")
    );
    assert_eq!(exec_params["properties"]["yield_time_ms"]["default"], 10000);
    assert_eq!(exec_params["properties"]["yield_time_ms"]["maximum"], json!(MAX_EXEC_RUN_YIELD_MS));
    assert_eq!(
        exec_params["properties"]["sandbox_permissions"]["enum"],
        json!([
            "use_default",
            "with_additional_permissions",
            "require_escalated",
            "bypass_sandbox"
        ])
    );
    assert_eq!(exec_params["properties"]["sandbox_permissions"]["default"], "use_default");
    assert_eq!(
        exec_params["properties"]["additional_permissions"]["properties"]["fs_read"]["items"]["type"],
        "string"
    );
    assert_eq!(
        exec_params["properties"]["additional_permissions"]["properties"]["fs_write"]["items"]["type"],
        "string"
    );
    assert_eq!(exec_params["properties"]["additional_permissions"]["additionalProperties"], false);
    assert_eq!(exec_params["properties"]["justification"]["type"], "string");
    assert!(
        exec_params["properties"]["sandbox_permissions"]["description"]
            .as_str()
            .expect("sandbox_permissions description")
            .contains("normalized to `with_additional_permissions`")
    );
    assert!(
        exec_params["properties"]["additional_permissions"]["description"]
            .as_str()
            .expect("additional_permissions description")
            .contains("allowed workspace or temp roots")
    );
    assert!(
        exec_params["properties"]["justification"]["description"]
            .as_str()
            .expect("justification description")
            .contains("Required when sandbox_permissions is `require_escalated` or `bypass_sandbox`")
    );
    assert_eq!(exec_params["additionalProperties"], false);
    // Example commands live once, in EXEC_COMMAND_DESCRIPTION; the `cmd`
    // property defers to it instead of repeating the list on every
    // request.
    assert!(
        exec_params["properties"]["cmd"]["description"]
            .as_str()
            .expect("cmd description")
            .contains("tool description lists covered tools"),
        "cmd description must defer the example list to the tool description"
    );
    for command in ["ls", "rg", "find", "cat", "sed", "awk"] {
        assert!(
            EXEC_COMMAND_DESCRIPTION.contains(command),
            "{command} should be described as an exec_command example"
        );
        assert!(
            exec_params["properties"].get(command).is_none(),
            "{command} must not be modelled as a separate exec_command field"
        );
    }

    let stdin_params = write_stdin_parameters();
    assert_eq!(stdin_params["required"], json!(["session_id"]));
    assert!(stdin_params["properties"]["session_id"].is_object());
    assert_eq!(stdin_params["properties"]["chars"]["type"], "string");
    assert_eq!(
        stdin_params["properties"]["action"]["enum"],
        json!(["write", "poll", "wait", "inspect", "terminate", "close"])
    );
    assert_eq!(exec_params["properties"]["stdin"]["default"], false);
    assert!(stdin_params["properties"]["wait_timeout_seconds"].is_object());
    assert!(
        stdin_params["properties"].get("timeout_seconds").is_none(),
        "write_stdin schema advertises only wait_timeout_seconds"
    );
    assert_eq!(stdin_params["anyOf"][1]["required"], json!(["action"]));
    assert_eq!(
        stdin_params["anyOf"][1]["properties"]["action"]["enum"],
        json!(["poll", "wait", "inspect", "terminate", "close"])
    );
    assert!(
        stdin_params["properties"]["chars"]["description"]
            .as_str()
            .is_some_and(|description| description.contains("empty string"))
    );
    assert!(stdin_params["properties"]["chars"].is_object());
    assert!(
        stdin_params["properties"]["yield_time_ms"]["description"]
            .as_str()
            .expect("stdin yield description")
            .contains("fresh session output")
    );
    assert_eq!(stdin_params["properties"]["yield_time_ms"]["maximum"], json!(MAX_EXEC_PEEK_YIELD_MS));
    assert!(
        stdin_params["properties"]["max_output_tokens"]["description"]
            .as_str()
            .expect("stdin max output description")
            .contains("spool_path")
    );
    assert_eq!(stdin_params["additionalProperties"], false);
}

#[test]
fn mcp_description_distinguishes_server_search_from_catalog_search() {
    assert!(MCP_DESCRIPTION.starts_with("Discover and manage Model Context Protocol capabilities."));
    assert!(MCP_DESCRIPTION.contains("action=search_tools searches only tools exposed by configured MCP servers"));
    assert!(MCP_DESCRIPTION.contains("the separate search_tools tool searches the whole session catalog"));
}

#[test]
fn agent_description_routes_shell_processes_to_exec_command() {
    assert!(AGENT_DESCRIPTION.starts_with("Spawn and steer delegated child agents."));
    assert!(AGENT_DESCRIPTION.contains("spawn_subprocess runs a subagent defined with background: true"));
    assert!(AGENT_DESCRIPTION.contains("go through exec_command, with background=true"));
    let action = agent_parameters()["properties"]["action"]["description"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!action.contains("daemons"), "{action}");
}

#[test]
fn exec_command_description_states_edit_routing_and_escalation_rules() {
    assert!(EXEC_COMMAND_DESCRIPTION.starts_with("Run a shell command through the active sandbox policy"));
    assert!(EXEC_COMMAND_DESCRIPTION.contains("For file edits, use apply_patch"));
    assert!(EXEC_COMMAND_DESCRIPTION.contains("Use computer_use to operate web pages in a browser when available"));
    assert!(EXEC_COMMAND_DESCRIPTION.contains("approval check"));
    // The justification requirement is stated once, on the `justification`
    // field description; the tool description keeps only the approval-check
    // routing rule instead of repeating the requirement on every request.
    assert!(
        !EXEC_COMMAND_DESCRIPTION.contains("non-empty justification"),
        "justification requirement belongs to the field description"
    );
    for mode in ["require_escalated", "bypass_sandbox"] {
        assert!(
            exec_command_parameters()["properties"]["sandbox_permissions"]["enum"]
                .as_array()
                .expect("sandbox_permissions enum")
                .iter()
                .any(|value| value == mode),
            "{mode} must stay a real sandbox_permissions value"
        );
    }
}

#[test]
fn exec_command_description_states_static_command_and_quoting_rules() {
    // Session 20261202T043557Z: the model learned the backtick/`$()`
    // ban and the zsh `=` expansion footgun only after a preflight
    // rejection and a failed run. State both upfront so the first call
    // is shaped correctly.
    assert!(EXEC_COMMAND_DESCRIPTION.contains("Keep commands static"), "{EXEC_COMMAND_DESCRIPTION}");
    assert!(EXEC_COMMAND_DESCRIPTION.contains("no backticks, $(...), or variable/brace expansion"));
    assert!(EXEC_COMMAND_DESCRIPTION.contains("use single quotes for literal patterns"));
    assert!(EXEC_COMMAND_DESCRIPTION.contains("backticks inside double quotes still substitute"));
    assert!(EXEC_COMMAND_DESCRIPTION.contains("quote `=`-leading arguments such as '==='"));
}

#[test]
fn code_search_schema_exposes_exact_five_property_contract() {
    let params = code_search_parameters();
    let properties = params["properties"].as_object().expect("properties");
    let mut property_names = properties.keys().map(String::as_str).collect::<Vec<_>>();
    property_names.sort_unstable();

    assert_eq!(params["required"], json!(["query"]));
    assert_eq!(property_names, ["file_types", "max_results", "path", "query", "result_types"]);
    assert_eq!(params["additionalProperties"], false);
    assert_eq!(params["properties"]["query"]["pattern"], "\\S");
    assert_eq!(params["properties"]["file_types"]["minItems"], 1);
    assert_eq!(params["properties"]["result_types"]["minItems"], 1);
    assert_eq!(
        params["properties"]["result_types"]["items"]["enum"],
        json!(["definition", "usage", "text", "path"])
    );
    assert_eq!(params["properties"]["max_results"]["minimum"], 1);
    assert_eq!(params["properties"]["max_results"]["maximum"], 100);
    assert!(params.get("anyOf").is_none());
}

#[test]
fn legacy_list_files_schema_exposes_pagination_fields() {
    let list_params = list_files_parameters();
    assert!(list_params["properties"]["page"].is_object());
    assert!(list_params["properties"]["per_page"].is_object());
    assert!(
        list_params["properties"]["mode"]["enum"]
            .as_array()
            .expect("mode enum")
            .iter()
            .any(|value| value == "recursive")
    );
}

#[test]
fn semantic_anchor_guidance_is_appended_once() {
    let base = "Patch in VT Code format.";
    let with_guidance = with_semantic_anchor_guidance(base);

    assert!(with_guidance.contains(SEMANTIC_ANCHOR_GUIDANCE));
    assert_eq!(with_semantic_anchor_guidance(&with_guidance), with_guidance);
}

#[test]
fn default_apply_patch_parameters_keep_expected_alias_shape() {
    let schema = apply_patch_parameters();

    assert_eq!(
        schema["anyOf"],
        json!([
            {"required": ["input"]},
            {"required": ["patch"]}
        ])
    );
}
