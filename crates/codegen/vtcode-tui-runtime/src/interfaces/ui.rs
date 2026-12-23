use async_trait::async_trait;

use crate::ui::tui::{InlineEvent, InlineHandle, InlineSession};

/// Common contract for interactive inline UI sessions.
#[async_trait]
pub trait UiSession {
    fn inline_handle(&self) -> &InlineHandle;

    fn clone_inline_handle(&self) -> InlineHandle {
        self.inline_handle().clone()
    }

    fn defer_event(&self, event: InlineEvent) -> anyhow::Result<()> {
        self.inline_handle().defer_event(event)
    }

    fn has_deferred_event(&self) -> bool {
        self.inline_handle().has_deferred_event()
    }

    async fn next_event(&mut self) -> Option<InlineEvent>;

    /// Receive the next event from the UI, never a deferred one. Prompts that
    /// block on their own answer must use this instead of [`Self::next_event`],
    /// which may serve deferred input ahead of the answer. Deliberately has no
    /// default: falling back to `next_event` would hide that hazard.
    async fn next_live_event(&mut self) -> Option<InlineEvent>;

    fn request_redraw(&self) {
        self.inline_handle().force_redraw();
    }

    fn shutdown(&self) {
        self.inline_handle().shutdown();
    }
}

#[async_trait]
impl UiSession for InlineSession {
    fn inline_handle(&self) -> &InlineHandle {
        &self.handle
    }

    async fn next_event(&mut self) -> Option<InlineEvent> {
        InlineSession::next_event(self).await
    }

    async fn next_live_event(&mut self) -> Option<InlineEvent> {
        InlineSession::next_live_event(self).await
    }
}
