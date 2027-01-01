//! The compact/expanded tool display choice of one session.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use vtcode_config::ToolDisplayMode;

/// A live tool display mode. Clones share it, so a task that cannot reach the
/// renderer, which a running turn borrows, can still switch the mode.
#[derive(Debug, Clone, Default)]
pub struct SharedToolDisplayMode {
    expanded: Arc<AtomicBool>,
}

impl SharedToolDisplayMode {
    pub(crate) fn get(&self) -> ToolDisplayMode {
        Self::mode(self.expanded.load(Ordering::Relaxed))
    }

    /// Unknown future modes count as expanded, which hides nothing.
    pub(crate) fn set(&self, mode: ToolDisplayMode) {
        self.expanded.store(mode != ToolDisplayMode::Compact, Ordering::Relaxed);
    }

    /// Switch to the other mode and return it.
    pub fn toggle(&self) -> ToolDisplayMode {
        Self::mode(!self.expanded.fetch_xor(true, Ordering::Relaxed))
    }

    fn mode(expanded: bool) -> ToolDisplayMode {
        if expanded {
            ToolDisplayMode::Expanded
        } else {
            ToolDisplayMode::Compact
        }
    }
}
