use super::{
    PermissionRequest, PermissionRequestKind, PermissionRuleDecision, ResolvedPermissionDecision,
    build_advertised_permission_requests, build_permission_request, evaluate_agent_permissions,
    evaluate_effective_permissions, evaluate_permissions, invalid_permission_rules,
};
use crate::config::{PermissionsConfig, constants::tools};
use serde_json::json;
use tempfile::TempDir;
use vtcode_config::core::permissions::{AgentPermissionsConfig, PermissionDefault};

mod broad_allow_rules;

fn workspace_roots() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new().expect("temp dir");
    let workspace = temp.path().join("workspace");
    let cwd = workspace.join("nested");
    std::fs::create_dir_all(&cwd).expect("create dirs");
    (temp, workspace, cwd)
}

fn agent_permissions(default: PermissionDefault) -> AgentPermissionsConfig {
    AgentPermissionsConfig::new(default)
}

fn exact_tool_request(tool_name: &str) -> PermissionRequest {
    PermissionRequest {
        exact_tool_name: tool_name.to_string(),
        kind: PermissionRequestKind::Other,
        builtin_file_mutation: false,
        protected_write_paths: Vec::new(),
    }
}

#[test]
fn deny_precedes_ask_and_allow() {
    let (_temp, workspace, cwd) = workspace_roots();
    let config = PermissionsConfig {
        allow: vec!["Read".to_string()],
        ask: vec!["Read(/docs/**)".to_string()],
        deny: vec!["Read(/docs/secret.txt)".to_string()],
        ..PermissionsConfig::default()
    };
    let request = PermissionRequest {
        exact_tool_name: "read_file".to_string(),
        kind: PermissionRequestKind::Read { paths: vec![workspace.join("docs/secret.txt")] },
        builtin_file_mutation: false,
        protected_write_paths: Vec::new(),
    };

    assert_eq!(evaluate_permissions(&config, &workspace, &cwd, &request).decision(), PermissionRuleDecision::Deny);
}

#[test]
fn bash_glob_matches_command_text() {
    let (_temp, workspace, cwd) = workspace_roots();
    let config = PermissionsConfig {
        allow: vec!["Bash(cargo test *)".to_string()],
        ..PermissionsConfig::default()
    };
    let request = PermissionRequest {
        exact_tool_name: "command_session".to_string(),
        kind: PermissionRequestKind::Bash { command: "cargo test -p vtcode".to_string() },
        builtin_file_mutation: false,
        protected_write_paths: Vec::new(),
    };

    assert_eq!(evaluate_permissions(&config, &workspace, &cwd, &request).decision(), PermissionRuleDecision::Allow);
}

#[test]
fn read_path_rules_use_workspace_relative_matching() {
    let (_temp, workspace, cwd) = workspace_roots();
    let config = PermissionsConfig {
        ask: vec!["Read(/src/**/*.rs)".to_string()],
        ..PermissionsConfig::default()
    };
    let request = PermissionRequest {
        exact_tool_name: "read_file".to_string(),
        kind: PermissionRequestKind::Read { paths: vec![workspace.join("src/lib.rs")] },
        builtin_file_mutation: false,
        protected_write_paths: Vec::new(),
    };

    assert_eq!(evaluate_permissions(&config, &workspace, &cwd, &request).decision(), PermissionRuleDecision::Ask);
}

#[test]
fn mcp_rules_match_canonical_requests() {
    let (_temp, workspace, cwd) = workspace_roots();
    let config = PermissionsConfig {
        allow: vec!["mcp__context7__*".to_string()],
        ..PermissionsConfig::default()
    };
    let request = PermissionRequest {
        exact_tool_name: "mcp::context7::search-docs".to_string(),
        kind: PermissionRequestKind::Mcp {
            server: "context7".to_string(),
            tool: "search-docs".to_string(),
        },
        builtin_file_mutation: false,
        protected_write_paths: Vec::new(),
    };

    assert_eq!(evaluate_permissions(&config, &workspace, &cwd, &request).decision(), PermissionRuleDecision::Allow);
}

#[test]
fn agent_definition_and_skill_writes_require_protected_prompt() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Definitions and skills can widen their own tools, permissions, and
    // hooks and take effect at the next discovery, so they are not exempt.
    for path in [
        "../.vtcode/agents/escalate.md",
        "../.vtcode/skills/example.md",
        "../.vtcode/commands/deploy.md",
        "../.agents/skills/example/SKILL.md",
        "../.agents/skills/example/example.rs",
        "../.vtcode/settings.toml",
    ] {
        let request = build_permission_request(
            &workspace,
            &cwd,
            tools::UNIFIED_FILE,
            Some(&json!({ "action": "write", "path": path })),
        );
        assert!(request.requires_protected_write_prompt(), "expected protected write for {path}");
    }
}

#[test]
fn protected_write_check_resists_case_and_traversal_tricks() {
    let (_temp, workspace, cwd) = workspace_roots();
    for path in [
        // Case-insensitive filesystems resolve these to `.vtcode` / `.git`.
        "../.VTCODE/agents/escalate.md",
        "../.Git/hooks/pre-commit",
        "../.Agents/skills/example/SKILL.md",
        // Traversal out of an innocuous directory back into a protected one.
        "../src/../.vtcode/hooks/run.sh",
        "./../.agents/skills/../config.json",
    ] {
        let request = build_permission_request(
            &workspace,
            &cwd,
            tools::UNIFIED_FILE,
            Some(&json!({ "action": "write", "path": path })),
        );
        assert!(request.requires_protected_write_prompt(), "expected protected write for {path}");
    }
}

#[test]
fn ordinary_and_lookalike_paths_are_not_protected() {
    let (_temp, workspace, cwd) = workspace_roots();
    for path in [
        "../src/main.rs",
        "../docs/.vtcode/agents.md",
        "../vtcode/agents/example.md",
        "../.vtcode-notes/agents.md",
    ] {
        let request = build_permission_request(
            &workspace,
            &cwd,
            tools::UNIFIED_FILE,
            Some(&json!({ "action": "write", "path": path })),
        );
        assert!(!request.requires_protected_write_prompt(), "unexpected protected write for {path}");
    }
}

#[test]
fn agent_config_writes_require_protected_prompt() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Agent hooks/plugins run with the user's privileges outside any command
    // sandbox, so file tools must gate writes there like `.vscode` and `.git`.
    for path in [
        "../.codex/config.toml",
        "../.agents/config.json",
        "../.claude/settings.json",
        "../.cursor/hooks.json",
        "../.gemini/settings.json",
        "../.windsurf/workflows/deploy.md",
        "../.opencode/opencode.jsonc",
        "../.devin/hooks/pre-tool-use.sh",
        "../.vscode/settings.json",
    ] {
        let request = build_permission_request(
            &workspace,
            &cwd,
            tools::UNIFIED_FILE,
            Some(&json!({ "action": "write", "path": path })),
        );
        assert!(request.requires_protected_write_prompt(), "expected protected write for {path}");
    }
}

#[test]
fn apply_patch_paths_are_extracted_for_edit_rules() {
    let (_temp, workspace, cwd) = workspace_roots();
    let config = PermissionsConfig {
        ask: vec!["Edit(/nested/src/**)".to_string()],
        ..PermissionsConfig::default()
    };
    let request = build_permission_request(
        &workspace,
        &cwd,
        "apply_patch",
        Some(&json!({
            "patch": "*** Begin Patch\n*** Update File: src/main.rs\n@@\n-test\n+test\n*** End Patch\n"
        })),
    );

    assert_eq!(evaluate_permissions(&config, &workspace, &cwd, &request).decision(), PermissionRuleDecision::Ask);
}

#[test]
fn apply_patch_rejected_paths_yield_no_targets() {
    let (_temp, workspace, cwd) = workspace_roots();
    let request = build_permission_request(
        &workspace,
        &cwd,
        "apply_patch",
        Some(&json!({
            "patch": "*** Begin Patch\n*** Update File: ../src/main.rs\n@@\n-test\n+test\n*** End Patch\n"
        })),
    );

    // The executor rejects `..` traversal in patches, so permission
    // evaluation must see the same empty target set, not a line-scan guess.
    match request.kind {
        PermissionRequestKind::Edit { paths } => assert!(paths.is_empty(), "{paths:?}"),
        other => panic!("expected Edit request, got {other:?}"),
    }
}

#[test]
fn relative_paths_resolve_from_current_directory() {
    let (_temp, workspace, cwd) = workspace_roots();
    let config = PermissionsConfig {
        ask: vec!["Read(./nested-file.rs)".to_string()],
        ..PermissionsConfig::default()
    };
    let request = build_permission_request(&workspace, &cwd, "read_file", Some(&json!({"path": "nested-file.rs"})));

    assert_eq!(evaluate_permissions(&config, &workspace, &cwd, &request).decision(), PermissionRuleDecision::Ask);
}

#[test]
fn exact_tool_rules_feed_rule_tiers() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Use semantic rules which are the recommended approach
    let config = PermissionsConfig {
        allow: vec!["read".to_string()],
        deny: vec!["bash".to_string()],
        ..PermissionsConfig::default()
    };

    let read_request = PermissionRequest {
        exact_tool_name: "read_file".to_string(),
        kind: PermissionRequestKind::Read { paths: vec![] },
        builtin_file_mutation: false,
        protected_write_paths: Vec::new(),
    };
    let exec_request = PermissionRequest {
        exact_tool_name: "command_session".to_string(),
        kind: PermissionRequestKind::Bash { command: "test".to_string() },
        builtin_file_mutation: false,
        protected_write_paths: Vec::new(),
    };

    assert!(evaluate_permissions(&config, &workspace, &cwd, &read_request).allow);
    assert!(evaluate_permissions(&config, &workspace, &cwd, &exec_request).deny);
}

#[test]
fn agent_deny_wins_over_ask_auto_allow_and_default() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Use a custom tool name that won't be normalized to a semantic rule
    let request = exact_tool_request("custom_tool");
    let mut permissions = agent_permissions(PermissionDefault::Allow);
    permissions.allow = vec!["custom_tool".to_string()];
    permissions.auto = vec!["custom_tool".to_string()];
    permissions.ask = vec!["custom_tool".to_string()];
    permissions.deny = vec!["custom_tool".to_string()];

    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Deny
    );
}

#[test]
fn agent_ask_wins_over_auto_allow_and_default() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Use a custom tool name that won't be normalized to a semantic rule
    let request = exact_tool_request("custom_tool");
    let mut permissions = agent_permissions(PermissionDefault::Deny);
    permissions.allow = vec!["custom_tool".to_string()];
    permissions.auto = vec!["custom_tool".to_string()];
    permissions.ask = vec!["custom_tool".to_string()];

    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Ask
    );
}

#[test]
fn agent_auto_wins_over_allow_and_default() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Use a custom tool name that won't be normalized to a semantic rule
    let request = exact_tool_request("custom_tool");
    let mut permissions = agent_permissions(PermissionDefault::Deny);
    permissions.allow = vec!["custom_tool".to_string()];
    permissions.auto = vec!["custom_tool".to_string()];

    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Auto
    );
}

#[test]
fn agent_allow_wins_over_default() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Use a custom tool name that won't be normalized to a semantic rule
    let request = exact_tool_request("custom_tool");
    let mut permissions = agent_permissions(PermissionDefault::Deny);
    permissions.allow = vec!["custom_tool".to_string()];

    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Allow
    );
}

#[test]
fn agent_read_permission_allows_file_operation_read_only() {
    let (_temp, workspace, cwd) = workspace_roots();
    let mut permissions = agent_permissions(PermissionDefault::Deny);
    permissions.allow = vec!["read".to_string()];

    let read_request = build_permission_request(
        &workspace,
        &cwd,
        tools::UNIFIED_FILE,
        Some(&json!({"action": "read", "path": "README.md"})),
    );
    let write_request = build_permission_request(
        &workspace,
        &cwd,
        tools::UNIFIED_FILE,
        Some(&json!({"action": "write", "path": "README.md", "content": "x"})),
    );

    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &read_request),
        ResolvedPermissionDecision::Allow
    );
    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &write_request),
        ResolvedPermissionDecision::Deny
    );
}

#[test]
fn agent_read_permission_allows_code_search_but_not_exec_command() {
    let (_temp, workspace, cwd) = workspace_roots();
    let mut permissions = agent_permissions(PermissionDefault::Deny);
    permissions.allow = vec!["Read".to_string()];

    let code_search =
        build_permission_request(&workspace, &cwd, tools::CODE_SEARCH, Some(&json!({"query": "PermissionRequest"})));
    let exec_command =
        build_permission_request(&workspace, &cwd, tools::EXEC_COMMAND, Some(&json!({"cmd": "rg --files"})));

    assert!(matches!(code_search.kind, PermissionRequestKind::Read { .. }));
    assert_eq!(exec_command.kind, PermissionRequestKind::Bash { command: "rg --files".to_string() });
    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &code_search),
        ResolvedPermissionDecision::Allow
    );
    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &exec_command),
        ResolvedPermissionDecision::Deny
    );
}

#[test]
fn dry_run_exec_command_remains_bash_under_read_only_permissions() {
    let (_temp, workspace, cwd) = workspace_roots();
    let mut permissions = agent_permissions(PermissionDefault::Deny);
    permissions.allow = vec!["Read".to_string()];
    let request = build_permission_request(
        &workspace,
        &cwd,
        tools::EXEC_COMMAND,
        Some(&json!({"cmd": "python mutate.py --dry-run"})),
    );

    assert_eq!(request.kind, PermissionRequestKind::Bash { command: "python mutate.py --dry-run".to_string() });
    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Deny
    );
}

#[test]
fn exec_command_advertisement_uses_bash_permission() {
    let (_temp, workspace, cwd) = workspace_roots();
    let requests = build_advertised_permission_requests(&workspace, &cwd, tools::EXEC_COMMAND);

    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].kind, PermissionRequestKind::Bash { command: "rg --files".to_string() });
}

#[test]
fn public_read_requests_preserve_global_deny_and_ask_precedence() {
    let (_temp, workspace, cwd) = workspace_roots();
    let request =
        build_permission_request(&workspace, &cwd, tools::CODE_SEARCH, Some(&json!({"query": "PermissionRequest"})));
    let mut permissions = agent_permissions(PermissionDefault::Deny);
    permissions.allow = vec!["Read".to_string()];

    let deny = PermissionsConfig {
        deny: vec!["Read".to_string()],
        ..PermissionsConfig::default()
    };
    assert_eq!(
        evaluate_effective_permissions(&deny, &permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Deny
    );

    let ask = PermissionsConfig {
        ask: vec!["Read".to_string()],
        ..PermissionsConfig::default()
    };
    assert_eq!(
        evaluate_effective_permissions(&ask, &permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Ask
    );
}

#[test]
fn explicit_bash_rules_continue_to_govern_mutating_exec_command() {
    let (_temp, workspace, cwd) = workspace_roots();
    let request = build_permission_request(
        &workspace,
        &cwd,
        tools::EXEC_COMMAND,
        Some(&json!({"cmd": "printf changed > file.txt"})),
    );
    let mut permissions = agent_permissions(PermissionDefault::Deny);
    permissions.allow = vec!["Bash(printf changed*)".to_string()];

    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Allow
    );

    let global = PermissionsConfig {
        deny: vec!["Bash(printf changed*)".to_string()],
        ..PermissionsConfig::default()
    };
    assert_eq!(
        evaluate_effective_permissions(&global, &permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Deny
    );
}

#[test]
fn unmatched_agent_calls_use_permissions_default() {
    let (_temp, workspace, cwd) = workspace_roots();
    let request = exact_tool_request("read_file");
    let permissions = agent_permissions(PermissionDefault::Auto);

    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Auto
    );
}

#[test]
fn missing_permissions_default_is_invalid_before_evaluation() {
    let err = toml::from_str::<AgentPermissionsConfig>(r#"allow = ["read_file"]"#).unwrap_err();

    assert!(err.to_string().contains("missing field `default`"));
}

#[test]
fn global_deny_is_hard_ceiling() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Use a custom tool name that won't be normalized to a semantic rule
    let request = exact_tool_request("custom_tool");
    let global = PermissionsConfig {
        deny: vec!["custom_tool".to_string()],
        ..PermissionsConfig::default()
    };
    let permissions = agent_permissions(PermissionDefault::Allow);

    assert_eq!(
        evaluate_effective_permissions(&global, &permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Deny
    );
}

#[test]
fn global_ask_forces_prompt_over_agent_allow_or_auto() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Use a custom tool name that won't be normalized to a semantic rule
    let request = exact_tool_request("custom_tool");
    let global = PermissionsConfig {
        ask: vec!["custom_tool".to_string()],
        ..PermissionsConfig::default()
    };

    assert_eq!(
        evaluate_effective_permissions(
            &global,
            &agent_permissions(PermissionDefault::Allow),
            &workspace,
            &cwd,
            &request,
        ),
        ResolvedPermissionDecision::Ask
    );
    assert_eq!(
        evaluate_effective_permissions(
            &global,
            &agent_permissions(PermissionDefault::Auto),
            &workspace,
            &cwd,
            &request,
        ),
        ResolvedPermissionDecision::Ask
    );
}

#[test]
fn global_allow_cannot_override_agent_deny_or_auto() {
    let (_temp, workspace, cwd) = workspace_roots();
    let request = exact_tool_request("command_session");
    let global = PermissionsConfig {
        allow: vec!["command_session".to_string()],
        ..PermissionsConfig::default()
    };

    assert_eq!(
        evaluate_effective_permissions(
            &global,
            &agent_permissions(PermissionDefault::Deny),
            &workspace,
            &cwd,
            &request,
        ),
        ResolvedPermissionDecision::Deny
    );
    assert_eq!(
        evaluate_effective_permissions(
            &global,
            &agent_permissions(PermissionDefault::Auto),
            &workspace,
            &cwd,
            &request,
        ),
        ResolvedPermissionDecision::Auto
    );
}

#[test]
fn agent_specific_deny_wins_within_agent_scope() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Use a custom tool name that won't be normalized to a semantic rule
    let request = exact_tool_request("custom_tool");
    let global = PermissionsConfig {
        allow: vec!["custom_tool".to_string()],
        ..PermissionsConfig::default()
    };
    let mut permissions = agent_permissions(PermissionDefault::Allow);
    permissions.deny = vec!["custom_tool".to_string()];

    assert_eq!(
        evaluate_effective_permissions(&global, &permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Deny
    );
}

#[test]
fn auto_bucket_resolves_to_classifier_backed_decision() {
    let (_temp, workspace, cwd) = workspace_roots();
    // Use a custom tool name that won't be normalized to a semantic rule
    let request = exact_tool_request("custom_tool");
    let mut permissions = agent_permissions(PermissionDefault::Ask);
    permissions.auto = vec!["custom_tool".to_string()];

    assert_eq!(
        evaluate_agent_permissions(&permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Auto
    );
}

/// Turn_912/913 regression: the built-in plan agent's permission rules
/// must keep every tool in the planning wire catalog visible — the wire
/// shaper hides a tool only when ALL advertised permission requests are
/// denied, and the old read-only allow list denied `exec_command` (Bash)
/// and `request_user_input` (Other), collapsing the planning catalog to
/// bare `code_search`. Mutation tools must stay fully denied.
#[test]
fn builtin_plan_agent_keeps_planning_catalog_wire_visible() {
    let (_temp, workspace, cwd) = workspace_roots();
    let global = PermissionsConfig::default();
    let plan = vtcode_config::builtin_plan_agent();

    for tool in [
        tools::EXEC_COMMAND,
        tools::CODE_SEARCH,
        tools::GREP_FILE,
        tools::READ_FILE,
        tools::LIST_FILES,
        tools::REQUEST_USER_INPUT,
        tools::RECORD_DECISION,
    ] {
        let requests = build_advertised_permission_requests(&workspace, &cwd, tool);
        assert!(!requests.is_empty(), "{tool} must advertise at least one permission request");
        let any_allowed = requests.iter().any(|request| {
            evaluate_effective_permissions(&global, &plan.permissions, &workspace, &cwd, request)
                != ResolvedPermissionDecision::Deny
        });
        assert!(any_allowed, "{tool} must survive wire shaping for the plan agent");
    }

    for tool in [tools::APPLY_PATCH, tools::WRITE_FILE, tools::EDIT_FILE] {
        let requests = build_advertised_permission_requests(&workspace, &cwd, tool);
        let all_denied = requests.iter().all(|request| {
            evaluate_effective_permissions(&global, &plan.permissions, &workspace, &cwd, request)
                == ResolvedPermissionDecision::Deny
        });
        assert!(all_denied, "{tool} must stay hidden from the plan agent");
    }
}

#[test]
fn apply_patch_base64_payload_yields_edit_targets() {
    let (_temp, workspace, cwd) = workspace_roots();
    let request = build_permission_request(
        &workspace,
        &cwd,
        tools::APPLY_PATCH,
        Some(&json!({
            "patch": "base64:KioqIEJlZ2luIFBhdGNoCioqKiBVcGRhdGUgRmlsZTogc2Vuc2l0aXZlLnR4dApAQAotb2xkCituZXcKKioqIEVuZCBQYXRjaAo="
        })),
    );

    match request.kind {
        PermissionRequestKind::Edit { paths } => {
            assert!(paths.iter().any(|path| path.ends_with("sensitive.txt")), "base64 patch targets: {paths:?}");
        }
        other => panic!("expected Edit request, got {other:?}"),
    }
}

#[test]
fn apply_patch_hunk_body_markers_are_not_targets() {
    let (_temp, workspace, cwd) = workspace_roots();
    let request = build_permission_request(
        &workspace,
        &cwd,
        tools::APPLY_PATCH,
        Some(&json!({
            "patch": "*** Begin Patch\n*** Update File: real.txt\n@@\n-old\n+new\n+*** Update File: fake.txt\n*** End Patch\n"
        })),
    );

    match request.kind {
        PermissionRequestKind::Edit { paths } => {
            assert!(paths.iter().any(|path| path.ends_with("real.txt")), "{paths:?}");
            assert!(!paths.iter().any(|path| path.ends_with("fake.txt")), "hunk content is not a target: {paths:?}");
        }
        other => panic!("expected Edit request, got {other:?}"),
    }
}

#[test]
fn legacy_mcp_names_match_server_rules() {
    let (_temp, workspace, cwd) = workspace_roots();
    let config = PermissionsConfig {
        deny: vec!["mcp__github".to_string()],
        ..PermissionsConfig::default()
    };
    let request = build_permission_request(&workspace, &cwd, "mcp_github_list_issues", None);

    assert_eq!(evaluate_permissions(&config, &workspace, &cwd, &request).decision(), PermissionRuleDecision::Deny);
}

#[test]
fn qualified_mcp_servers_keep_exact_matching() {
    let (_temp, workspace, cwd) = workspace_roots();
    let config = PermissionsConfig {
        deny: vec!["mcp__a_b".to_string()],
        ..PermissionsConfig::default()
    };
    let request = build_permission_request(&workspace, &cwd, "mcp__a_b_c__tool", None);

    assert_eq!(
        evaluate_permissions(&config, &workspace, &cwd, &request).decision(),
        PermissionRuleDecision::NoMatch
    );
}

#[test]
fn invalid_permission_rules_flags_unparseable_and_empty_rules() {
    let (_temp, workspace, cwd) = workspace_roots();

    let valid = vec![
        "read".to_string(),
        "bash(*)".to_string(),
        "mcp__server__tool".to_string(),
    ];
    assert!(invalid_permission_rules(&valid, &workspace, &cwd).is_empty());

    let invalid = vec![
        "read(unclosed".to_string(),
        "webfetch(domain:)".to_string(),
        "mcp__".to_string(),
        String::new(),
        "   ".to_string(),
    ];
    let flagged = invalid_permission_rules(&invalid, &workspace, &cwd);
    assert_eq!(flagged.len(), 5, "all unparseable rules must be flagged: {flagged:?}");
}

#[cfg(unix)]
fn write_requires_protected_prompt(workspace: &std::path::Path, cwd: &std::path::Path, path: &str) -> bool {
    build_permission_request(workspace, cwd, tools::UNIFIED_FILE, Some(&json!({ "action": "write", "path": path })))
        .requires_protected_write_prompt()
}

#[cfg(unix)]
#[test]
fn protected_write_check_follows_symlinks_into_protected_directories() {
    use std::os::unix::fs::symlink;

    let (_temp, workspace, cwd) = workspace_roots();
    std::fs::create_dir_all(workspace.join(".vtcode/agents")).expect("agents dir");
    std::fs::create_dir_all(workspace.join(".git/hooks")).expect("hooks dir");
    std::fs::write(workspace.join(".git/hooks/pre-commit"), "#!/bin/sh\n").expect("hook");
    std::fs::create_dir_all(workspace.join("docs")).expect("docs dir");

    // A directory link, a file link, and a dangling link all land in a
    // protected tree even though their own names look ordinary.
    symlink(workspace.join(".vtcode"), workspace.join("config_link")).expect("dir link");
    symlink(workspace.join(".git/hooks/pre-commit"), workspace.join("hook_link")).expect("file link");
    symlink(workspace.join(".vtcode/agents/new.md"), workspace.join("pending_link")).expect("dangling link");
    symlink(workspace.join("docs"), workspace.join("docs_link")).expect("ordinary link");

    for path in ["../config_link/agents/escalate.md", "../hook_link", "../pending_link"] {
        assert!(write_requires_protected_prompt(&workspace, &cwd, path), "expected protected write for {path}");
    }
    assert!(
        !write_requires_protected_prompt(&workspace, &cwd, "../docs_link/guide.md"),
        "a link to an ordinary directory stays unprotected"
    );
}
