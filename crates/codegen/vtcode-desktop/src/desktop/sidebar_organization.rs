//! Client-local filtering, grouping, and sorting for the Workspace thread
//! lists. No protocol or service state is involved: the choices persist beside
//! tags and pins in `desktop/preferences.json`.
//!
//! Every function here is pure. `visible_sessions` is the one projection used
//! by the sidebar, browser, and keyboard navigation, so a filter cannot make
//! the visible order disagree with the highlight. The common unfiltered case
//! keeps borrowing the server list; only an actual filter or regroup allocates.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use vtcode_desktop_protocol::{SessionAttentionKind, SessionSummary};

use super::pinned::PinnedState;
use super::project_tags::ProjectTagsState;

/// How thread rows are divided in the sidebar and browser.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ThreadGrouping {
    /// Pinned threads lead in their own section, then the remaining threads.
    #[default]
    PinnedFirst,
    /// One section per workspace, current workspace first.
    ByProject,
    /// A single list with no section headers.
    Flat,
}

/// Order of pinned threads inside their section. Unpinned threads always keep
/// server recency (newest first, unknown timestamps last).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ThreadSort {
    /// Most recently updated first.
    LastUpdated,
    /// Most recently pinned first. This is the historical pin order.
    #[default]
    ManualOrder,
}

/// What a user-created section shows. It deliberately reuses the same three
/// filter predicates as the global filters: no second filter vocabulary and no
/// tag names stored in the section, so tag rename/delete cannot leave a stale
/// section behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CustomSectionFilter {
    /// Threads pinned in their own workspace.
    Pinned,
    /// Threads in the workspace currently open in the app.
    CurrentWorkspace,
    /// Threads whose workspace has any active tag.
    ActiveTags,
    /// Threads the server reports as awaiting input, blocked, or failed
    /// (`SessionSummary::needs_attention`), gathered as a live inbox.
    NeedsAttention,
}

/// One saved sidebar section, ordered by creation time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct CustomSection {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) filter: CustomSectionFilter,
}

/// Keep room for the built-in sections and the scrolling thread list.
pub(super) const MAX_CUSTOM_SECTIONS: usize = 6;

/// Domain inputs a custom section needs to decide which threads it owns.
pub(super) struct SidebarSectionContext<'a> {
    pub(super) pins: &'a PinnedState,
    pub(super) tags: &'a ProjectTagsState,
    pub(super) current_workspace: Option<&'a str>,
    /// Why a thread needs the user. An open thread knows more than the saved list.
    pub(super) attention: &'a dyn Fn(&SessionSummary) -> Option<SessionAttentionKind>,
}

impl SidebarSectionContext<'_> {
    fn section_matches(&self, filter: CustomSectionFilter, session: &SessionSummary, active: &[&str]) -> bool {
        match filter {
            CustomSectionFilter::Pinned => self.pins.is_thread_pinned(&session.workspace, &session.session_id),
            CustomSectionFilter::CurrentWorkspace => self.current_workspace == Some(session.workspace.as_str()),
            CustomSectionFilter::ActiveTags => self.tags.matches_active(&session.workspace, active),
            CustomSectionFilter::NeedsAttention => (self.attention)(session).is_some(),
        }
    }
}

/// Persisted sidebar organization choices. Defaults match the previous fixed
/// sidebar order, so an existing install does not silently change its list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct SidebarOrganization {
    /// Show only threads pinned in the session's own workspace.
    pub(super) pinned_only: bool,
    /// Show only threads belonging to the currently open workspace.
    pub(super) current_workspace_only: bool,
    pub(super) grouping: ThreadGrouping,
    pub(super) sort: ThreadSort,
    /// User-created sections, each a saved filter over the same thread set.
    pub(super) custom_sections: Vec<CustomSection>,
}

impl SidebarOrganization {
    /// Whether any sidebar filter is active. Tag state is owned separately.
    pub(super) fn has_filters(&self, tags_active: bool) -> bool {
        tags_active || self.pinned_only || self.current_workspace_only
    }

    /// Clear sidebar filters, including the separate active tag set. Returns
    /// whether anything changed so the caller persists exactly once.
    pub(super) fn clear_filters(&mut self, tags: &mut ProjectTagsState) -> bool {
        let before = self.pinned_only || self.current_workspace_only || !tags.active.is_empty();
        self.pinned_only = false;
        self.current_workspace_only = false;
        tags.active.clear();
        before
    }
}

/// One flattened virtual-list row. Section headers stay interleaved with
/// their sessions so a single `v_virtual_list` renders the whole thread list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SidebarRow {
    /// Pinned threads section. `start` is the index of its first session.
    PinnedSection { count: usize, start: usize },
    /// Workspace section in `ByProject` mode.
    ProjectSection {
        workspace: String,
        count: usize,
        start: usize,
    },
    /// Unpinned remainder in `PinnedFirst` mode.
    RecentSection { count: usize, start: usize },
    /// A user-created section. `id` is the persisted domain identity.
    CustomSection { id: String, count: usize, start: usize },
    /// A session at `index` in the [`visible_sessions`] projection. `ordinal`
    /// counts sessions only, so headers never distort `aria_position_in_set`.
    Session { index: usize, ordinal: usize },
}

impl SidebarRow {
    /// Stable element identity for virtualized rows. Section ids use the
    /// domain name and start index; sessions use their position in the
    /// projection, which is domain-derived because it comes from session ids.
    pub(super) fn element_id(&self) -> String {
        match self {
            Self::PinnedSection { start, .. } => format!("sidebar-section-pinned-{start}"),
            Self::ProjectSection { workspace, start, .. } => format!("sidebar-section-project-{start}-{workspace}"),
            Self::RecentSection { start, .. } => format!("sidebar-section-recent-{start}"),
            Self::CustomSection { id, start, .. } => format!("sidebar-section-custom-{id}-{start}"),
            Self::Session { index, .. } => format!("sidebar-session-{index}"),
        }
    }
}

/// Flatten the ordered sessions into sidebar rows. Custom sections take their
/// threads first (first matching section wins), then the built-in grouping
/// handles the remainder. Every session appears exactly once, so keyboard
/// highlight and `aria_position_in_set` cannot drift from the painted list.
/// Pure over the projection, so unit tests can pin boundaries without a window.
pub(super) fn sidebar_rows(
    sessions: &[SessionSummary],
    ctx: &SidebarSectionContext<'_>,
    organization: &SidebarOrganization,
) -> Vec<SidebarRow> {
    if organization.custom_sections.is_empty() {
        let mut ordinal = 0;
        return rows_for_remaining(sessions.len(), |index| index, sessions, ctx.pins, organization, &mut ordinal);
    }

    let active = ctx.tags.effective_active();
    let mut matched: Vec<Vec<usize>> = organization.custom_sections.iter().map(|_| Vec::new()).collect();
    let mut remaining = Vec::with_capacity(sessions.len());
    for (index, session) in sessions.iter().enumerate() {
        let mut owner = None;
        for (position, section) in organization.custom_sections.iter().enumerate() {
            if ctx.section_matches(section.filter, session, &active) {
                owner = Some(position);
                break;
            }
        }
        match owner {
            Some(position) => match matched.get_mut(position) {
                Some(bucket) => bucket.push(index),
                None => remaining.push(index),
            },
            None => remaining.push(index),
        }
    }

    let mut rows = Vec::with_capacity(sessions.len() + organization.custom_sections.len() + 4);
    let mut ordinal = 0usize;
    for (section, indices) in organization.custom_sections.iter().zip(matched) {
        if indices.is_empty() {
            continue;
        }
        rows.push(SidebarRow::CustomSection {
            id: section.id.clone(),
            count: indices.len(),
            start: ordinal,
        });
        for index in indices {
            rows.push(SidebarRow::Session { index, ordinal });
            ordinal += 1;
        }
    }
    rows.extend(rows_for_remaining(
        remaining.len(),
        |position| remaining.get(position).copied().unwrap_or(position),
        sessions,
        ctx.pins,
        organization,
        &mut ordinal,
    ));
    rows
}

/// Apply the built-in grouping to a logical index sequence. The closure keeps
/// the no-custom-section path allocation-free while the custom-section path
/// can skip claimed sessions without building a second session list.
fn rows_for_remaining(
    len: usize,
    index_at: impl Fn(usize) -> usize,
    sessions: &[SessionSummary],
    pins: &PinnedState,
    organization: &SidebarOrganization,
    ordinal: &mut usize,
) -> Vec<SidebarRow> {
    let mut rows = Vec::with_capacity(len + 3);
    fn push_session(rows: &mut Vec<SidebarRow>, ordinal: &mut usize, index: usize) {
        rows.push(SidebarRow::Session { index, ordinal: *ordinal });
        *ordinal += 1;
    }
    match organization.grouping {
        ThreadGrouping::Flat => {
            for position in 0..len {
                push_session(&mut rows, ordinal, index_at(position));
            }
        }
        ThreadGrouping::ByProject => {
            let mut cursor = 0;
            while cursor < len {
                let first = index_at(cursor);
                let Some(session) = sessions.get(first) else {
                    break;
                };
                let workspace = session.workspace.as_str();
                let mut end = cursor + 1;
                while end < len && sessions.get(index_at(end)).is_some_and(|next| next.workspace == workspace) {
                    end += 1;
                }
                rows.push(SidebarRow::ProjectSection {
                    workspace: workspace.to_owned(),
                    count: end - cursor,
                    start: *ordinal,
                });
                for position in cursor..end {
                    push_session(&mut rows, ordinal, index_at(position));
                }
                cursor = end;
            }
        }
        ThreadGrouping::PinnedFirst => {
            let pinned_count = (0..len)
                .take_while(|&position| {
                    let Some(session) = sessions.get(index_at(position)) else {
                        return false;
                    };
                    pins.is_thread_pinned(&session.workspace, &session.session_id)
                })
                .count();
            if pinned_count > 0 {
                rows.push(SidebarRow::PinnedSection { count: pinned_count, start: *ordinal });
                for position in 0..pinned_count {
                    push_session(&mut rows, ordinal, index_at(position));
                }
            }
            if pinned_count < len {
                // The list's own heading already names a lone group.
                if *ordinal > 0 {
                    rows.push(SidebarRow::RecentSection { count: len - pinned_count, start: *ordinal });
                }
                for position in pinned_count..len {
                    push_session(&mut rows, ordinal, index_at(position));
                }
            }
        }
    }
    rows
}

/// Virtual-list row index for a session in the projection. Used to keep
/// keyboard scrolling aligned when section headers are present.
pub(super) fn row_index_for_session(rows: &[SidebarRow], session_index: usize) -> usize {
    rows.iter()
        .position(|row| matches!(row, SidebarRow::Session { index, .. } if *index == session_index))
        .unwrap_or(session_index)
}

/// Sessions in the active context. Pinned threads lead according to the sort
/// choice; tags, pins, and workspace scope intersect (AND) with each other.
pub(super) fn visible_sessions<'a>(
    sessions: &'a [SessionSummary],
    pins: &PinnedState,
    tags: &ProjectTagsState,
    current_workspace: Option<&str>,
    organization: &SidebarOrganization,
) -> Cow<'a, [SessionSummary]> {
    let active = tags.effective_active();
    let filtered = organization.has_filters(!active.is_empty());
    let regrouped = organization.grouping == ThreadGrouping::ByProject;
    let promoted = !pins.threads.is_empty()
        && (organization.grouping == ThreadGrouping::PinnedFirst
            || (organization.grouping == ThreadGrouping::Flat && organization.sort == ThreadSort::ManualOrder));
    if !filtered && !regrouped && !promoted {
        return Cow::Borrowed(sessions);
    }

    let mut result = sessions
        .iter()
        .filter(|session| {
            if organization.pinned_only && !pins.is_thread_pinned(&session.workspace, &session.session_id) {
                return false;
            }
            if organization.current_workspace_only && current_workspace != Some(session.workspace.as_str()) {
                return false;
            }
            tags.matches_active(&session.workspace, &active)
        })
        .cloned()
        .collect::<Vec<_>>();

    match organization.grouping {
        ThreadGrouping::ByProject => result.sort_by(|left, right| {
            current_group_first(left.workspace.as_str(), right.workspace.as_str(), current_workspace)
                .then(left.workspace.cmp(&right.workspace))
                .then(pin_order(pins, left, organization.sort).cmp(&pin_order(pins, right, organization.sort)))
                .then(recency_key(left.updated_at).cmp(&recency_key(right.updated_at)))
                .then(left.session_id.cmp(&right.session_id))
        }),
        ThreadGrouping::PinnedFirst => result.sort_by(|left, right| {
            let left_pinned = pins.is_thread_pinned(&left.workspace, &left.session_id);
            let right_pinned = pins.is_thread_pinned(&right.workspace, &right.session_id);
            right_pinned
                .cmp(&left_pinned)
                .then(pin_order(pins, left, organization.sort).cmp(&pin_order(pins, right, organization.sort)))
                .then(recency_key(left.updated_at).cmp(&recency_key(right.updated_at)))
                .then(left.session_id.cmp(&right.session_id))
        }),
        ThreadGrouping::Flat => result.sort_by(|left, right| {
            pin_order(pins, left, organization.sort)
                .cmp(&pin_order(pins, right, organization.sort))
                .then(recency_key(left.updated_at).cmp(&recency_key(right.updated_at)))
                .then(left.session_id.cmp(&right.session_id))
        }),
    }
    Cow::Owned(result)
}

/// Current workspace leads, remaining workspaces keep alphabetical order.
fn current_group_first(left: &str, right: &str, current: Option<&str>) -> std::cmp::Ordering {
    match current {
        Some(workspace) => (left != workspace).cmp(&(right != workspace)),
        None => std::cmp::Ordering::Equal,
    }
}

/// Manual order ranks pins by pin time; last-updated removes the pin boost so
/// a group reads purely by recency. Non-pinned rows share the maximum rank.
fn pin_order(pins: &PinnedState, session: &SessionSummary, sort: ThreadSort) -> usize {
    if sort != ThreadSort::ManualOrder {
        return 0;
    }
    pins.thread_pin_index(&session.workspace, &session.session_id)
        .unwrap_or(usize::MAX)
}

/// Invert unix seconds so ascending key order means newest first. Unknown
/// timestamps map to `u64::MAX` and sort last; subtraction cannot overflow.
fn recency_key(updated_at: Option<u64>) -> u64 {
    u64::MAX - updated_at.unwrap_or(0)
}

#[cfg(test)]
mod tests;
