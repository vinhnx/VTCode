use super::*;

#[test]
fn task_tracker_stays_visible_outside_planning_workflow() {
    let registration = registration(tools::TASK_TRACKER)
        .with_description("Track plan tasks")
        .with_parameter_schema(empty_object_schema());

    let catalog = SessionToolCatalog::rebuild_from_registrations(vec![registration]);
    let names = catalog.public_tool_names(SessionToolsConfig {
        surface: SessionSurface::Interactive,
        capability_level: CapabilityLevel::CodeSearch,
        documentation_mode: ToolDocumentationMode::Full,
        planning_active: false,
        request_user_input_enabled: true,
        model_capabilities: ToolModelCapabilities::default(),
        deferred_tool_policy: DeferredToolPolicy::default(),
        anthropic_native_memory_enabled: false,
        tool_profile: ToolProfile::AdvancedVtCode,
        computer_use_enabled: false,
    });

    assert_eq!(names, vec![tools::TASK_TRACKER.to_string()]);
}
#[test]
fn web_research_tools_are_visible_in_planning_and_eager_under_deferral() {
    let web_fetch = registration(tools::WEB_FETCH)
        .with_description("Fetch a URL")
        .with_parameter_schema(empty_object_schema());
    let web_search = registration(tools::WEB_SEARCH)
        .with_description("Search the web")
        .with_parameter_schema(empty_object_schema());
    let catalog = SessionToolCatalog::rebuild_from_registrations(vec![web_fetch, web_search]);

    let planning_config = SessionToolsConfig::full_public(
        SessionSurface::AgentRunner,
        CapabilityLevel::CodeSearch,
        ToolDocumentationMode::Full,
        ToolModelCapabilities::default(),
    )
    .with_planning_active(true)
    .with_deferred_tool_policy(DeferredToolPolicy::client_local(Vec::new()));

    let planning_names = catalog.public_tool_names(planning_config.clone());
    for name in [tools::WEB_FETCH, tools::WEB_SEARCH] {
        assert!(planning_names.contains(&name.to_string()), "{name} must be visible while planning");
        let definition = catalog
            .model_tools(planning_config.clone())
            .into_iter()
            .find(|tool| tool.function_name() == name)
            .unwrap_or_else(|| panic!("missing planning definition for {name}"));
        assert_eq!(definition.defer_loading, None, "{name} must stay on the wire while planning");
    }

    // Outside planning the schemas must also stay on the wire: a deferred
    // web tool without a discovery path drove empty `{}` calls and blocked
    // turns in session-20261127.
    let exec_config = SessionToolsConfig::full_public(
        SessionSurface::AgentRunner,
        CapabilityLevel::CodeSearch,
        ToolDocumentationMode::Full,
        ToolModelCapabilities::default(),
    )
    .with_deferred_tool_policy(DeferredToolPolicy::client_local(Vec::new()));
    for definition in catalog.model_tools(exec_config) {
        assert_eq!(definition.defer_loading, None, "{} must stay eager outside planning", definition.function_name());
    }
}

#[test]
fn advanced_profile_planning_keeps_research_and_control_plane_tools() {
    let names = [
        tools::EXEC_COMMAND,
        tools::CODE_SEARCH,
        tools::WEB_FETCH,
        tools::WEB_SEARCH,
        tools::TASK_TRACKER,
        tools::RECORD_DECISION,
        tools::REQUEST_USER_INPUT,
        tools::APPLY_PATCH,
    ];
    let catalog = SessionToolCatalog::rebuild_from_registrations(
        names
            .into_iter()
            .map(|name| {
                registration(name)
                    .with_description("test tool")
                    .with_parameter_schema(empty_object_schema())
            })
            .collect(),
    );
    let config = SessionToolsConfig::full_public(
        SessionSurface::AgentRunner,
        CapabilityLevel::CodeSearch,
        ToolDocumentationMode::Full,
        ToolModelCapabilities::default(),
    )
    .with_tool_profile(ToolProfile::AdvancedVtCode)
    .with_planning_active(true);
    let visible = catalog.public_tool_names(config);
    for tool in [
        tools::WEB_FETCH,
        tools::WEB_SEARCH,
        tools::TASK_TRACKER,
        tools::RECORD_DECISION,
    ] {
        assert!(visible.contains(&tool.to_string()), "{tool} must stay visible in AdvancedVtCode planning");
    }
    // Catalog visibility is not execution admission: the planning dispatch
    // gate hard-blocks mutating tools even when AdvancedVtCode keeps them on
    // the wire (see `planning_workflow.rs` registry tests).
}

#[test]
fn memory_tool_is_hidden_unless_anthropic_native_memory_is_enabled() {
    let registration = registration(tools::MEMORY)
        .with_description("Native memory")
        .with_parameter_schema(empty_object_schema());
    let catalog = SessionToolCatalog::rebuild_from_registrations(vec![registration]);

    let hidden = catalog.public_tool_names(SessionToolsConfig::full_public(
        SessionSurface::Interactive,
        CapabilityLevel::CodeSearch,
        ToolDocumentationMode::Full,
        ToolModelCapabilities::default(),
    ));
    assert!(hidden.is_empty());

    let visible = catalog.public_tool_names(
        SessionToolsConfig::full_public(
            SessionSurface::Interactive,
            CapabilityLevel::CodeSearch,
            ToolDocumentationMode::Full,
            ToolModelCapabilities::default(),
        )
        .with_tool_profile(ToolProfile::AdvancedVtCode)
        .with_anthropic_native_memory_enabled(true),
    );
    assert_eq!(visible, vec![tools::MEMORY.to_string()]);
}
#[test]
fn memory_tool_uses_anthropic_native_definition_when_visible() {
    let registration = registration(tools::MEMORY)
        .with_description("Native memory")
        .with_parameter_schema(empty_object_schema());
    let catalog = SessionToolCatalog::rebuild_from_registrations(vec![registration]);

    let definitions = catalog.model_tools(
        SessionToolsConfig::full_public(
            SessionSurface::Interactive,
            CapabilityLevel::CodeSearch,
            ToolDocumentationMode::Full,
            ToolModelCapabilities::default(),
        )
        .with_tool_profile(ToolProfile::AdvancedVtCode)
        .with_anthropic_native_memory_enabled(true),
    );

    assert_eq!(definitions.len(), 1);
    assert_eq!(definitions[0].tool_type, "memory_20250818");
    assert_eq!(definitions[0].function_name(), tools::MEMORY);
}
#[test]
fn apply_patch_uses_special_tool_when_supported() {
    let registration = registration(tools::APPLY_PATCH)
        .with_llm_visibility(false)
        .with_description("Apply patch")
        .with_parameter_schema(apply_patch_parameters())
        .with_behavior(ToolBehavior::apply_patch(ToolMutationModel::Mutating, false, true));

    let catalog = SessionToolCatalog::rebuild_from_registrations(vec![registration]);
    let tools = catalog.model_tools(SessionToolsConfig::full_public(
        SessionSurface::Interactive,
        CapabilityLevel::CodeSearch,
        ToolDocumentationMode::Full,
        ToolModelCapabilities { supports_apply_patch_tool: true },
    ));

    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].tool_type, "apply_patch");
}
#[test]
fn apply_patch_falls_back_to_function_tool_when_unsupported() {
    let registration = registration(tools::APPLY_PATCH)
        .with_llm_visibility(false)
        .with_description("Apply patch")
        .with_parameter_schema(apply_patch_parameters())
        .with_behavior(ToolBehavior::apply_patch(ToolMutationModel::Mutating, false, true));

    let catalog = SessionToolCatalog::rebuild_from_registrations(vec![registration]);
    let tools = catalog.model_tools(SessionToolsConfig::full_public(
        SessionSurface::Interactive,
        CapabilityLevel::CodeSearch,
        ToolDocumentationMode::Full,
        ToolModelCapabilities::default(),
    ));

    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].tool_type, "function");
}
#[test]
fn apply_patch_stays_eager_for_json_and_native_models_under_deferral() {
    let patch = registration(tools::APPLY_PATCH)
        .with_llm_visibility(false)
        .with_description("Apply patch")
        .with_parameter_schema(apply_patch_parameters())
        .with_behavior(ToolBehavior::apply_patch(ToolMutationModel::Mutating, false, true));
    let catalog = SessionToolCatalog::rebuild_from_registrations(vec![patch]);
    for native in [false, true] {
        for policy in [
            DeferredToolPolicy::client_local(Vec::new()),
            DeferredToolPolicy::anthropic(ToolSearchAlgorithm::Regex, Vec::new()),
        ] {
            let config = SessionToolsConfig::full_public(
                SessionSurface::AgentRunner,
                CapabilityLevel::CodeSearch,
                ToolDocumentationMode::Full,
                ToolModelCapabilities { supports_apply_patch_tool: native },
            )
            .with_deferred_tool_policy(policy);
            let definitions = catalog.model_tools(config.clone());
            let patch = definitions
                .iter()
                .find(|tool| tool.function_name() == tools::APPLY_PATCH)
                .expect("patch stays available");
            assert_eq!(patch.defer_loading, None);
            assert_eq!(patch.tool_type, if native { "apply_patch" } else { "function" });
            assert!(
                !catalog
                    .model_tools(config.with_planning_active(true))
                    .iter()
                    .any(|tool| tool.function_name() == tools::APPLY_PATCH)
            );
        }
    }
}
#[test]
fn only_the_read_only_child_surface_exposes_read_tools() {
    let read_file = registration(tools::READ_FILE)
        .with_description("Read file contents in chunks")
        .with_parameter_schema(empty_object_schema());
    let list_files = registration(tools::LIST_FILES)
        .with_description("List files with pagination")
        .with_parameter_schema(list_files_parameters());
    let catalog = SessionToolCatalog::rebuild_from_registrations(vec![read_file, list_files]);

    // A read-only child has no `exec_command`: without the file-read surface,
    // a "read this file/range" task can only be answered with repeated
    // searches (the explorer loop failure). Every other surface reads through
    // `exec_command` and must not get near-duplicates of it.
    for profile in [ToolProfile::VtCode, ToolProfile::AdvancedVtCode] {
        for (surface, offered) in [
            (SessionSurface::Interactive, false),
            (SessionSurface::AgentRunner, false),
            (SessionSurface::Acp, false),
            (SessionSurface::ReadOnlyChild, true),
        ] {
            let names = catalog.public_tool_names(
                SessionToolsConfig::full_public(
                    surface,
                    CapabilityLevel::CodeSearch,
                    ToolDocumentationMode::Full,
                    ToolModelCapabilities::default(),
                )
                .with_tool_profile(profile),
            );
            for tool in [tools::READ_FILE, tools::LIST_FILES] {
                assert_eq!(names.iter().any(|name| name == tool), offered, "{tool} on {surface:?} in {profile:?}");
            }
        }
    }
}
#[test]
fn parallel_support_comes_from_behavior_metadata() {
    let registration = registration("parallel_catalog_tool")
        .with_description("parallel-safe test tool")
        .with_parameter_schema(empty_object_schema())
        .with_behavior(ToolBehavior::function(ToolMutationModel::ReadOnly, true, false));

    let catalog = SessionToolCatalog::rebuild_from_registrations(vec![registration]);
    assert_eq!(catalog.entries().len(), 1);
    assert!(catalog.entries()[0].supports_parallel_tool_calls);
}
