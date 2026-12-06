//! Inline-event emission and mouse-scroll helpers.

use super::*;

/// Emits an InlineEvent through the event channel and callback
#[inline]
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub(crate) fn emit_inline_event(
    event: &InlineEvent,
    events: &UnboundedSender<InlineEvent>,
    callback: Option<&(dyn Fn(&InlineEvent) + Send + Sync + 'static)>,
) {
    if let Some(cb) = callback {
        cb(event);
    }
    let _ = events.send(event.clone());
}
