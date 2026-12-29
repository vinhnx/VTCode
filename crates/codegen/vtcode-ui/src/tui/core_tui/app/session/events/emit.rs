//! Inline-event emission and mouse-scroll helpers.

use super::*;
use crate::tui::core_tui::types::{EventCallbackRef, deliver_event};

/// Emits an InlineEvent through the event channel and callback
#[inline]
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub(crate) fn emit_inline_event(
    event: &InlineEvent,
    events: &UnboundedSender<InlineEvent>,
    callback: Option<EventCallbackRef<'_, InlineEvent>>,
) {
    deliver_event(event, events, callback);
}
