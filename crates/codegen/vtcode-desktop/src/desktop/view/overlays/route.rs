//! Route enum and navigation history for overlay pages.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Route {
    #[default]
    Workspace,
    Settings,
    Browser,
    Review,
}

/// Panel navigation history with a cursor: entries hold the workspace base
/// plus opened panels. Opening a panel truncates forward entries and replaces
/// an open panel, so routes stay mutually exclusive; closing truncates back
/// to the workspace base. Mirrors [`NavigationHistory`](super::super::navigation_history::NavigationHistory)'s cursor discipline
/// for the route domain. Invariant: non-empty with [`Route::Workspace`] at
/// index 0 and the cursor inside the entries.
pub(crate) struct RouteHistory {
    pub(crate) entries: Vec<Route>,
    pub(crate) cursor: usize,
}

impl RouteHistory {
    pub(crate) fn new() -> Self {
        Self { entries: vec![Route::Workspace], cursor: 0 }
    }

    /// Currently visible route: the entry under the cursor.
    pub(crate) fn current(&self) -> Route {
        self.entries.get(self.cursor).copied().unwrap_or(Route::Workspace)
    }

    /// Record opening a panel: drop forward entries, then replace an open
    /// panel or push over the workspace base. Callers tear down the previous
    /// top first. A Workspace input resets to the base.
    pub(crate) fn open(&mut self, route: Route) {
        if route == Route::Workspace {
            self.dismiss_to_workspace();
            return;
        }
        self.entries.truncate(self.cursor.saturating_add(1));
        match self.entries.get_mut(self.cursor) {
            Some(top) if *top != Route::Workspace => *top = route,
            _ => {
                self.entries.push(route);
                self.cursor = self.entries.len() - 1;
            }
        }
        self.check_invariant();
    }

    /// Whether Back can move the cursor toward the workspace base.
    pub(crate) fn can_back(&self) -> bool {
        self.cursor > 0
    }

    /// Whether Forward can replay a backed-out panel entry.
    pub(crate) fn can_forward(&self) -> bool {
        self.cursor.saturating_add(1) < self.entries.len()
    }

    /// Move the cursor one entry back and return the route to show.
    pub(crate) fn back(&mut self) -> Route {
        self.cursor = self.cursor.saturating_sub(1);
        self.check_invariant();
        self.current()
    }

    /// Move the cursor one entry forward and return the route to show.
    pub(crate) fn forward(&mut self) -> Route {
        if self.can_forward() {
            self.cursor += 1;
        }
        self.check_invariant();
        self.current()
    }

    /// Drop every panel entry and park the cursor on the workspace base.
    /// Callers tear down the previous top first.
    pub(crate) fn dismiss_to_workspace(&mut self) {
        self.entries.truncate(1);
        self.cursor = 0;
        self.check_invariant();
    }

    pub(crate) fn check_invariant(&self) {
        debug_assert!(!self.entries.is_empty(), "route history keeps its workspace base");
        debug_assert!(self.entries.first() == Some(&Route::Workspace), "route history starts at the workspace base");
        debug_assert!(self.cursor < self.entries.len().max(1), "route cursor stays inside its entries");
    }
}

impl Default for RouteHistory {
    fn default() -> Self {
        Self::new()
    }
}
