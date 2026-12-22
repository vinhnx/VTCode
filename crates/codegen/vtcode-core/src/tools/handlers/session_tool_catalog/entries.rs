//! Tool-catalog entry behavior: capability inference, serialization-size
//! estimates, and per-entry deferral/allowance classification.

use super::*;

pub(super) fn serialized_schema_token_estimate(name: &str, description: &str, parameters: &Value) -> usize {
    serde_json::to_string(&json!({
        "name": name,
        "description": description,
        "parameters": parameters,
    }))
    .map(|serialized| heuristic_tokens_from_byte_len(serialized.len()))
    .unwrap_or(0)
}

impl ToolCatalogEntry {
    pub(super) fn from_registration(registration: &ToolRegistration) -> Option<Self> {
        let metadata = registration.metadata();
        let description = metadata.description()?.to_string();
        let kind = registration_catalog_kind(registration);
        let source = registration_catalog_source(registration, kind);
        let parameters = with_max_output_tokens_parameter(metadata.parameter_schema().cloned().unwrap_or_else(|| {
            json!({
                "type": "object",
                "properties": {},
                "additionalProperties": true
            })
        }));
        // `output_fields` advertisement is charged once per tool on schemas
        // the model sees every turn, so builtins (the always-eager first
        // request envelope) omit it — runtime guidance names the field and
        // the host parses it on every tool regardless. MCP/dynamic schemas
        // are deferred until expanded, so advertising there costs nothing
        // until the tool is loaded.
        let parameters = if source == ToolCatalogSource::Builtin {
            parameters
        } else {
            with_output_fields_parameter(parameters)
        };
        let default_permission = metadata.default_permission().unwrap_or(ToolPolicy::Prompt);
        let supports_parallel_tool_calls = registration_supports_parallel_tool_calls(registration);
        let aliases = metadata.aliases().to_vec();

        if matches!(kind, CatalogToolKind::ApplyPatch) {
            let public_name = tools::APPLY_PATCH.to_string();
            return Some(Self::new(
                public_name,
                registration.name().to_string(),
                description,
                parameters,
                aliases,
                registration.capability(),
                default_permission,
                supports_parallel_tool_calls,
                source,
                kind,
            ));
        }

        if registration.name().starts_with("mcp::") {
            let public_name = aliases
                .iter()
                .find(|alias| alias.starts_with(MCP_QUALIFIED_TOOL_PREFIX))
                .cloned()
                .or_else(|| aliases.first().cloned())?;
            let mut entry = Self::new(
                public_name,
                registration.name().to_string(),
                description,
                parameters,
                aliases,
                registration.capability(),
                default_permission,
                supports_parallel_tool_calls,
                source,
                kind,
            );
            // MCP tool descriptions from external servers can be arbitrarily
            // long. Cap them to prevent token inflation.
            entry.max_description_length = Some(MCP_TOOL_DESCRIPTION_MAX_LEN);
            if let Some((server, _tool)) = parse_canonical_mcp_tool_name(registration.name()) {
                let namespace_description = metadata
                    .server_hint()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Tools provided by MCP server '{server}'"));
                entry.namespace = Some(ToolNamespace {
                    name: server.to_string(),
                    description: namespace_description,
                });
            }
            return Some(entry);
        }

        if !registration.expose_in_llm() {
            return None;
        }

        Some(Self::new(
            registration.name().to_string(),
            registration.name().to_string(),
            description,
            parameters,
            aliases,
            registration.capability(),
            default_permission,
            supports_parallel_tool_calls,
            source,
            kind,
        ))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Intentional compatibility, platform, test, or API-shape suppression."
    )]
    pub(super) fn new(
        public_name: String,
        registration_name: String,
        description: String,
        parameters: Value,
        aliases: Vec<String>,
        capability: CapabilityLevel,
        default_permission: ToolPolicy,
        supports_parallel_tool_calls: bool,
        source: ToolCatalogSource,
        kind: CatalogToolKind,
    ) -> Self {
        let configured_spec = ConfiguredToolSpec::new(
            ToolSpec::Function(ResponsesApiTool {
                name: public_name.clone(),
                description: description.clone(),
                strict: false,
                parameters: parse_tool_input_schema(&parameters),
            }),
            supports_parallel_tool_calls,
        );

        Self {
            public_name,
            registration_name,
            description,
            parameters,
            aliases,
            capability,
            default_permission,
            supports_parallel_tool_calls,
            source,
            kind,
            configured_spec,
            max_description_length: None,
            namespace: None,
        }
    }

    pub(super) fn is_visible(&self, config: &SessionToolsConfig) -> bool {
        if self.capability > config.capability_level {
            return false;
        }

        if !profile_allows_tool(config.tool_profile, config.surface, self.public_name.as_str(), config.planning_active)
        {
            return false;
        }

        if !surface_allows_tool(config.surface, self.public_name.as_str()) {
            return false;
        }

        match self.public_name.as_str() {
            tools::MEMORY => config.anthropic_native_memory_enabled,
            tools::REQUEST_USER_INPUT => config.request_user_input_enabled,
            _ => true,
        }
    }
}

pub(super) fn profile_allows_tool(
    profile: ToolProfile,
    surface: SessionSurface,
    tool_name: &str,
    planning_active: bool,
) -> bool {
    // `agent` mirrors `matrix`: both are control-plane tools whose real
    // availability gate is controller attachment (the registry strips them
    // when no controller exists), not the baseline profile. Planning
    // visibility is not decided here: interactive sessions build their base
    // catalog as a planning-inclusive superset, so hiding a tool here removes
    // it from every turn. The per-turn mode filter
    // (`FeatureSet::tool_enabled_for_mode`) and the planning dispatch gate
    // own planning behaviour.
    if tool_name == tools::MATRIX || tool_name == tools::AGENT {
        return true;
    }
    match profile {
        // Planning keeps every read-only inspection surface plus the
        // interview tool. A `code_search`-only catalog (turn_912/913) forced
        // planners to answer basic "read this file / list this directory"
        // questions with repeated fuzzy searches. `web_fetch`/`web_search`
        // are read-only inspection of public docs and already carry SSRF,
        // HTTPS, domain, and approval guards, so research prompts do not
        // strand planners with an unusable `curl` (curl/wget are hard-blocked
        // by command safety). Mutating tools stay excluded; the planning
        // dispatch gate also hard-blocks mutations.
        ToolProfile::VtCode if planning_active => matches!(
            tool_name,
            tools::EXEC_COMMAND
                | tools::READ_FILE
                | tools::LIST_FILES
                | tools::GREP_FILE
                | tools::CODE_SEARCH
                | tools::WEB_FETCH
                | tools::WEB_SEARCH
                | tools::REQUEST_USER_INPUT
                | tools::RECORD_DECISION
                | tools::TASK_TRACKER
        ),
        ToolProfile::VtCode => {
            // Subagents run on the AgentRunner surface outside planning and
            // have no `exec_command` in their read-only toolset. Without the
            // file-read surface, a "read this file/range" task can only be
            // answered with repeated searches (the explorer loop failure).
            // The Interactive surface keeps the exec_command-only read path.
            let agent_runner_read_surface =
                surface == SessionSurface::AgentRunner && matches!(tool_name, tools::READ_FILE | tools::LIST_FILES);
            matches!(
                tool_name,
                tools::EXEC_COMMAND
                    | tools::WRITE_STDIN
                    | tools::APPLY_PATCH
                    | tools::SEARCH_TOOLS
                    | tools::RECORD_DECISION
                    | tools::MESSAGE_USER
            ) || agent_runner_read_surface
        }
        ToolProfile::AdvancedVtCode => !matches!(
            tool_name,
            tools::UNIFIED_EXEC
                | tools::UNIFIED_FILE
                | tools::UNIFIED_SEARCH
                | tools::LIST_FILES
                | tools::READ_FILE
                | tools::WRITE_FILE
                | tools::EDIT_FILE
                | tools::CREATE_FILE
                | tools::DELETE_FILE
                | tools::MOVE_FILE
                | tools::COPY_FILE
                | tools::SEARCH_REPLACE
                | tools::FILE_OP
        ),
    }
}

pub(super) fn registration_catalog_source(registration: &ToolRegistration, kind: CatalogToolKind) -> ToolCatalogSource {
    if matches!(kind, CatalogToolKind::ApplyPatch) {
        return ToolCatalogSource::Builtin;
    }

    registration.catalog_source()
}

pub(super) fn should_defer_tool_loading(entry: &ToolCatalogEntry, config: &SessionToolsConfig) -> bool {
    if !config.deferred_tool_policy.is_enabled() {
        return false;
    }

    if config.deferred_tool_policy.keeps_entry_available(entry) || is_core_tool_entry(entry, config) {
        return false;
    }

    if config.deferred_tool_policy.is_client_local() {
        return matches!(
            entry.source,
            ToolCatalogSource::Builtin | ToolCatalogSource::Mcp | ToolCatalogSource::Dynamic
        );
    }

    matches!(entry.source, ToolCatalogSource::Builtin | ToolCatalogSource::Mcp | ToolCatalogSource::Dynamic)
}

pub(super) fn is_core_tool_entry(entry: &ToolCatalogEntry, config: &SessionToolsConfig) -> bool {
    // `entry.public_name` is always the canonical registration name, never an
    // alias (spawn_agent/spawn_background_subprocess/send_input/wait_agent/
    // resume_agent/close_agent all route to the single `agent` registration),
    // so only the canonical name needs to be matched here.
    //
    // Always-eager set is the Codex baseline plus structured search and web
    // research (HarnessTax lean defaults, revised 2026-09-28): `exec_command`,
    // `write_stdin`, `search_tools`, `apply_patch` in its supported representation,
    // `code_search`, `web_fetch`, and `web_search`. (`grep_file` keeps a match
    // arm below as defense-in-depth but has no builtin registration, so it is
    // never eager in practice.) Session data showed deferred structured search
    // is worse for cost than the extra schema tokens — models shell out via
    // `rg`/`git` and feed huge outputs into the prompt. The same applies to web
    // research: session-20261127 showed a model emit `default.web_fetch` with
    // empty arguments because the schema was deferred and discovery was off
    // the wire, then burn the turn in preflight recovery.
    match entry.public_name.as_str() {
        tools::EXEC_COMMAND
        | tools::WRITE_STDIN
        | tools::SEARCH_TOOLS
        | tools::CODE_SEARCH
        | tools::WEB_FETCH
        | tools::WEB_SEARCH
        | tools::GREP_FILE | tools::COMPUTER_USE // Eager: routing text steers preview tasks here.
        // The user-facing conversation channel: a deferred schema would push
        // the model back to unstructured commentary for every answer.
        | tools::MESSAGE_USER => true,
        // The read-only plan agent lists `record_decision` but has no
        // discovery path, so keep it eager only while planning. Outside
        // planning hosted policies may still defer it to save tokens.
        tools::RECORD_DECISION if config.planning_active => true,
        // Planning keeps its read-only inspection surface on the wire even
        // when MCP tools force deferral. Structured search (code_search) is
        // always-eager above; read_file/list_files stay planning-only.
        tools::READ_FILE | tools::LIST_FILES if config.planning_active => true,
        tools::MCP_SEARCH_TOOLS | tools::MCP_GET_TOOL_DETAILS | tools::MCP_LIST_SERVERS => {
            config.deferred_tool_policy.is_client_local()
        }
        tools::MEMORY => config.anthropic_native_memory_enabled,
        tools::REQUEST_USER_INPUT => config.request_user_input_enabled,
        tools::APPLY_PATCH => true,
        // Workflow-coordination control-plane tools (`task_tracker`,
        // `start_planning`, `matrix`, `agent`) stay directly callable in every
        // mode: they bypass the full-auto allow-list, so they always land in
        // the native `allowed_tools` tool_choice, and deferring one outside
        // planning made OpenAI reject that reference with 400 "Tool choice
        // 'task_tracker' not found in 'tools'". Derived from the shared list
        // so a new exemption can never reintroduce that failure.
        name if tools::is_workflow_coordination_tool(name) => true,
        _ => false,
    }
}

pub(super) fn surface_allows_tool(surface: SessionSurface, tool_name: &str) -> bool {
    match surface {
        SessionSurface::Interactive => !matches!(tool_name, tools::READ_FILE | tools::LIST_FILES),
        SessionSurface::AgentRunner => true,
        SessionSurface::Acp => {
            matches!(tool_name, tools::EXEC_COMMAND | tools::WRITE_STDIN | tools::APPLY_PATCH | tools::CODE_SEARCH)
        }
    }
}

pub(super) fn registration_catalog_kind(registration: &ToolRegistration) -> CatalogToolKind {
    registration
        .metadata()
        .behavior()
        .map(|behavior| match behavior.surface_kind {
            ToolSurfaceKind::Function => CatalogToolKind::Function,
            ToolSurfaceKind::ApplyPatch => CatalogToolKind::ApplyPatch,
        })
        .unwrap_or(CatalogToolKind::Function)
}

pub(super) fn registration_supports_parallel_tool_calls(registration: &ToolRegistration) -> bool {
    if let Some(behavior) = registration.metadata().behavior() {
        return behavior.supports_parallel_calls;
    }

    match registration.handler() {
        RegistryToolHandler::TraitObject(tool) => tool.is_parallel_safe(),
        RegistryToolHandler::RegistryFn(_) => false,
    }
}
