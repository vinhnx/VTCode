use super::*;

#[test]
fn default_profile_exposes_only_codex_baseline_tools() {
    let registrations = vec![
        registration(tools::EXEC_COMMAND)
            .with_description("Run command")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::WRITE_STDIN)
            .with_description("Write stdin")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::APPLY_PATCH)
            .with_llm_visibility(false)
            .with_description("Apply patch")
            .with_parameter_schema(apply_patch_parameters())
            .with_behavior(ToolBehavior::apply_patch(ToolMutationModel::Mutating, false, true)),
        registration(tools::CODE_SEARCH)
            .with_description("Search code")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::SEARCH_TOOLS)
            .with_description("Discover deferred tools")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::READ_FILE)
            .with_llm_visibility(false)
            .with_description("Read file")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::WRITE_FILE)
            .with_llm_visibility(false)
            .with_description("Write file")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::DELETE_FILE)
            .with_description("Delete file")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::MOVE_FILE)
            .with_description("Move file")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::COPY_FILE)
            .with_description("Copy file")
            .with_parameter_schema(empty_object_schema()),
        registration("ls")
            .with_description("List directory")
            .with_parameter_schema(empty_object_schema()),
        registration("rg")
            .with_description("Search text")
            .with_parameter_schema(empty_object_schema()),
        registration("find")
            .with_description("Find files")
            .with_parameter_schema(empty_object_schema()),
        registration("cat")
            .with_description("Print file")
            .with_parameter_schema(empty_object_schema()),
        registration("sed")
            .with_description("Stream edit")
            .with_parameter_schema(empty_object_schema()),
        registration("awk")
            .with_description("Process text")
            .with_parameter_schema(empty_object_schema()),
    ];

    let catalog = SessionToolCatalog::rebuild_from_registrations(registrations);
    let mut config = SessionToolsConfig::full_public(
        SessionSurface::AgentRunner,
        CapabilityLevel::CodeSearch,
        ToolDocumentationMode::Full,
        ToolModelCapabilities::default(),
    );
    config.planning_active = false;
    let names = catalog.public_tool_names(config);

    assert_eq!(
        names,
        vec![
            tools::EXEC_COMMAND.to_string(),
            tools::WRITE_STDIN.to_string(),
            tools::APPLY_PATCH.to_string(),
            tools::SEARCH_TOOLS.to_string(),
        ]
    );
    for command in ["ls", "rg", "find", "cat", "sed", "awk"] {
        assert!(
            !names.contains(&command.to_string()),
            "{command} must stay an exec_command.cmd example, not a default tool"
        );
    }
    for file_tool in [
        tools::READ_FILE,
        tools::WRITE_FILE,
        tools::DELETE_FILE,
        tools::MOVE_FILE,
        tools::COPY_FILE,
        tools::UNIFIED_FILE,
    ] {
        assert!(!names.contains(&file_tool.to_string()), "{file_tool} must stay out of the default file surface");
    }
}
#[test]
fn default_profile_hides_computer_use_advanced_shows_it() {
    // v1 advanced-only: default inclusion costs ~230 wire tokens per
    // request for a tool that is Disabled until enabled and configured
    // (measured 2,709 vs the 2,500-token harness-tax budget). Advanced
    // sessions keep the full off-state guidance; default users discover
    // CUA through the Settings pane, not the wire list. Planning hides
    // it at the catalog layer here; the per-turn harness filter strips
    // all mutating tools (pinned in features.rs), covering advanced too.
    let registrations = vec![
        registration(tools::EXEC_COMMAND)
            .with_description("Run command")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::COMPUTER_USE)
            .with_description("Drive the preview")
            .with_parameter_schema(empty_object_schema()),
    ];

    let catalog = SessionToolCatalog::rebuild_from_registrations(registrations);
    let base = || {
        SessionToolsConfig::full_public(
            SessionSurface::Interactive,
            CapabilityLevel::CodeSearch,
            ToolDocumentationMode::Full,
            ToolModelCapabilities::default(),
        )
    };
    assert_eq!(catalog.public_tool_names(base()), vec![tools::EXEC_COMMAND.to_string()]);
    assert_eq!(
        catalog.public_tool_names(base().with_tool_profile(ToolProfile::AdvancedVtCode)),
        vec![tools::EXEC_COMMAND.to_string(), tools::COMPUTER_USE.to_string()]
    );
    assert_eq!(catalog.public_tool_names(base().with_planning_active(true)), vec![tools::EXEC_COMMAND.to_string()]);
}

#[test]
fn default_profile_exposes_planning_tools_during_planning() {
    let registrations = vec![
        registration(tools::EXEC_COMMAND)
            .with_description("Run command")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::WRITE_STDIN)
            .with_description("Write stdin")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::APPLY_PATCH)
            .with_llm_visibility(false)
            .with_description("Apply patch")
            .with_parameter_schema(apply_patch_parameters())
            .with_behavior(ToolBehavior::apply_patch(ToolMutationModel::Mutating, false, true)),
        registration(tools::SEARCH_TOOLS)
            .with_description("Discover deferred tools")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::CODE_SEARCH)
            .with_description("Search code")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::READ_FILE)
            .with_description("Read file")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::LIST_FILES)
            .with_description("List files")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::GREP_FILE)
            .with_description("Grep file")
            .with_parameter_schema(empty_object_schema()),
        registration(tools::REQUEST_USER_INPUT)
            .with_description("Ask the user")
            .with_parameter_schema(empty_object_schema()),
    ];

    let catalog = SessionToolCatalog::rebuild_from_registrations(registrations);
    let normal_names = catalog.public_tool_names(SessionToolsConfig::full_public(
        SessionSurface::Interactive,
        CapabilityLevel::CodeSearch,
        ToolDocumentationMode::Full,
        ToolModelCapabilities::default(),
    ));
    assert_eq!(
        normal_names,
        vec![
            tools::EXEC_COMMAND.to_string(),
            tools::WRITE_STDIN.to_string(),
            tools::APPLY_PATCH.to_string(),
            tools::SEARCH_TOOLS.to_string(),
        ]
    );

    let planning_names = catalog.public_tool_names(
        SessionToolsConfig::full_public(
            SessionSurface::Interactive,
            CapabilityLevel::CodeSearch,
            ToolDocumentationMode::Full,
            ToolModelCapabilities::default(),
        )
        .with_planning_active(true),
    );

    // Planning must expose the full read-only inspection surface plus the
    // interview tool — never collapse to a bare `code_search` catalog
    // (turn_912/913 regression). The Interactive surface additionally
    // hides read_file/list_files (they stay reachable on AgentRunner);
    // interactive planners read files through exec_command per the
    // planning read-only notice.
    assert_eq!(
        planning_names,
        vec![
            tools::EXEC_COMMAND.to_string(),
            tools::CODE_SEARCH.to_string(),
            tools::GREP_FILE.to_string(),
            tools::REQUEST_USER_INPUT.to_string(),
        ]
    );

    let agent_runner_planning_names = catalog.public_tool_names(
        SessionToolsConfig::full_public(
            SessionSurface::AgentRunner,
            CapabilityLevel::CodeSearch,
            ToolDocumentationMode::Full,
            ToolModelCapabilities::default(),
        )
        .with_planning_active(true),
    );
    assert_eq!(
        agent_runner_planning_names,
        vec![
            tools::EXEC_COMMAND.to_string(),
            tools::CODE_SEARCH.to_string(),
            tools::READ_FILE.to_string(),
            tools::LIST_FILES.to_string(),
            tools::GREP_FILE.to_string(),
            tools::REQUEST_USER_INPUT.to_string(),
        ]
    );
}
/// Turn_912/913 end-to-end regression: compose the same three wire
/// filters the binary runloop applies (catalog profile+surface, primary
/// agent tool policy, permission advertisement) for the built-in plan
/// agent on the Interactive surface and assert the resulting planning
/// catalog. Before the fix this collapsed to `["code_search"]`.
#[test]
fn plan_agent_interactive_wire_catalog_survives_all_filters() {
    use crate::config::PermissionsConfig;
    use crate::permissions::{build_advertised_permission_requests, evaluate_effective_permissions};
    use crate::primary_agent::{ActivePrimaryAgent, primary_agent_allows_tool};

    // No `grep_file` registration: none exists in the builtin packs, so the
    // fixture mirrors production by omitting it (see the harness audit ledger).
    let registrations = [
        tools::EXEC_COMMAND,
        tools::CODE_SEARCH,
        tools::READ_FILE,
        tools::LIST_FILES,
        tools::REQUEST_USER_INPUT,
        tools::RECORD_DECISION,
        tools::TASK_TRACKER,
        tools::WEB_FETCH,
        tools::WEB_SEARCH,
        tools::APPLY_PATCH,
        tools::WRITE_FILE,
    ]
    .into_iter()
    .map(|name| {
        registration(name)
            .with_description("test tool")
            .with_parameter_schema(empty_object_schema())
    })
    .collect::<Vec<_>>();
    let catalog = SessionToolCatalog::rebuild_from_registrations(registrations);
    let names = catalog.public_tool_names(
        SessionToolsConfig::full_public(
            SessionSurface::Interactive,
            CapabilityLevel::CodeSearch,
            ToolDocumentationMode::Full,
            ToolModelCapabilities::default(),
        )
        .with_planning_active(true),
    );

    let agent = ActivePrimaryAgent::from_spec(&vtcode_config::builtin_plan_agent());
    let global = PermissionsConfig::default();
    let temp = tempfile::TempDir::new().expect("tempdir");
    let workspace = temp.path();
    let visible: Vec<String> = names
        .iter()
        .filter(|name| primary_agent_allows_tool(&agent, name))
        .filter(|name| {
            let requests = build_advertised_permission_requests(workspace, workspace, name);
            requests.is_empty()
                || requests.iter().any(|request| {
                    evaluate_effective_permissions(&global, &agent.permissions, workspace, workspace, request)
                        != crate::permissions::ResolvedPermissionDecision::Deny
                })
        })
        .cloned()
        .collect();

    assert_eq!(
        visible,
        vec![
            tools::EXEC_COMMAND.to_string(),
            tools::CODE_SEARCH.to_string(),
            tools::REQUEST_USER_INPUT.to_string(),
            tools::RECORD_DECISION.to_string(),
            tools::TASK_TRACKER.to_string(),
            tools::WEB_FETCH.to_string(),
            tools::WEB_SEARCH.to_string(),
        ],
        "plan agent Interactive wire catalog must keep read-only inspection, web research, interview, and tracker"
    );
}
#[test]
fn exec_command_schema_models_unix_tools_as_cmd_examples() {
    let registration = registration(tools::EXEC_COMMAND)
        .with_description("Run command")
        .with_parameter_schema(exec_command_parameters());
    let catalog = SessionToolCatalog::rebuild_from_registrations(vec![registration]);
    let entries = catalog.schema_entries(SessionToolsConfig::full_public(
        SessionSurface::AgentRunner,
        CapabilityLevel::CodeSearch,
        ToolDocumentationMode::Full,
        ToolModelCapabilities::default(),
    ));
    let entry = entries
        .iter()
        .find(|entry| entry.name == tools::EXEC_COMMAND)
        .expect("exec_command schema entry");
    let properties = &entry.parameters["properties"];

    assert_eq!(entry.parameters["required"], json!(["cmd"]));
    // The example commands live once in EXEC_COMMAND_DESCRIPTION; the
    // `cmd` property defers to the tool description instead of repeating
    // the list on every request.
    assert!(
        properties["cmd"]["description"]
            .as_str()
            .is_some_and(|text| text.contains("tool description lists covered tools"))
    );
    assert_eq!(properties["tty"]["type"], "boolean");
    for command in ["ls", "rg", "find", "cat", "sed", "awk"] {
        assert!(properties.get(command).is_none(), "{command} must not be modelled as a separate schema property");
    }
}

/// The Default operating profile names its core tools by hand. Parse them back
/// out of the rendered bullet so a catalog change that drops or gates one of
/// them fails here instead of leaving the prompt advertising a missing tool.
#[test]
fn default_operating_profile_core_tools_match_the_vtcode_catalog() {
    use crate::prompts::system::DEFAULT_OPERATING_PROFILE_DELTA;

    let core_line = DEFAULT_OPERATING_PROFILE_DELTA
        .lines()
        .find(|line| line.starts_with("- The core tools are "))
        .expect("operating profile should name its core tools");
    let (core_clause, planning_clause) = core_line
        .split_once(';')
        .expect("core tools bullet should separate the planning-only tool");
    let backticked = |text: &str| text.split('`').skip(1).step_by(2).map(str::to_owned).collect::<Vec<_>>();
    let core_tools = backticked(core_clause);
    let planning_tools = backticked(planning_clause);

    assert_eq!(core_tools, [tools::EXEC_COMMAND, tools::WRITE_STDIN, tools::APPLY_PATCH]);
    assert_eq!(planning_tools, [tools::CODE_SEARCH]);
    assert!(planning_clause.contains("becomes available in Planning workflow"));

    for tool in &core_tools {
        assert!(
            entries::profile_allows_tool(ToolProfile::VtCode, SessionSurface::Interactive, tool, false),
            "prompt names core tool {tool:?} that the VT Code profile does not expose"
        );
    }
    for tool in &planning_tools {
        assert!(
            !entries::profile_allows_tool(ToolProfile::VtCode, SessionSurface::Interactive, tool, false),
            "prompt says {tool:?} is planning-only, but it is exposed outside planning"
        );
        assert!(
            entries::profile_allows_tool(ToolProfile::VtCode, SessionSurface::Interactive, tool, true),
            "prompt says {tool:?} becomes available in planning, but planning does not expose it"
        );
    }
}

/// Planning visibility for `agent` belongs to the per-turn mode filter, not
/// the profile. Interactive sessions build their base catalog with
/// `planning_active = true` as a superset; a profile rule hiding `agent` there
/// removed it from every interactive turn (2026-12-09 regression).
#[tokio::test]
async fn agent_survives_the_planning_superset_and_planning_hides_it_per_turn() {
    use crate::core::agent::features::FeatureSet;

    for profile in [ToolProfile::VtCode, ToolProfile::AdvancedVtCode] {
        assert!(
            entries::profile_allows_tool(profile, SessionSurface::Interactive, tools::AGENT, false),
            "{profile:?} outside planning"
        );
        assert!(
            entries::profile_allows_tool(profile, SessionSurface::Interactive, tools::AGENT, true),
            "{profile:?} planning superset"
        );
    }
    assert!(
        !FeatureSet::tool_enabled_for_mode(tools::AGENT, true, true),
        "the non-stable planning filter hides agent"
    );
    assert!(FeatureSet::tool_enabled_for_mode(tools::AGENT, false, true), "execution mode offers agent");

    let temp = tempfile::TempDir::new().expect("tempdir");
    let registry = crate::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    let spawn = serde_json::json!({"action": "spawn", "agent_type": "explorer", "message": "look"});
    assert!(
        !registry.is_planning_active_allowed(tools::AGENT, &spawn),
        "the planning dispatch gate still rejects delegation"
    );
}
