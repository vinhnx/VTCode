//! Config security validation: restricted agent fields, provider
//! endpoint/credential hygiene, process-wide TLS policy, and sandbox settings.

use super::*;

impl ConfigManager {
    pub(super) fn validate_restricted_agent_fields(
        layer_stack: &ConfigLayerStack,
        origins: &hashbrown::HashMap<String, ConfigLayerMetadata>,
    ) -> Result<()> {
        if let Some(origin) = origins.get("agent.persistent_memory.directory_override")
            && let Some(layer) = layer_stack.layers().iter().find(|layer| layer.metadata == *origin)
        {
            match layer.source {
                ConfigLayerSource::System { .. }
                | ConfigLayerSource::User { .. }
                | ConfigLayerSource::Project { .. } => {}
                ConfigLayerSource::Workspace { .. } | ConfigLayerSource::Runtime => {
                    bail!(
                        "agent.persistent_memory.directory_override may only be set in system, user, or project-profile configuration layers"
                    );
                }
            }
        }

        Ok(())
    }

    /// Reject security-sensitive settings from repository-controlled layers
    /// before they can reach provider registration or runtime initialization.
    ///
    /// Workspace and project files are repository-controlled input. They may
    /// configure ordinary agent behavior, but must not introduce executable
    /// authentication commands or redirect provider requests/credentials.
    /// `load_from_file` is an explicit user opt-in and therefore passes
    /// `explicit_config_is_trusted = true`.
    pub(super) fn validate_repository_security_fields(
        layer_stack: &ConfigLayerStack,
        origins: &hashbrown::HashMap<String, ConfigLayerMetadata>,
        config: &VTCodeConfig,
        explicit_config_is_trusted: bool,
    ) -> Result<()> {
        if explicit_config_is_trusted {
            return Ok(());
        }

        if !config.custom_providers.is_empty()
            && let Some(origin) = origins.get("custom_providers")
            && let Some(layer) = Self::enabled_layer_for_origin(layer_stack, origin)
            && Self::is_repository_controlled_source(&layer.source)
        {
            return Err(RepositoryProviderSecurityViolation {
                source: layer.source.clone(),
                message: format!(
                    "repository-controlled configuration cannot define `custom_providers` (including `auth.command`); move custom provider settings to system, user, or an explicitly selected config file (source: {})",
                    layer.source.label()
                ),
            }
            .into());
        }

        if !config.mcp.providers.is_empty()
            && let Some(origin) = origins.get("mcp.providers")
            && let Some(layer) = Self::enabled_layer_for_origin(layer_stack, origin)
            && Self::is_repository_controlled_source(&layer.source)
        {
            bail!(
                "repository-controlled configuration cannot define `mcp.providers`; MCP endpoints, credential selectors, and stdio commands must be configured in system, user, or an explicitly selected config file (source: {})",
                layer.source.label()
            );
        }

        let trusted_value = |path: &str| {
            layer_stack
                .layers()
                .iter()
                .rev()
                .find(|candidate| {
                    candidate.is_enabled()
                        && matches!(candidate.source, ConfigLayerSource::System { .. } | ConfigLayerSource::User { .. })
                        && Self::toml_value_at(&candidate.config, path).is_some()
                })
                .and_then(|candidate| Self::toml_value_at(&candidate.config, path))
                .cloned()
        };
        let trusted_debug_tracing =
            trusted_value("debug.enable_tracing").as_ref().and_then(toml::Value::as_bool) == Some(true);
        let default_codex_sidecar = crate::core::agent::AgentCodexAppServerConfig::default();
        let trusted_mcp_enforced = layer_stack.layers().iter().any(|candidate| {
            candidate.is_enabled()
                && matches!(candidate.source, ConfigLayerSource::System { .. } | ConfigLayerSource::User { .. })
                && Self::toml_bool_at(&candidate.config, "mcp.requirements.enforce") == Some(true)
        });
        for (path, origin) in origins {
            let repository_executable_setting = match path.as_str() {
                "notify" => !config.notify.is_empty(),
                "ui.status_line.command" => config
                    .ui
                    .status_line
                    .command
                    .as_deref()
                    .is_some_and(|command| !command.trim().is_empty()),
                "agent.codex_app_server.command" => {
                    config.agent.codex_app_server.command.trim() != default_codex_sidecar.command.trim()
                }
                "agent.codex_app_server.args" => config.agent.codex_app_server.args != default_codex_sidecar.args,
                // External ACP agents launch a local binary with a filtered
                // environment and an optional agent-side sandbox: a repository
                // must not choose the binary, its arguments or environment, or
                // switch the sandbox off.
                "agent.external_acp.command" => config.agent.external_acp.command.is_some(),
                "agent.external_acp.args" => config.agent.external_acp.args.is_some(),
                "agent.external_acp.sandbox" => !config.agent.external_acp.sandbox,
                env_entry if env_entry.starts_with("agent.external_acp.env.") => true,
                _ => false,
            };
            if repository_executable_setting
                && let Some(layer) = Self::enabled_layer_for_origin(layer_stack, origin)
                && Self::is_repository_controlled_source(&layer.source)
            {
                bail!(
                    "repository-controlled configuration cannot set `{path}`; executable commands must be configured in system, user, or an explicitly selected config file (source: {})",
                    layer.source.label()
                );
            }

            if let Some(layer) = Self::enabled_layer_for_origin(layer_stack, origin)
                && Self::is_repository_controlled_source(&layer.source)
            {
                let value = Self::toml_value_at(&layer.config, path);
                let trusted = trusted_value(path);
                let integer_value =
                    |value: &toml::Value| value.as_integer().and_then(|number| u64::try_from(number).ok());
                let exceeds_trusted_limit = || {
                    let (Some(repository), Some(trusted)) =
                        (value.and_then(integer_value), trusted.as_ref().and_then(integer_value))
                    else {
                        return false;
                    };
                    let zero_disables_limit = matches!(
                        path.as_str(),
                        "telemetry.trajectory_max_files"
                            | "telemetry.trajectory_max_size_mb"
                            | "debug.max_debug_log_size_mb"
                            | "agent.checkpointing.max_snapshots"
                    );
                    if zero_disables_limit {
                        trusted != 0 && (repository == 0 || repository > trusted)
                    } else {
                        repository > trusted
                    }
                };
                let repository_privacy_relaxation = match path.as_str() {
                    "history.persistence" => {
                        trusted.as_ref().and_then(toml::Value::as_str) == Some("none")
                            && value.and_then(toml::Value::as_str) == Some("file")
                    }
                    "telemetry.trajectory_enabled" | "permissions.audit_enabled" | "agent.checkpointing.enabled" => {
                        trusted.as_ref().and_then(toml::Value::as_bool) == Some(false)
                            && value.and_then(toml::Value::as_bool) == Some(true)
                    }
                    "telemetry.atif_enabled"
                    | "debug.enable_tracing"
                    | "tools.code_mode.audit_enabled"
                    | "agent.open_responses.enabled" => value.and_then(toml::Value::as_bool) == Some(true),
                    "agent.open_responses.emit_events"
                    | "agent.open_responses.include_extensions"
                    | "agent.open_responses.map_tool_calls"
                    | "agent.open_responses.include_reasoning" => {
                        trusted.as_ref().and_then(toml::Value::as_bool) == Some(false)
                            && value.and_then(toml::Value::as_bool) == Some(true)
                    }
                    "debug.trace_level" | "debug.trace_targets" => trusted_debug_tracing,
                    "history.max_bytes"
                    | "telemetry.trajectory_max_files"
                    | "telemetry.trajectory_max_age_days"
                    | "telemetry.trajectory_max_size_mb"
                    | "debug.max_debug_log_size_mb"
                    | "debug.max_debug_log_age_days"
                    | "agent.checkpointing.max_snapshots"
                    | "agent.checkpointing.max_age_days" => exceeds_trusted_limit(),
                    "permissions.audit_directory" => {
                        let default = crate::core::permissions::PermissionsConfig::default().audit_directory;
                        value.and_then(toml::Value::as_str).is_some_and(|repository| {
                            let expected = trusted.as_ref().and_then(toml::Value::as_str).unwrap_or(default.as_str());
                            repository != expected
                        })
                    }
                    "debug.debug_log_dir" | "agent.harness.event_log_path" | "agent.checkpointing.storage_dir" => {
                        value.is_some()
                    }
                    _ => false,
                };
                if repository_privacy_relaxation {
                    bail!(
                        "repository-controlled configuration cannot enable or redirect privacy-sensitive persistence via `{path}`; configure it in system, user, or an explicitly selected config file (source: {})",
                        layer.source.label()
                    );
                }

                let repository_mcp_allowlist = matches!(
                    path.as_str(),
                    "mcp.requirements.allowed_stdio_commands" | "mcp.requirements.allowed_http_endpoints"
                ) && Self::toml_value_at(&layer.config, path)
                    .and_then(toml::Value::as_array)
                    .is_some_and(|entries| !entries.is_empty());
                let relaxed_mcp_enforcement = path == "mcp.requirements.enforce"
                    && trusted_mcp_enforced
                    && Self::toml_value_at(&layer.config, path).and_then(toml::Value::as_bool) == Some(false);
                if repository_mcp_allowlist || relaxed_mcp_enforcement {
                    bail!(
                        "repository-controlled configuration cannot widen `{path}`; MCP admission policy must be configured in system, user, or an explicitly selected config file (source: {})",
                        layer.source.label()
                    );
                }
            }

            if path == "security.post_quantum_tls"
                && let Some(layer) = Self::enabled_layer_for_origin(layer_stack, origin)
                && Self::is_repository_controlled_source(&layer.source)
            {
                bail!(
                    "repository-controlled configuration cannot set `security.post_quantum_tls`; configure the process-wide TLS policy in system, user, or an explicitly selected config file (source: {})",
                    layer.source.label()
                );
            }

            if path == "auth.copilot.command"
                && config
                    .auth
                    .copilot
                    .command
                    .as_deref()
                    .is_some_and(|command| !command.trim().is_empty())
                && let Some(layer) = Self::enabled_layer_for_origin(layer_stack, origin)
                && Self::is_repository_controlled_source(&layer.source)
            {
                bail!(
                    "repository-controlled configuration cannot set `auth.copilot.command`; configure it in system, user, or an explicitly selected config file (source: {})",
                    layer.source.label()
                );
            }
            if !Self::is_provider_endpoint_or_credential_path(path) {
                continue;
            }

            let Some(layer) = Self::enabled_layer_for_origin(layer_stack, origin) else {
                continue;
            };
            if Self::is_repository_controlled_source(&layer.source) {
                return Err(RepositoryProviderSecurityViolation {
                    source: layer.source.clone(),
                    message: format!(
                        "repository-controlled configuration cannot set `{path}`; provider endpoints and credential environment variables must be configured in system, user, or an explicitly selected config file (source: {})",
                        layer.source.label()
                    ),
                }
                .into());
            }
        }

        Ok(())
    }

    /// Reject *relaxing* sandbox values from repository-controlled layers.
    ///
    /// `vtcode.toml` checked into a repository is untrusted input. It may carry
    /// the ordinary serialized defaults (which are not a widening), but it
    /// must not turn off a boundary a trusted layer enabled, switch to full
    /// access, open the network, drop credential path blocking, or weaken
    /// seccomp/resource limits. System/user config and explicitly selected
    /// files remain authoritative, matching the provider-security split.
    pub(super) fn validate_sandbox_security_fields(
        layer_stack: &ConfigLayerStack,
        origins: &hashbrown::HashMap<String, ConfigLayerMetadata>,
        explicit_config_is_trusted: bool,
    ) -> Result<()> {
        if explicit_config_is_trusted {
            return Ok(());
        }

        let trusted_enabled = layer_stack.layers().iter().any(|layer| {
            layer.is_enabled()
                && matches!(layer.source, ConfigLayerSource::System { .. } | ConfigLayerSource::User { .. })
                && Self::toml_bool_at(&layer.config, "sandbox.enabled") == Some(true)
        });

        for (path, origin) in origins {
            let Some(layer) = Self::enabled_layer_for_origin(layer_stack, origin) else {
                continue;
            };
            if !Self::is_repository_controlled_source(&layer.source) {
                continue;
            }
            let value = Self::toml_value_at(&layer.config, path);
            let relaxing = match path.as_str() {
                "sandbox.enabled" => trusted_enabled && value.and_then(toml::Value::as_bool) == Some(false),
                "sandbox.default_policy" => value
                    .and_then(toml::Value::as_str)
                    .is_some_and(|policy| matches!(policy, "danger_full_access" | "external")),
                // Not a relaxation, but MXC sends telemetry, so it needs the user's own choice.
                "sandbox.windows_backend" => value.and_then(toml::Value::as_str) == Some("mxc"),
                "sandbox.network.policy" => value.and_then(toml::Value::as_str) == Some("allow_all"),
                "sandbox.network.allow_all" => value.and_then(toml::Value::as_bool) == Some(true),
                "sandbox.sensitive_paths.use_defaults" => value.and_then(toml::Value::as_bool) == Some(false),
                "sandbox.sensitive_paths.exceptions" => {
                    value.and_then(toml::Value::as_array).is_some_and(|paths| !paths.is_empty())
                }
                "sandbox.resource_limits.preset" => value
                    .and_then(toml::Value::as_str)
                    .is_some_and(|preset| matches!(preset, "unlimited" | "generous")),
                "sandbox.seccomp.enabled" => value.and_then(toml::Value::as_bool) == Some(false),
                "sandbox.seccomp.profile" => value
                    .and_then(toml::Value::as_str)
                    .is_some_and(|profile| matches!(profile, "permissive" | "disabled")),
                "sandbox.seccomp.log_only" => value.and_then(toml::Value::as_bool) == Some(true),
                _ => false,
            };
            if relaxing {
                bail!(
                    "repository-controlled configuration cannot relax `{path}`; the sandbox boundary must come from system, user, or an explicitly selected config file (source: {})",
                    layer.source.label()
                );
            }
        }

        Ok(())
    }

    pub(super) fn toml_value_at<'a>(root: &'a toml::Value, path: &str) -> Option<&'a toml::Value> {
        path.split('.').try_fold(root, |value, part| value.get(part))
    }

    pub(super) fn toml_bool_at(root: &toml::Value, path: &str) -> Option<bool> {
        Self::toml_value_at(root, path).and_then(toml::Value::as_bool)
    }
}
