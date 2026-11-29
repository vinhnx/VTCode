//! Lifecycle-guard admission for the harness event funnel.

use anyhow::Result;
use vtcode_core::exec::events::ThreadEvent;

use super::HarnessEventEmitter;

impl HarnessEventEmitter {
    /// Single entry for every event: admit it through the lifecycle guard so
    /// the turn/item rules are enforced here, not at each emitting call site.
    /// Violation diagnostics bypass the guard (they are exempt updates).
    pub(super) fn emit_single(&self, event: ThreadEvent) -> Result<()> {
        let admission = self
            .inner
            .context
            .lock()
            .map_err(|error| anyhow::anyhow!("execution context lock poisoned: {error}"))?
            .admit_lifecycle(event);
        for violation in &admission.violations {
            tracing::warn!(
                target: "vtcode.harness",
                code = violation.kind.code(),
                item_id = violation.item_id.as_deref().unwrap_or(""),
                "thread event lifecycle violation"
            );
            self.dispatch_single(violation.event())?;
        }
        for event in admission.into_events() {
            self.dispatch_single(event)?;
        }
        Ok(())
    }
}
