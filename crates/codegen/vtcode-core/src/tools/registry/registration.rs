use super::ToolRegistry;
use crate::config::types::CapabilityLevel;
use crate::tool_policy::ToolPolicy;
use crate::tools::tool_intent::ToolBehavior;
use crate::tools::traits::Tool;
use futures::future::BoxFuture;
use serde_json::Value;
use std::fmt;
use std::sync::Arc;

pub type ToolExecutorFn = for<'a> fn(&'a ToolRegistry, Value) -> BoxFuture<'a, anyhow::Result<Value>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolCatalogSource {
    Builtin,
    Mcp,
    #[default]
    Dynamic,
}

/// Trusted registration metadata, never inferred from model-facing tool names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolNetworkAccess {
    Local,
    Network,
    #[default]
    Unknown,
}

#[derive(Clone)]
pub enum ToolHandler {
    RegistryFn(ToolExecutorFn),
    TraitObject(Arc<dyn Tool>),
}

impl fmt::Debug for ToolHandler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ToolHandler::RegistryFn(_) => "ToolHandler::RegistryFn",
            ToolHandler::TraitObject(_) => "ToolHandler::TraitObject",
        })
    }
}

/// One tool: how it runs and what the catalog, the policy gateway, and the model know about it.
#[derive(Debug, Clone)]
pub struct ToolRegistration {
    name: Arc<str>,
    capability: CapabilityLevel,
    handler: ToolHandler,
    catalog_source: ToolCatalogSource,
    network_access: ToolNetworkAccess,
    expose_in_llm: bool,
    description: Option<String>,
    parameter_schema: Option<Value>,
    default_permission: Option<ToolPolicy>,
    aliases: Vec<String>,
    server_hint: Option<String>,
    behavior: Option<ToolBehavior>,
}

impl ToolRegistration {
    pub fn new(name: impl Into<Arc<str>>, capability: CapabilityLevel, executor: ToolExecutorFn) -> Self {
        Self::with_handler(name, capability, ToolHandler::RegistryFn(executor))
    }

    /// Register a [`Tool`], taking its description, schema, and default permission from the tool itself.
    pub(crate) fn from_tool(name: impl Into<Arc<str>>, capability: CapabilityLevel, tool: Arc<dyn Tool>) -> Self {
        let description = tool.description().to_string();
        let parameter_schema = tool.parameter_schema();
        let default_permission = tool.default_permission();
        Self {
            description: Some(description),
            parameter_schema,
            default_permission: Some(default_permission),
            ..Self::with_handler(name, capability, ToolHandler::TraitObject(tool))
        }
    }

    pub fn from_tool_instance(
        name: impl Into<Arc<str>>,
        capability: CapabilityLevel,
        tool: impl Tool + 'static,
    ) -> Self {
        Self::from_tool(name, capability, Arc::new(tool))
    }

    fn with_handler(name: impl Into<Arc<str>>, capability: CapabilityLevel, handler: ToolHandler) -> Self {
        Self {
            name: name.into(),
            capability,
            handler,
            catalog_source: ToolCatalogSource::default(),
            network_access: ToolNetworkAccess::default(),
            expose_in_llm: true,
            description: None,
            parameter_schema: None,
            default_permission: None,
            aliases: Vec::new(),
            server_hint: None,
            behavior: None,
        }
    }

    pub(crate) fn hidden_from_llm(mut self) -> Self {
        self.expose_in_llm = false;
        self
    }

    pub fn with_catalog_source(mut self, catalog_source: ToolCatalogSource) -> Self {
        self.catalog_source = catalog_source;
        self
    }

    pub(crate) fn with_network_access(mut self, access: ToolNetworkAccess) -> Self {
        self.network_access = access;
        self
    }

    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn with_parameter_schema(mut self, schema: Value) -> Self {
        self.parameter_schema = Some(schema);
        self
    }

    pub(crate) fn with_permission(mut self, permission: ToolPolicy) -> Self {
        self.default_permission = Some(permission);
        self
    }

    pub(crate) fn with_aliases(mut self, aliases: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.aliases.extend(aliases.into_iter().map(Into::into));
        self
    }

    pub(crate) fn with_server_hint(mut self, hint: Option<String>) -> Self {
        self.server_hint = hint;
        self
    }

    pub(crate) fn with_behavior(mut self, behavior: ToolBehavior) -> Self {
        self.behavior = Some(behavior);
        self
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn capability(&self) -> CapabilityLevel {
        self.capability
    }

    pub(crate) fn handler(&self) -> ToolHandler {
        self.handler.clone()
    }

    pub(crate) fn catalog_source(&self) -> ToolCatalogSource {
        self.catalog_source
    }

    pub(crate) fn network_access(&self) -> ToolNetworkAccess {
        self.network_access
    }

    pub(crate) fn expose_in_llm(&self) -> bool {
        self.expose_in_llm
    }

    pub(crate) fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub(crate) fn parameter_schema(&self) -> Option<&Value> {
        self.parameter_schema.as_ref()
    }

    pub(crate) fn default_permission(&self) -> Option<ToolPolicy> {
        self.default_permission.clone()
    }

    pub(crate) fn aliases(&self) -> &[String] {
        &self.aliases
    }

    pub(crate) fn server_hint(&self) -> Option<&str> {
        self.server_hint.as_deref()
    }

    pub(crate) fn behavior(&self) -> Option<ToolBehavior> {
        self.behavior
    }
}
