//! Workspace-aware adapters that bridge `vtcode-core` with the
//! `vtcode-commons` traits.
//!
//! These helpers allow downstream consumers to construct a `ToolRegistry`
//! using their own path, telemetry, and error-reporting implementations
//! without relying on VT Code's built-in `.vtcode` directory layout.

use std::path::PathBuf;

use vtcode_commons::PathScope;

#[cfg(feature = "policies")]
use crate::config::PtyConfig;
#[cfg(feature = "policies")]
use crate::tool_policy::ToolPolicyManager;
#[cfg(feature = "policies")]
use crate::tools::registry::ToolRegistry;
#[cfg(feature = "policies")]
use anyhow::{Context, Error, Result};
#[cfg(feature = "policies")]
use vtcode_commons::{ErrorFormatter, ErrorReporter, PathResolver, TelemetrySink, WorkspacePaths};

/// Telemetry events emitted by the registry builder when it resolves policy
/// storage or encounters recoverable failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryEvent {
    /// Records the resolved policy configuration file and the scope it belongs to.
    PolicyPathResolved { scope: PathScope, config_path: PathBuf },
    /// Raised when telemetry recording itself fails so callers can surface the
    /// fallback behaviour.
    TelemetryFailure { message: String },
    /// Emitted when the builder reports a validation or initialization error.
    AdapterError { message: String },
}

/// Concrete hook implementations erased at the single [`RegistryBuilder::new`]
/// boundary. The builder itself carries only trait objects: the hook types are
/// checked once on entry, then discarded so the builder's type width stays
/// fixed (one lifetime) regardless of which implementations the caller uses.
#[cfg(feature = "policies")]
struct RegistryHooks<'a> {
    workspace_paths: &'a dyn WorkspacePaths,
    telemetry: &'a dyn TelemetrySink<RegistryEvent>,
    error_reporter: &'a dyn ErrorReporter,
    error_formatter: &'a dyn ErrorFormatter,
}

/// Builder that wires a [`ToolRegistry`] using [`WorkspacePaths`], telemetry,
/// and error-reporting hooks supplied by the caller.
#[cfg(feature = "policies")]
#[must_use = "build the registry before discarding the builder"]
pub struct RegistryBuilder<'a> {
    hooks: RegistryHooks<'a>,
    policy_manager: Option<ToolPolicyManager>,
    policy_path: Option<PathBuf>,
    pty_config: PtyConfig,
}

#[cfg(feature = "policies")]
impl<'a> RegistryBuilder<'a> {
    /// Creates a new [`RegistryBuilder`] that records events via the provided
    /// telemetry sink and reports errors using the supplied reporter.
    ///
    /// This is the only erasure boundary: concrete hook implementations coerce
    /// to trait objects at these parameters (callers pass `&impl Trait` or
    /// `&dyn Trait` unchanged), so no downstream type has to repeat them or be
    /// monomorphized per hook combination.
    pub fn new(
        workspace_paths: &'a dyn WorkspacePaths,
        telemetry: &'a dyn TelemetrySink<RegistryEvent>,
        error_reporter: &'a dyn ErrorReporter,
        error_formatter: &'a dyn ErrorFormatter,
    ) -> Self {
        Self {
            hooks: RegistryHooks {
                workspace_paths,
                telemetry,
                error_reporter,
                error_formatter,
            },
            policy_manager: None,
            policy_path: None,
            pty_config: PtyConfig::default(),
        }
    }

    /// Overrides the PTY configuration applied to the registry.
    pub fn with_pty_config(mut self, config: PtyConfig) -> Self {
        self.pty_config = config;
        self
    }

    /// Supplies a pre-built [`ToolPolicyManager`], bypassing policy path resolution.
    pub fn with_policy_manager(mut self, manager: ToolPolicyManager) -> Self {
        self.policy_manager = Some(manager);
        self
    }

    /// Overrides the policy configuration path resolved from [`WorkspacePaths`].
    pub fn with_policy_path<P>(mut self, path: P) -> Self
    where
        P: Into<PathBuf>,
    {
        self.policy_path = Some(path.into());
        self
    }

    /// Builds a [`ToolRegistry`] using the configured hooks.
    pub async fn build(mut self) -> Result<ToolRegistry> {
        let workspace_root = self.hooks.workspace_paths.workspace_root().to_path_buf();
        let policy_manager = match self.policy_manager.take() {
            Some(manager) => manager,
            None => {
                let config_path = self
                    .policy_path
                    .clone()
                    .unwrap_or_else(|| self.hooks.workspace_paths.resolve_config("tool-policy.json"));
                self.record_event(RegistryEvent::PolicyPathResolved {
                    scope: self.hooks.workspace_paths.scope_for_path(&config_path),
                    config_path: config_path.clone(),
                });

                match ToolPolicyManager::new_with_config_path(&config_path)
                    .await
                    .with_context(|| format!("failed to initialize tool policy manager at {}", config_path.display()))
                {
                    Ok(manager) => manager,
                    Err(err) => {
                        self.report_error(&err);
                        return Err(err);
                    }
                }
            }
        };

        Ok(ToolRegistry::new_with_custom_policy_and_config(workspace_root, self.pty_config, policy_manager).await)
    }

    fn record_event(&self, event: RegistryEvent) {
        if let Err(err) = self.hooks.telemetry.record(&event) {
            self.handle_error(err.context("failed to record registry adapter telemetry event"));
        }
    }

    fn report_error(&self, error: &Error) {
        let message = self.hooks.error_formatter.format_error(error).into_owned();
        let _ = self.hooks.error_reporter.capture(error);
        let _ = self.hooks.telemetry.record(&RegistryEvent::AdapterError { message });
    }

    fn handle_error(&self, error: Error) {
        let message = self.hooks.error_formatter.format_error(&error).into_owned();
        let _ = self.hooks.error_reporter.capture(&error);
        let _ = self.hooks.telemetry.record(&RegistryEvent::TelemetryFailure { message });
    }
}

#[cfg(all(test, feature = "policies"))]
mod tests {
    use super::*;
    use assert_fs::TempDir;
    use vtcode_commons::{
        DisplayErrorFormatter, MemoryErrorReporter, MemoryTelemetry, NoopTelemetry, StaticWorkspacePaths,
    };

    /// The four hook implementations are erased at `new()`, so two builders
    /// wired with different telemetry sinks have the *same* type. With the old
    /// five-parameter builder this failed to compile (`RegistryBuilder<..,
    /// MemoryTelemetry, ..>` != `RegistryBuilder<.., NoopTelemetry, ..>`),
    /// forcing every downstream holder to spell out the hook types.
    #[test]
    fn builder_type_is_flat_across_hook_implementations() {
        fn assert_same_type<T>(_: &T, _: &T) {}

        let paths = StaticWorkspacePaths::new(PathBuf::from("/workspace"), PathBuf::from("/config"));
        let reporter = MemoryErrorReporter::new();
        let formatter = DisplayErrorFormatter;
        let recorded = MemoryTelemetry::new();
        let ignored = NoopTelemetry;

        let a = RegistryBuilder::new(&paths, &recorded, &reporter, &formatter);
        let b = RegistryBuilder::new(&paths, &ignored, &reporter, &formatter);
        assert_same_type(&a, &b);
    }

    #[tokio::test]
    async fn builds_registry_with_workspace_paths() {
        let temp = TempDir::new().expect("tempdir");
        let workspace_root = temp.path().join("workspace");
        let config_dir = temp.path().join("config");
        std::fs::create_dir_all(&workspace_root).expect("workspace");
        std::fs::create_dir_all(&config_dir).expect("config");

        let paths = StaticWorkspacePaths::new(workspace_root.clone(), config_dir.clone());
        let telemetry = MemoryTelemetry::new();
        let reporter = MemoryErrorReporter::new();
        let formatter = DisplayErrorFormatter;

        let builder = RegistryBuilder::new(&paths, &telemetry, &reporter, &formatter);
        let registry = builder.build().await.expect("registry");

        assert!(registry.has_tool(crate::config::constants::tools::CODE_SEARCH).await);

        let events = telemetry.take();
        assert!(matches!(events.as_slice(), [RegistryEvent::PolicyPathResolved { scope: PathScope::Config, .. }]));

        let policy_file = config_dir.join("tool-policy.json");
        assert!(policy_file.exists(), "policy file should be created");
        assert!(reporter.take().is_empty(), "no errors expected");
    }
}
