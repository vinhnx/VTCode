//! Tool policy evaluation helpers attached to ToolRegistry.

use std::collections::BTreeMap;

use anyhow::Result;
use hashbrown::HashSet;
use indexmap::IndexMap;

use super::{ToolPermissionDecision, ToolRegistry};
use crate::config::ToolsConfig;
use crate::tool_policy::{ToolPolicy, ToolPolicyManager};
use crate::tools::mcp::{is_legacy_mcp_tool_name, legacy_mcp_tool_name, parse_canonical_mcp_tool_name};

fn more_restrictive_policy(left: ToolPolicy, right: ToolPolicy) -> ToolPolicy {
    match (left, right) {
        (ToolPolicy::Deny, _) | (_, ToolPolicy::Deny) => ToolPolicy::Deny,
        (ToolPolicy::Prompt, _) | (_, ToolPolicy::Prompt) => ToolPolicy::Prompt,
        _ => ToolPolicy::Allow,
    }
}

impl ToolRegistry {
    /// Effective Code Mode flag resolved in [`Self::apply_config_policies`].
    #[must_use]
    pub(crate) fn is_code_mode_enabled(&self) -> bool {
        *self.code_mode_enabled.read().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether Code Mode audit persistence was explicitly enabled.
    #[must_use]
    pub(crate) fn is_code_mode_audit_enabled(&self) -> bool {
        *self
            .code_mode_audit_enabled
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) async fn visible_policy_names(
        &self,
        session_tools_config: crate::tools::handlers::SessionToolsConfig,
    ) -> Vec<String> {
        self.model_tools(session_tools_config)
            .await
            .iter()
            .map(|tool| self.resolve_runtime_policy_name(tool.function_name()))
            .collect()
    }

    fn resolve_runtime_policy_name(&self, name: &str) -> String {
        if is_legacy_mcp_tool_name(name) || parse_canonical_mcp_tool_name(name).is_some() {
            return name.to_string();
        }

        if let Ok(resolved) = self.resolve_public_tool(name) {
            return resolved.registration_name().to_string();
        }

        name.to_owned()
    }

    fn normalize_tools_config_policies(&self, tools_config: &ToolsConfig) -> ToolsConfig {
        let mut normalized = tools_config.clone();
        let mut explicit_canonical_names: HashSet<String> = HashSet::default();

        for name in tools_config.policies.keys() {
            let canonical = self.resolve_runtime_policy_name(name);
            if canonical == *name {
                explicit_canonical_names.insert(canonical);
            }
        }

        let mut policies = IndexMap::new();
        for (name, policy) in &tools_config.policies {
            let canonical = self.resolve_runtime_policy_name(name);
            if canonical != *name && explicit_canonical_names.contains(&canonical) {
                continue;
            }
            let merged = policies
                .get(&canonical)
                .cloned()
                .map(|existing| more_restrictive_policy(existing, policy.clone()))
                .unwrap_or(policy.clone());
            policies.insert(canonical, merged);
        }

        normalized.policies = policies;
        normalized
    }

    pub async fn enable_full_auto_permission(&self, allowed_tools: &[String]) {
        self.enable_full_auto_permission_for_session(
            allowed_tools,
            crate::tools::handlers::SessionToolsConfig::full_public(
                crate::tools::handlers::SessionSurface::Interactive,
                crate::config::types::CapabilityLevel::CodeSearch,
                crate::config::ToolDocumentationMode::Full,
                crate::tools::handlers::ToolModelCapabilities::default(),
            ),
        )
        .await;
    }

    /// Enable full-auto mode against the tools visible in a specific session.
    pub async fn enable_full_auto_permission_for_session(
        &self,
        allowed_tools: &[String],
        session_tools_config: crate::tools::handlers::SessionToolsConfig,
    ) {
        #[cfg(test)]
        let test_hooks = {
            let policy_gateway = self.policy_gateway.clone();
            policy_gateway.full_auto_catalogue_test_hooks()
        };
        #[cfg(test)]
        test_hooks.pause_before_enable_lifecycle().await;
        let lifecycle = {
            let policy_gateway = self.policy_gateway.clone();
            policy_gateway.full_auto_catalogue_lifecycle()
        };
        let _lifecycle_guard = lifecycle.lock().await;
        let normalized_allowed_tools: Vec<String> = allowed_tools
            .iter()
            .map(|tool| self.resolve_runtime_policy_name(tool))
            .collect();
        let visible_policy_names = self.visible_policy_names(session_tools_config.clone()).await;
        #[cfg(test)]
        test_hooks.pause_after_enable_snapshot().await;
        self.policy_gateway
            .enable_full_auto_permission(&normalized_allowed_tools, &visible_policy_names, session_tools_config)
            .await;
    }

    pub async fn set_enforce_safe_mode_prompts(&self, enabled: bool) {
        self.policy_gateway.set_enforce_safe_mode_prompts(enabled);
    }

    pub async fn current_full_auto_allowlist(&self) -> Option<Vec<String>> {
        self.policy_gateway.current_full_auto_allowlist().await
    }

    /// Full-auto allow-list delegated children are capped to (see
    /// `ToolPolicyGateway::delegation_tool_ceiling`).
    ///
    /// A child runs on its own registry without this one's inspection gate, so
    /// an inspection-only session never passes command tools on.
    pub(crate) async fn delegation_tool_ceiling(&self) -> Option<Vec<String>> {
        let ceiling = self.policy_gateway.delegation_tool_ceiling().await;
        if !self.is_inspection_only() {
            return ceiling;
        }
        let mut allowed = ceiling.unwrap_or_default();
        allowed.retain(|name| !crate::tools::tool_intent::is_command_tool(name));
        Some(allowed)
    }

    pub async fn is_allowed_in_full_auto(&self, tool_name: &str) -> bool {
        self.policy_gateway
            .is_allowed_in_full_auto(&self.resolve_runtime_policy_name(tool_name))
            .await
    }

    pub(crate) async fn is_denied_in_full_auto(&self, tool_name: &str) -> bool {
        self.policy_gateway
            .is_denied_in_full_auto(&self.resolve_runtime_policy_name(tool_name))
            .await
    }

    pub(crate) async fn set_policy_manager(&self, manager: ToolPolicyManager) {
        self.policy_gateway.set_policy_manager(manager).await;
        self.sync_policy_catalog().await;
    }

    /// Whether the registry owns a workspace policy manager.
    ///
    /// First-paint registries skip policy file I/O; hydration attaches the
    /// manager via [`Self::ensure_workspace_policy_manager`] before any tool runs.
    pub async fn has_policy_manager(&self) -> bool {
        self.policy_gateway.has_policy_manager().await
    }

    /// Attach the workspace policy manager unless one is already present.
    ///
    /// Reads (and may create) the workspace policy file, so it belongs in
    /// hydration, not on the paint path. Fail-open: without a manager,
    /// evaluation falls back to tool metadata defaults.
    pub async fn ensure_workspace_policy_manager(&self, workspace_root: &std::path::Path) {
        if self.policy_gateway.has_policy_manager().await {
            return;
        }
        match ToolPolicyManager::new_with_workspace(workspace_root).await {
            Ok(manager) => self.set_policy_manager(manager).await,
            Err(err) => {
                tracing::warn!(%err, "Failed to initialize tool policy manager during hydration");
            }
        }
    }

    pub async fn set_tool_policy(&self, tool_name: &str, policy: ToolPolicy) -> Result<()> {
        let normalized_name = self.resolve_runtime_policy_name(tool_name);
        self.policy_gateway.set_tool_policy(&normalized_name, policy).await
    }

    /// Persist several tool policies with one save of each backing file.
    pub(super) async fn set_tool_policies(
        &self,
        policies: impl IntoIterator<Item = (String, ToolPolicy)>,
    ) -> Result<()> {
        let normalized: Vec<_> = policies
            .into_iter()
            .map(|(tool_name, policy)| (self.resolve_runtime_policy_name(&tool_name), policy))
            .collect();
        self.policy_gateway.set_tool_policies(&normalized).await
    }

    /// Replace the session-scoped policy overlay with one agent's overrides.
    ///
    /// Infallible and disk-free, unlike [`Self::set_tool_policy`]: entries
    /// adjust evaluation for this registry only. Always clears first so a
    /// previous mode's Allow cannot survive an agent (re)selection. Every
    /// agent (re)selection — session setup, mode switch, plan entry/exit —
    /// must call this with the newly selected agent's overrides.
    pub async fn apply_runtime_tool_policy_overrides(&self, overrides: &BTreeMap<String, ToolPolicy>) {
        self.policy_gateway.clear_runtime_tool_policies().await;
        for (tool_name, policy) in overrides {
            let normalized_name = self.resolve_runtime_policy_name(tool_name);
            self.policy_gateway
                .set_runtime_tool_policy(&normalized_name, policy.clone())
                .await;
        }
    }

    pub async fn persist_approval_cache_key(&self, approval_key: &str) -> Result<()> {
        self.policy_gateway.add_approval_cache_key(approval_key).await
    }

    pub async fn persist_approval_cache_prefix(&self, prefix_entry: &str) -> Result<()> {
        self.policy_gateway.add_approval_cache_prefix(prefix_entry).await
    }

    pub async fn has_persisted_approval(&self, approval_key: &str) -> bool {
        self.policy_gateway.has_approval_cache_key(approval_key).await
    }

    /// Every remembered approval in the persisted cache, for management
    /// surfaces that show what approval friction was traded away.
    pub async fn approval_cache_entries(&self) -> Vec<crate::tool_policy::ApprovalCacheEntry> {
        self.policy_gateway.approval_cache_entries().await
    }

    /// Forget every remembered approval in the persisted cache.
    pub async fn clear_approval_cache(&self) -> Result<()> {
        self.policy_gateway.clear_approval_cache().await
    }

    pub async fn find_persisted_shell_approval_prefix(
        &self,
        command_words: &[String],
        scope_signature: &str,
    ) -> Option<String> {
        self.policy_gateway
            .matching_shell_approval_prefix(command_words, scope_signature)
            .await
    }

    pub async fn get_tool_policy(&self, tool_name: &str) -> ToolPolicy {
        self.policy_gateway
            .get_tool_policy(&self.resolve_runtime_policy_name(tool_name))
            .await
    }

    pub async fn allow_all_tools(&self) -> Result<()> {
        let manager = self.policy_gateway.policy_manager().await;
        let mut manager = manager.ok_or_else(|| anyhow::anyhow!("Tool policy manager not available"))?;
        let all_tools: Vec<String> = self
            .inventory
            .registrations_snapshot()
            .into_iter()
            .map(|registration| registration.name().to_string())
            .collect();
        manager.allow_all_tools_for_tools(&all_tools).await?;
        self.policy_gateway.set_policy_manager(manager).await;
        Ok(())
    }

    pub(crate) async fn apply_config_policies(&self, tools_config: &ToolsConfig) -> Result<()> {
        let normalized_tools_config = self.normalize_tools_config_policies(tools_config);
        {
            let mut active_tool_profile = self
                .active_tool_profile
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *active_tool_profile = normalized_tools_config.profile;
        }
        // Code Mode pilot: resolve the effective flag here so the documented
        // env-wins contract holds even when `[tools.code_mode] enabled` is
        // set explicitly (serde `default` only fills missing keys). The
        // resolved value is cached on the registry; `execute_code` reads it
        // instead of the process env, keeping runtime state auditable.
        let code_mode_enabled = normalized_tools_config.code_mode.enabled || crate::exec::code_mode::env_flag_enabled();
        {
            let mut cached = self
                .code_mode_enabled
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *cached = code_mode_enabled;
        }
        {
            let mut audit_enabled = self
                .code_mode_audit_enabled
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *audit_enabled = normalized_tools_config.code_mode.audit_enabled;
        }
        *self.cached_available_tools.write() = None;
        self.sync_policy_catalog().await;

        let manager = {
            let guard = self.policy_gateway.clone();
            guard.policy_manager().await
        };
        let mut manager = manager.ok_or_else(|| anyhow::anyhow!("Tool policy manager not available"))?;
        manager.apply_tools_config(&normalized_tools_config).await?;
        self.policy_gateway.set_policy_manager(manager).await;

        let detect_window = super::DEFAULT_LOOP_DETECT_WINDOW
            .max(normalized_tools_config.max_repeated_tool_calls.saturating_mul(2))
            .max(1);
        self.execution_history
            .set_loop_detection_limits(detect_window, normalized_tools_config.max_repeated_tool_calls);
        self.execution_history
            .set_rate_limit_per_minute(crate::tools::rate_limit_config::tool_calls_per_minute_from_env());

        Ok(())
    }

    pub async fn evaluate_tool_policy(&self, name: &str) -> Result<ToolPermissionDecision> {
        if let Some(tool_name) = legacy_mcp_tool_name(name) {
            return self.evaluate_mcp_tool_policy(name, tool_name).await;
        }

        if let Some((_, tool_name)) = parse_canonical_mcp_tool_name(name) {
            return self.evaluate_mcp_tool_policy(name, tool_name).await;
        }

        let resolved_name = self.resolve_runtime_policy_name(name);
        let resolved_public_tool = self.resolve_public_tool(name).ok();

        if let Some(resolution) = &resolved_public_tool
            && let Some((_, tool_name)) = parse_canonical_mcp_tool_name(resolution.registration_name())
        {
            return self.evaluate_mcp_tool_policy(resolution.registration_name(), tool_name).await;
        }

        let (default_permission, safe_mode_prompt) = self
            .inventory
            .get_registration(&resolved_name)
            .map(|registration| {
                (
                    registration.default_permission().unwrap_or(ToolPolicy::Prompt),
                    registration
                        .behavior()
                        .map(|behavior| behavior.safe_mode_prompt)
                        .unwrap_or(false),
                )
            })
            .or_else(|| {
                resolved_public_tool
                    .as_ref()
                    .map(|resolution| (resolution.default_permission().clone(), false))
            })
            .unwrap_or((ToolPolicy::Prompt, false));

        let has_policy_manager = {
            let gateway = self.policy_gateway.clone();
            gateway.has_policy_manager().await
        };

        if !has_policy_manager {
            return Ok(match default_permission {
                ToolPolicy::Allow => ToolPermissionDecision::Allow,
                ToolPolicy::Deny => ToolPermissionDecision::Deny,
                ToolPolicy::Prompt => ToolPermissionDecision::Prompt,
            });
        }

        self.policy_gateway
            .evaluate_tool_policy(&resolved_name, safe_mode_prompt, default_permission)
            .await
    }

    async fn evaluate_mcp_tool_policy(&self, full_name: &str, tool_name: &str) -> Result<ToolPermissionDecision> {
        let provider = match self.find_mcp_provider(tool_name).await {
            Some(provider) => provider,
            None => {
                // Unknown provider for this tool; default to prompt for safety
                return Ok(ToolPermissionDecision::Prompt);
            }
        };

        {
            let gateway = self.policy_gateway.clone();
            if gateway.is_denied_in_full_auto(full_name).await {
                return Ok(ToolPermissionDecision::Deny);
            }
        }

        let mcp_decision = {
            let gateway = self.policy_gateway.clone();
            let policy_arc = gateway.tool_policy_arc();
            drop(gateway);
            let policy_guard = policy_arc.lock().await;
            policy_guard
                .as_ref()
                .map(|m| m.get_mcp_tool_policy(&provider, tool_name))
                .unwrap_or(ToolPolicy::Prompt)
        };
        match mcp_decision {
            ToolPolicy::Allow => Ok(ToolPermissionDecision::Allow),
            ToolPolicy::Deny => Ok(ToolPermissionDecision::Deny),
            ToolPolicy::Prompt => Ok(ToolPermissionDecision::Prompt),
        }
    }

    /// Mark a tool as pre-approved for a single execution after the permission
    /// flow already granted it.
    pub async fn mark_tool_preapproved(&self, name: &str) {
        let normalized_name = self.resolve_runtime_policy_name(name);
        self.policy_gateway.preapprove(&normalized_name).await;
        tracing::trace!(tool = %normalized_name, "Preapproved tool after explicit approval");
    }

    pub async fn persist_mcp_tool_policy(&self, name: &str, policy: ToolPolicy) -> Result<()> {
        let (provider, tool_name) = if is_legacy_mcp_tool_name(name) {
            let Some(tool_name) = legacy_mcp_tool_name(name) else {
                return Ok(());
            };
            let Some(provider) = self.find_mcp_provider(tool_name).await else {
                return Ok(());
            };
            (provider, tool_name.to_string())
        } else if let Some((provider, tool_name)) = parse_canonical_mcp_tool_name(name) {
            (provider.to_string(), tool_name.to_string())
        } else if let Ok(resolution) = self.resolve_public_tool(name) {
            let Some((provider, tool_name)) = parse_canonical_mcp_tool_name(resolution.registration_name()) else {
                return Ok(());
            };
            (provider.to_string(), tool_name.to_string())
        } else {
            return Ok(());
        };

        self.policy_gateway.persist_mcp_tool_policy(&provider, &tool_name, policy).await
    }

    /// Prompt for permission before starting long-running tool executions to avoid spinner conflicts
    pub async fn preflight_tool_permission(&self, name: &str) -> Result<bool> {
        match self.evaluate_tool_policy(name).await? {
            ToolPermissionDecision::Allow => {
                // `evaluate_tool_policy` is side-effect free. This legacy
                // preflight API explicitly reserves one execution approval for
                // callers that will execute immediately after the check.
                self.mark_tool_preapproved(name).await;
                Ok(true)
            }
            ToolPermissionDecision::Deny => Ok(false),
            ToolPermissionDecision::Prompt => Ok(true),
        }
    }

    #[cfg(test)]
    pub(crate) async fn disable_full_auto_permission(&self) {
        #[cfg(test)]
        let test_hooks = {
            let policy_gateway = self.policy_gateway.clone();
            policy_gateway.full_auto_catalogue_test_hooks()
        };
        #[cfg(test)]
        test_hooks.pause_before_disable_lifecycle().await;
        let lifecycle = {
            let policy_gateway = self.policy_gateway.clone();
            policy_gateway.full_auto_catalogue_lifecycle()
        };
        let _lifecycle_guard = lifecycle.lock().await;
        self.policy_gateway.disable_full_auto_permission().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::constants::tools;
    use tempfile::TempDir;

    /// Persist `policy` for `tool` through one registry lifetime, then rebuild
    /// the registry on the same workspace so the suite exercises the real
    /// production load path (`<workspace>/.vtcode/tool-policy.json`).
    async fn registry_with_persisted_policy(tool: &str, policy: ToolPolicy) -> (TempDir, ToolRegistry) {
        let temp = TempDir::new().expect("workspace");
        let seed = ToolRegistry::new(temp.path().to_path_buf()).await;
        seed.set_tool_policy(tool, policy).await.expect("persist seed policy");
        drop(seed);
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        assert!(registry.has_policy_manager().await, "hydrated registry owns a policy manager");
        (temp, registry)
    }

    fn overlay(tool: &str, policy: ToolPolicy) -> BTreeMap<String, ToolPolicy> {
        BTreeMap::from([(tool.to_string(), policy)])
    }

    #[tokio::test]
    async fn persisted_exec_allow_is_honored_by_evaluation() {
        // Production shape of the reporter's workspace: exec_command persisted
        // as Allow must evaluate Allow (name resolution must match the key).
        let (_temp, registry) = registry_with_persisted_policy(tools::EXEC_COMMAND, ToolPolicy::Allow).await;
        assert_eq!(registry.get_tool_policy(tools::EXEC_COMMAND).await, ToolPolicy::Allow);
        assert_eq!(
            registry.evaluate_tool_policy(tools::EXEC_COMMAND).await.expect("evaluate"),
            ToolPermissionDecision::Allow,
        );
    }

    #[tokio::test]
    async fn runtime_overlay_allow_upgrades_prompt_without_persisting() {
        // web_search never auto-seeds (Medium network risk), so it holds a
        // stable Prompt baseline, unlike exec_command which self-promotes to
        // Allow on first read.
        let temp = TempDir::new().expect("workspace");
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        assert_eq!(
            registry.evaluate_tool_policy(tools::WEB_SEARCH).await.expect("baseline"),
            ToolPermissionDecision::Prompt,
        );

        registry
            .apply_runtime_tool_policy_overrides(&overlay(tools::WEB_SEARCH, ToolPolicy::Allow))
            .await;
        assert_eq!(
            registry.evaluate_tool_policy(tools::WEB_SEARCH).await.expect("overlay"),
            ToolPermissionDecision::Allow,
        );
        // The overlay is memory-only: the persisted manager still says Prompt.
        assert_eq!(registry.get_tool_policy(tools::WEB_SEARCH).await, ToolPolicy::Prompt);

        // A fresh registry on the same workspace sees no trace of the overlay.
        drop(registry);
        let reloaded = ToolRegistry::new(temp.path().to_path_buf()).await;
        assert_eq!(
            reloaded.evaluate_tool_policy(tools::WEB_SEARCH).await.expect("reloaded"),
            ToolPermissionDecision::Prompt,
        );
    }

    #[tokio::test]
    async fn code_mode_defaults_off_before_config_applied() {
        // Fail-closed: a fresh registry must deny snippet execution until
        // `apply_config_policies` resolves the session config.
        let temp = TempDir::new().expect("workspace");
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        assert!(!registry.is_code_mode_enabled());
        assert!(!registry.is_code_mode_audit_enabled());
    }

    #[tokio::test]
    async fn code_mode_config_enabled_is_honored() {
        let temp = TempDir::new().expect("workspace");
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        let mut tools_config = ToolsConfig::default();
        tools_config.code_mode.enabled = true;
        registry.apply_config_policies(&tools_config).await.expect("apply config");
        assert!(registry.is_code_mode_enabled());
        assert!(!registry.is_code_mode_audit_enabled());
    }

    #[tokio::test]
    async fn code_mode_audit_requires_explicit_opt_in() {
        let temp = TempDir::new().expect("workspace");
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        let mut tools_config = ToolsConfig::default();
        tools_config.code_mode.audit_enabled = true;
        registry.apply_config_policies(&tools_config).await.expect("apply config");
        assert!(registry.is_code_mode_audit_enabled());
    }

    #[tokio::test]
    async fn code_mode_config_disabled_stays_off() {
        let temp = TempDir::new().expect("workspace");
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        let tools_config = ToolsConfig::default();
        assert!(!tools_config.code_mode.enabled);
        registry.apply_config_policies(&tools_config).await.expect("apply config");
        assert!(!registry.is_code_mode_enabled());
    }

    #[tokio::test]
    async fn persisted_deny_beats_runtime_allow_but_prompt_does_not() {
        // Asymmetric pair on the real agent-override tool: overlay Allow lifts
        // Prompt but never an explicit persisted Deny.
        let (_prompt_temp, prompt_registry) =
            registry_with_persisted_policy(tools::EXEC_COMMAND, ToolPolicy::Prompt).await;
        prompt_registry
            .apply_runtime_tool_policy_overrides(&overlay(tools::EXEC_COMMAND, ToolPolicy::Allow))
            .await;
        assert_eq!(
            prompt_registry
                .evaluate_tool_policy(tools::EXEC_COMMAND)
                .await
                .expect("prompt+allow"),
            ToolPermissionDecision::Allow,
        );

        let (_deny_temp, deny_registry) = registry_with_persisted_policy(tools::EXEC_COMMAND, ToolPolicy::Deny).await;
        deny_registry
            .apply_runtime_tool_policy_overrides(&overlay(tools::EXEC_COMMAND, ToolPolicy::Allow))
            .await;
        assert_eq!(
            deny_registry
                .evaluate_tool_policy(tools::EXEC_COMMAND)
                .await
                .expect("deny+allow"),
            ToolPermissionDecision::Deny,
            "an explicit persisted Deny must survive an agent Allow overlay",
        );
    }

    #[tokio::test]
    async fn runtime_deny_beats_persisted_allow() {
        let (_temp, registry) = registry_with_persisted_policy(tools::EXEC_COMMAND, ToolPolicy::Allow).await;
        assert_eq!(
            registry.evaluate_tool_policy(tools::EXEC_COMMAND).await.expect("baseline"),
            ToolPermissionDecision::Allow,
        );
        registry
            .apply_runtime_tool_policy_overrides(&overlay(tools::EXEC_COMMAND, ToolPolicy::Deny))
            .await;
        assert_eq!(
            registry.evaluate_tool_policy(tools::EXEC_COMMAND).await.expect("overlay"),
            ToolPermissionDecision::Deny,
        );
    }

    #[tokio::test]
    async fn replacing_overrides_clears_the_previous_agent() {
        let temp = TempDir::new().expect("workspace");
        let registry = ToolRegistry::new(temp.path().to_path_buf()).await;
        registry
            .apply_runtime_tool_policy_overrides(&overlay(tools::WEB_SEARCH, ToolPolicy::Allow))
            .await;
        assert_eq!(
            registry.evaluate_tool_policy(tools::WEB_SEARCH).await.expect("overlay"),
            ToolPermissionDecision::Allow,
        );
        // Selecting an agent with no overrides (e.g. plan) must drop the
        // previous agent's Allow instead of merging it forward.
        registry.apply_runtime_tool_policy_overrides(&BTreeMap::new()).await;
        assert_eq!(
            registry.evaluate_tool_policy(tools::WEB_SEARCH).await.expect("cleared"),
            ToolPermissionDecision::Prompt,
        );
        drop(temp);
    }

    #[tokio::test]
    async fn safe_mode_still_forces_prompt_despite_overlay_allow() {
        // Security boundary pin: an untrusted workspace forces Prompt for
        // safe-mode tools even when the agent overlay (or persisted policy)
        // says Allow.
        let (_temp, registry) = registry_with_persisted_policy(tools::EXEC_COMMAND, ToolPolicy::Allow).await;
        registry.set_enforce_safe_mode_prompts(true).await;
        registry
            .apply_runtime_tool_policy_overrides(&overlay(tools::EXEC_COMMAND, ToolPolicy::Allow))
            .await;
        assert_eq!(
            registry.evaluate_tool_policy(tools::EXEC_COMMAND).await.expect("safe mode"),
            ToolPermissionDecision::Prompt,
        );
    }
}
