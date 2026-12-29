//! The commands that one run of a child started in its own registry.

use std::time::Duration;

use crate::tools::registry::ToolRegistry;

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(12);

/// Ends the commands of a child's run when the run ends, also when its task is
/// aborted. The registry is private to the run, so nothing else could stop them
/// later. Cleanup never touches parent commands or discovers ownership through
/// a process ID.
#[derive(Default)]
pub(super) struct OwnedCommands(Option<ToolRegistry>);

impl OwnedCommands {
    pub(super) fn new(registry: ToolRegistry) -> Self {
        Self(Some(registry))
    }

    /// End the commands now. Returns whether all of them are confirmed gone;
    /// if not, dropping this tries once more.
    pub(super) async fn end(&mut self) -> bool {
        let Some(registry) = self.0.as_ref() else {
            return true;
        };
        let confirmed = matches!(
            tokio::time::timeout(CLEANUP_TIMEOUT, registry.terminate_all_exec_sessions_for_exit_async()).await,
            Ok(Ok(()))
        );
        if confirmed {
            self.0 = None;
        }
        confirmed
    }
}

impl Drop for OwnedCommands {
    fn drop(&mut self) {
        if let Some(registry) = self.0.take() {
            // Guard the spawn so dropping outside a Tokio runtime (tests,
            // shutdown) cannot panic; this mirrors `MatrixExecutionCleanup` in
            // `core/agent/runner/execute.rs`.
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = registry.terminate_all_exec_sessions_for_exit_async().await;
                });
            }
        }
    }
}
