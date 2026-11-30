//! Lifecycle-guard admission and detached exec event helpers for the harness funnel.

use std::sync::atomic::Ordering;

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

    /// Emit a live non-delta progress snapshot on `{call_item_id}:exec-session-output`
    /// for a detached or user-background exec session that is still running.
    pub(crate) fn emit_detached_exec_progress(&self, session_id: &str, preview: String) -> Result<()> {
        let _dispatch = self
            .inner
            .dispatch_gate
            .lock()
            .map_err(|error| anyhow::anyhow!("harness dispatch gate poisoned: {error}"))?;
        if self.inner.finalized.load(Ordering::Acquire) {
            return Err(anyhow::anyhow!("harness emitter has already been finalized"));
        }
        let event = self
            .inner
            .context
            .lock()
            .map_err(|error| anyhow::anyhow!("execution context lock poisoned: {error}"))?
            .detached_exec_progress_event(session_id, preview);
        if let Some(event) = event {
            self.emit_single(event)?;
        }
        Ok(())
    }

    /// Emit a background/detached exec completion event and close its linked
    /// `{call_item_id}:exec-session-output` item with the captured command
    /// output preview and spool path when available.
    pub(crate) fn emit_background_completion_with_output(
        &self,
        mut event: ThreadEvent,
        output_preview: Option<&str>,
        spool_path: Option<&str>,
    ) -> Result<()> {
        let _dispatch = self
            .inner
            .dispatch_gate
            .lock()
            .map_err(|error| anyhow::anyhow!("harness dispatch gate poisoned: {error}"))?;
        if self.inner.finalized.load(Ordering::Acquire) {
            return Err(anyhow::anyhow!("harness emitter has already been finalized"));
        }
        let exec_completion = self
            .inner
            .context
            .lock()
            .map_err(|error| anyhow::anyhow!("execution context lock poisoned: {error}"))?
            .background_exec_output_event_with_output(&mut event, output_preview, spool_path);
        self.emit_single(event)?;
        if let Some(completion) = exec_completion {
            self.emit_single(completion)?;
        }
        Ok(())
    }
}
