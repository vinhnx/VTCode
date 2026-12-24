//! What a conversation control opens in the side pane. Every such control
//! names a [`PaneTarget`], opens it through [`DesktopView::open_pane_target`],
//! and shows as selected while [`DesktopView::pane_target_selected`] holds.
//! Selection is read from what the pane shows, never stored, so a control and
//! the pane cannot disagree.

use super::*;
use crate::desktop::transcript::RecordedScope;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PaneTarget {
    /// A tab as a whole, whatever it shows.
    Tab(SidePaneTab),
    /// The edits recorded in `scope`, at `file` when one is named. A file that
    /// no recording covers is looked up in the working tree instead.
    Changes { scope: RecordedScope, file: Option<String> },
    /// The plan in one transcript row, or the newest plan.
    Plan { row_id: Option<String> },
    /// One workspace file.
    File { path: String },
    /// The captured output of one transcript row.
    Output { row_id: String },
    /// One agent's transcript.
    Subagent { id: String },
}

impl DesktopView {
    /// Open the pane at `target`.
    pub(super) fn open_pane_target(&mut self, target: PaneTarget, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            PaneTarget::Tab(tab) => self.open_side_pane_tab(tab, window, cx),
            PaneTarget::Changes { scope, file: Some(file) } => self.open_changed_file(scope, &file, window, cx),
            PaneTarget::Changes { scope, file: None } => {
                let row_file = scope
                    .row_id()
                    .and_then(|id| self.transcript.items().find(|row| row.id == id))
                    .and_then(|row| row.first_changed_path().map(str::to_owned));
                if self.open_recorded_changes(scope.clone(), None, window, cx) {
                    return;
                }
                match row_file {
                    Some(file) => self.open_working_tree_in_place_of(scope, file, window, cx),
                    None => self.open_side_pane_tab(SidePaneTab::Changes, window, cx),
                }
            }
            PaneTarget::Plan { row_id } => {
                self.plan_pane.picked = row_id;
                self.open_side_pane_tab(SidePaneTab::Plan, window, cx);
            }
            PaneTarget::File { path } => self.open_file(path, window, cx),
            PaneTarget::Output { row_id } => self.open_output_viewer_for(row_id, window, cx),
            PaneTarget::Subagent { id } => self.open_agent_view(&id, window, cx),
        }
    }

    /// Whether the pane shows `target` right now.
    pub(super) fn pane_target_selected(&self, target: &PaneTarget) -> bool {
        match target {
            PaneTarget::Tab(tab) => self.side_pane_shows(tab),
            PaneTarget::Changes { scope, file } => {
                self.side_pane_shows(&SidePaneTab::Changes)
                    && self.review_screen.shows_scope(scope)
                    && file.as_deref().is_none_or(|file| self.review_screen.shows_file(file))
            }
            PaneTarget::Plan { row_id } => {
                self.side_pane_shows(&SidePaneTab::Plan)
                    && self.shown_plan().is_some_and(|plan| match row_id {
                        Some(row_id) => plan.row_id.as_ref() == Some(row_id),
                        None => self.newest_plan().as_ref() == Some(&plan),
                    })
            }
            PaneTarget::File { path } => self.side_pane_shows(&SidePaneTab::File(path.as_str().into())),
            PaneTarget::Output { row_id } => {
                self.side_pane_shows(&SidePaneTab::Activity)
                    && self.output_viewer.as_ref().is_some_and(|viewer| viewer.row_id() == row_id)
            }
            PaneTarget::Subagent { id } => {
                self.side_pane_shows(&SidePaneTab::Activity)
                    && self.output_viewer.is_none()
                    && self.activity.agent.as_ref().is_some_and(|agent| agent.id == *id)
            }
        }
    }
}

/// Bind a control to its target: pressing it opens the target, and it shows as
/// selected while the pane does.
pub(super) fn pane_link(
    button: Button,
    target: PaneTarget,
    view: &DesktopView,
    cx: &mut Context<DesktopView>,
) -> Button {
    let selected = view.pane_target_selected(&target);
    button
        .desktop_selected(selected, &cx.theme().colors)
        .on_click(cx.listener(move |view, _, window, cx| {
            cx.stop_propagation();
            view.open_pane_target(target.clone(), window, cx);
        }))
}
