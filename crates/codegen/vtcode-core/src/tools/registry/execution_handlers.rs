//! Registered handler dispatch after facade-owned admission and routing.

use anyhow::Result;
use serde_json::Value;

use super::{ToolHandler, ToolRegistration, ToolRegistry};

impl ToolRegistry {
    /// Dispatch an admitted registration without processing or recording its result.
    pub(super) async fn execute_registered_handler(
        &self,
        registration: &ToolRegistration,
        args: Value,
    ) -> Result<Value> {
        match registration.handler() {
            ToolHandler::RegistryFn(executor) => executor(self, args).await,
            ToolHandler::TraitObject(tool) => {
                tool.validate_args(&args)?;
                tool.execute(args).await
            }
        }
    }
}

#[cfg(test)]
mod tests;
