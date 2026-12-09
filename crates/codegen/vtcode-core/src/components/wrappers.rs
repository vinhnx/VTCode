//! Tool facade wrappers: interactive and CI contexts and the bridge
//! context linking runtimes to concrete tools.
//!
//! The concrete tool type is checked once at the wrap boundary and erased
//! on entry: every tool yields the same homogeneous
//! `ToolFacade<ToolBridgeCtx<_>>` per runtime, so the CGP pipeline is
//! compiled once per runtime instead of once per tool type. Execution
//! already dispatches through `&dyn Tool` (`PassthroughExecutor`), so the
//! erasure costs one `Arc` allocation at registration and no dispatch.

use super::*;

/// Create a `ToolFacade` that wraps an existing `Arc<dyn Tool>` with
/// CGP-wired approval, sandbox, and middleware for interactive sessions.
///
/// Use this bridge when the tool is already shared elsewhere. When the
/// caller still owns the concrete tool instance, prefer
/// `wrap_native_tool_interactive()`, which erases it into this same facade.
///
/// The returned facade implements `Tool` and can be registered directly
/// with `ToolRegistration::from_tool()`.
pub fn wrap_tool_interactive(
    tool: Arc<dyn Tool>,
    workspace_root: PathBuf,
) -> ToolFacade<ToolBridgeCtx<InteractiveCtx>> {
    let ctx = ToolBridgeCtx {
        inner: tool,
        runtime: InteractiveCtx::new(workspace_root),
    };
    ToolFacade::new(ctx)
}

/// Create a `ToolFacade` that wraps an existing `Arc<dyn Tool>` with
/// CGP-wired auto-approval and no middleware for CI contexts.
///
/// Use this bridge when the tool is already shared elsewhere. When the
/// caller still owns the concrete tool instance, prefer
/// `wrap_native_tool_ci()`, which erases it into this same facade.
pub fn wrap_tool_ci(tool: Arc<dyn Tool>, workspace_root: PathBuf) -> ToolFacade<ToolBridgeCtx<CiCtx>> {
    let ctx = ToolBridgeCtx { inner: tool, runtime: CiCtx::new(workspace_root) };
    ToolFacade::new(ctx)
}

/// Bridge context: combines a runtime context with shared tool ownership.
///
/// This keeps the `Arc<dyn Tool>` inside the bridge while
/// `PassthroughExecutor` only borrows `&dyn Tool`. The rest of the CGP
/// pipeline (approval, sandbox, middleware) is provided by the runtime
/// context's component wiring.
pub struct ToolBridgeCtx<Runtime> {
    pub(crate) inner: Arc<dyn Tool>,
    /// The runtime context whose component wiring is inherited via
    /// the blanket `HasComponent` impl below. Also read at runtime
    /// through `HasWorkspaceRoot` (sandbox policy needs the root).
    pub(crate) runtime: Runtime,
}

impl<Runtime: HasWorkspaceRoot> HasWorkspaceRoot for ToolBridgeCtx<Runtime> {
    fn workspace_root(&self) -> &PathBuf {
        self.runtime.workspace_root()
    }
}

impl<Runtime: Send + Sync> HasInnerTool for ToolBridgeCtx<Runtime> {
    fn inner_tool(&self) -> &dyn Tool {
        self.inner.as_ref()
    }
}

// Component wiring for bridge contexts delegates to the runtime's wiring.
impl<Name, Runtime> HasComponent<Name> for ToolBridgeCtx<Runtime>
where
    Runtime: HasComponent<Name>,
{
    type Provider = ComponentProvider<Runtime, Name>;
}

/// Wrap a concrete tool instance in an interactive CGP facade.
///
/// The concrete type is checked once at this boundary (`T: Tool`) and erased
/// on entry via `Arc::new(tool)`: the result is the same homogeneous
/// `ToolFacade<ToolBridgeCtx<InteractiveCtx>>` as `wrap_tool_interactive`
/// returns for every tool type, so all facades share one compile of the
/// CGP pipeline and can be stored uniformly. Callers who need the tool
/// behind shared ownership should keep their own `Arc` and use
/// `wrap_tool_interactive` instead.
pub fn wrap_native_tool_interactive<T>(tool: T, workspace_root: PathBuf) -> ToolFacade<ToolBridgeCtx<InteractiveCtx>>
where
    T: Tool + Send + Sync + 'static,
{
    wrap_tool_interactive(Arc::new(tool), workspace_root)
}

/// Wrap a concrete tool instance in a CI CGP facade.
///
/// Same boundary erasure as `wrap_native_tool_interactive`: `T` is checked
/// here and erased on entry, yielding the homogeneous
/// `ToolFacade<ToolBridgeCtx<CiCtx>>` shared by every CI facade.
pub fn wrap_native_tool_ci<T>(tool: T, workspace_root: PathBuf) -> ToolFacade<ToolBridgeCtx<CiCtx>>
where
    T: Tool + Send + Sync + 'static,
{
    wrap_tool_ci(Arc::new(tool), workspace_root)
}
