//! Inventory-related accessors for ToolRegistry.

use std::path::PathBuf;
use std::sync::Arc;

use crate::tools::edited_file_monitor::EditedFileMonitor;
use crate::tools::file_ops::FileOpsTool;

use super::{Tool, ToolHandler, ToolRegistry};

impl ToolRegistry {
    /// Get a tool by name from the inventory.
    pub fn get_tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        match self.inventory.get_registration(name)?.handler() {
            ToolHandler::TraitObject(tool) => Some(tool),
            ToolHandler::RegistryFn(_) => None,
        }
    }

    pub fn workspace_root(&self) -> &PathBuf {
        self.inventory.workspace_root()
    }

    /// Get the workspace root as an owned PathBuf.
    pub fn workspace_root_owned(&self) -> PathBuf {
        self.inventory.workspace_root().clone()
    }

    pub fn file_ops_tool(&self) -> &FileOpsTool {
        self.inventory.file_ops_tool()
    }

    /// Borrow the edited-file monitor without exposing shared ownership.
    pub fn edited_file_monitor_ref(&self) -> &EditedFileMonitor {
        self.edited_file_monitor.as_ref()
    }
}
