//! Registration-related ToolRegistry helpers.

use anyhow::Result;

use super::{ToolRegistration, ToolRegistry};

impl ToolRegistry {
    /// Resolve trusted network metadata through the same alias inventory as execution.
    pub(crate) fn tool_network_access(&self, name: &str) -> super::ToolNetworkAccess {
        self.inventory
            .registration_for(name)
            .map(|registration| registration.network_access())
            .unwrap_or_default()
    }
    /// Register or replace a tool with the registry.
    ///
    /// # Arguments
    /// * `registration` - The tool registration to add
    ///
    /// # Returns
    /// `Result<()>` indicating success. A duplicate canonical tool name replaces
    /// the previous registration in place; alias conflicts remain errors.
    pub async fn register_tool(&self, registration: ToolRegistration) -> Result<()> {
        self.inventory.register_tool(registration)?;
        // Invalidate cache
        *self.cached_available_tools.write() = None;
        self.rebuild_tool_assembly().await;
        self.tool_catalog_state.note_explicit_refresh("tool_registration");
        self.sync_policy_catalog().await;
        Ok(())
    }

    /// Unregister a tool from the registry.
    pub(crate) async fn unregister_tool(&self, name: &str) -> Result<bool> {
        let removed = self.inventory.remove_tool(name)?.is_some();
        if removed {
            *self.cached_available_tools.write() = None;
            self.rebuild_tool_assembly().await;
            self.tool_catalog_state.note_explicit_refresh("tool_unregistration");
            self.sync_policy_catalog().await;
        }
        Ok(removed)
    }
}
