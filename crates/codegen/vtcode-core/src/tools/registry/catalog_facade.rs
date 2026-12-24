//! Canonical public tool catalog accessors for ToolRegistry.

use crate::config::ToolDocumentationMode;
use crate::config::types::CapabilityLevel;
use crate::llm::provider::ToolDefinition;
use crate::llm::providers::gemini::wire::FunctionDeclaration;
use crate::subagents::is_subagent_tool;
use crate::tools::handlers::{
    SessionSurface, SessionToolsConfig, ToolCallError, ToolModelCapabilities, ToolSchemaEntry,
};

use super::ToolRegistry;
use hashbrown::HashSet;

impl ToolRegistry {
    fn session_catalog_config(&self, mut config: SessionToolsConfig) -> SessionToolsConfig {
        if self.matrix_coordinator.load(std::sync::atomic::Ordering::Acquire) && self.matrix_worker.read().is_none() {
            // This small control catalogue must remain available without a search tool.
            config.tool_profile = crate::config::ToolProfile::AdvancedVtCode;
            config.deferred_tool_policy = Default::default();
        }
        config.computer_use_enabled |= self.computer_use_enabled.load(std::sync::atomic::Ordering::Acquire);
        config
    }

    /// Follow the `[computer_use] enabled` switch. The tool list must be built
    /// again to show it.
    pub fn set_computer_use_enabled(&self, enabled: bool) {
        self.computer_use_enabled.store(enabled, std::sync::atomic::Ordering::Release);
        *self.cached_available_tools.write() = None;
    }

    pub(super) async fn rebuild_tool_assembly(&self) {
        let registrations = self.inventory.registrations_snapshot();
        let next = super::assembly::ToolAssembly::from_registrations(registrations);
        *self.tool_assembly.write().unwrap_or_else(std::sync::PoisonError::into_inner) = next;
    }

    pub async fn public_tool_names(&self, surface: SessionSurface, capability_level: CapabilityLevel) -> Vec<String> {
        let assembly = self.tool_assembly.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut names = assembly.catalog().public_tool_names(
            self.session_catalog_config(
                SessionToolsConfig::full_public(
                    surface,
                    capability_level,
                    ToolDocumentationMode::Full,
                    ToolModelCapabilities::default(),
                )
                .with_tool_profile(
                    *self
                        .active_tool_profile
                        .read()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                )
                .with_planning_active(self.is_planning_active()),
            ),
        );
        if !self.has_subagent_controller() {
            names.retain(|name| !is_subagent_tool(name));
        }
        if !self.has_matrix_access() {
            names.retain(|name| name != "matrix");
        }
        names.retain(|name| self.enforce_matrix_role(name).is_ok());
        names
    }

    pub async fn schema_entries(&self, config: SessionToolsConfig) -> Vec<ToolSchemaEntry> {
        let assembly = self.tool_assembly.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut entries = assembly.catalog().schema_entries(self.session_catalog_config(config));
        if !self.has_subagent_controller() {
            entries.retain(|entry| !is_subagent_tool(entry.name.as_str()));
        }
        if !self.has_matrix_access() {
            entries.retain(|entry| entry.name != "matrix");
        }
        entries.retain(|entry| self.enforce_matrix_role(&entry.name).is_ok());
        entries
    }

    pub async fn function_declarations(&self, config: SessionToolsConfig) -> Vec<FunctionDeclaration> {
        let assembly = self.tool_assembly.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut declarations = assembly.catalog().function_declarations(self.session_catalog_config(config));
        if !self.has_subagent_controller() {
            declarations.retain(|entry| !is_subagent_tool(entry.name.as_str()));
        }
        if !self.has_matrix_access() {
            declarations.retain(|entry| entry.name != "matrix");
        }
        declarations.retain(|entry| self.enforce_matrix_role(&entry.name).is_ok());
        declarations
    }

    pub async fn model_tools(&self, config: SessionToolsConfig) -> Vec<ToolDefinition> {
        let assembly = self.tool_assembly.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut tools = assembly.catalog().model_tools(self.session_catalog_config(config));
        if !self.has_subagent_controller() {
            tools.retain(|entry| !is_subagent_tool(entry.function_name()));
        }
        if !self.has_matrix_access() {
            tools.retain(|entry| entry.function_name() != "matrix");
        }
        tools.retain(|entry| self.enforce_matrix_role(entry.function_name()).is_ok());
        tools
    }

    /// Definitions for every tool the session can use in either workflow mode.
    ///
    /// The planning and execution projections are not subsets of each other: a
    /// profile hides execution tools while planning and planning tools outside
    /// it. Callers that keep one stable list across mode changes need both, and
    /// must still filter it by the live mode before a tool is offered or run.
    ///
    /// The planning projection comes first, so a tool present in both keeps its
    /// planning-safe schema.
    pub async fn model_tools_for_all_modes(&self, config: SessionToolsConfig) -> Vec<ToolDefinition> {
        let mut definitions = self.model_tools(config.clone().with_planning_active(true)).await;
        let mut names: HashSet<String> = definitions.iter().map(|tool| tool.function_name().to_string()).collect();
        for tool in self.model_tools(config.with_planning_active(false)).await {
            if names.insert(tool.function_name().to_string()) {
                definitions.push(tool);
            }
        }
        definitions
    }

    pub async fn schema_for_public_name(&self, name: &str, config: SessionToolsConfig) -> Option<ToolSchemaEntry> {
        let assembly = self.tool_assembly.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        if name == "matrix" && !self.has_matrix_access() {
            return None;
        }
        if !self.has_subagent_controller() && is_subagent_tool(name) {
            return None;
        }
        if self.enforce_matrix_role(name).is_err() {
            return None;
        }
        assembly.catalog().schema_for_name(name, self.session_catalog_config(config))
    }

    pub(crate) fn resolve_public_tool_name_sync(&self, name: &str) -> Result<String, ToolCallError> {
        let assembly = self.tool_assembly.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        assembly
            .resolve_public_tool(name)
            .map(|resolution| resolution.registration_name().to_string())
    }

    pub(super) fn resolve_public_tool(
        &self,
        name: &str,
    ) -> Result<super::assembly::PublicToolResolution, ToolCallError> {
        let assembly = self.tool_assembly.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        assembly.resolve_public_tool(name)
    }

    pub(crate) fn resolve_public_tool_name(&self, name: &str) -> Result<String, ToolCallError> {
        self.resolve_public_tool_name_sync(name)
    }

    /// Resolve a name the way harness dispatch does, including the file
    /// helpers that have no public route. Callers must still decide whether
    /// their surface may call the result.
    pub(crate) fn resolve_harness_tool_name(&self, name: &str) -> Option<String> {
        use super::execution_kernel::{DispatchMode, resolve_dispatch_target};
        resolve_dispatch_target(self, name, DispatchMode::Harness).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::super::assembly::public_tool_name_candidates;

    #[test]
    fn public_tool_name_candidates_keep_lowercase_human_label() {
        let candidates = public_tool_name_candidates("Exec code");
        assert!(candidates.iter().any(|candidate| candidate == "exec code"));
        assert!(candidates.iter().any(|candidate| candidate == "exec_code"));
    }

    #[test]
    fn public_tool_name_candidates_strip_tool_prefixes() {
        let candidates = public_tool_name_candidates("functions.read_file");
        assert!(candidates.iter().any(|candidate| candidate == "read_file"));
    }
}
