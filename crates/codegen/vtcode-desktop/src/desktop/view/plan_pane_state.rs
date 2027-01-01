//! What the Plan tab shows: the plan the user picked in the conversation, or
//! the newest one.

use super::*;
use gpui_kit::SharedString;

/// A plan that came by itself: one waiting for approval, or one read back from
/// a saved session.
pub(super) struct LoosePlan {
    text: SharedString,
    /// The row that proposed it, when the conversation shows one.
    row_id: Option<String>,
    /// The user's last message when this plan arrived.
    after_message: Option<String>,
}

#[derive(Default)]
pub(super) struct PlanPaneState {
    /// The newest plan while it is set.
    pub(super) loose: Option<LoosePlan>,
    /// The plan row a card opened. `None` follows the newest plan.
    pub(super) picked: Option<String>,
}

/// One plan, ready to show.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ShownPlan {
    /// The row that holds it, when one does.
    pub(super) row_id: Option<String>,
    pub(super) text: SharedString,
    /// The user has written since, and the plan has not changed.
    pub(super) predates_last_message: bool,
}

impl DesktopView {
    fn last_user_row(&self) -> Option<&TranscriptItem> {
        self.transcript.items().rfind(|row| row.is_user())
    }

    pub(super) fn newest_plan(&self) -> Option<ShownPlan> {
        if let Some(plan) = &self.plan_pane.loose {
            return Some(ShownPlan {
                row_id: plan.row_id.clone(),
                text: plan.text.clone(),
                predates_last_message: self.last_user_row().map(|row| &row.id) != plan.after_message.as_ref(),
            });
        }
        self.plan_row(|_| true)
    }

    /// The newest plan row that `wanted` accepts.
    fn plan_row(&self, wanted: impl Fn(&str) -> bool) -> Option<ShownPlan> {
        let mut user_wrote_since = false;
        for row in self.transcript.items().rev() {
            if row.is_plan && !row.text.trim().is_empty() && wanted(&row.id) {
                return Some(ShownPlan {
                    row_id: Some(row.id.clone()),
                    text: row.text.clone().into(),
                    predates_last_message: user_wrote_since,
                });
            }
            user_wrote_since |= row.is_user();
        }
        None
    }

    pub(super) fn shown_plan(&self) -> Option<ShownPlan> {
        let picked = self.plan_pane.picked.as_deref();
        picked
            .and_then(|id| self.plan_row(|row| row == id))
            .or_else(|| self.newest_plan())
    }

    /// Hold a plan that came by itself, and show it as the newest one. A row
    /// written since the user's last message proposed the same plan.
    pub(super) fn set_loose_plan(&mut self, text: Option<&str>) {
        if !has_viewable_plan_markdown(text) {
            return;
        }
        let row_id = self
            .plan_row(|_| true)
            .filter(|plan| !plan.predates_last_message)
            .and_then(|plan| plan.row_id);
        self.plan_pane = PlanPaneState {
            loose: text.map(|text| LoosePlan {
                text: text.to_owned().into(),
                row_id,
                after_message: self.last_user_row().map(|row| row.id.clone()),
            }),
            picked: None,
        };
    }

    /// A plan row was written: it is now the newest plan.
    pub(super) fn note_plan_row(&mut self, id: &str) {
        self.transcript.mark_plan(id);
        self.plan_pane.loose = None;
    }

    pub(super) fn restore_plan(&mut self, events: &[vtcode_exec_events::VersionedThreadEvent]) {
        use vtcode_exec_events::{ThreadEvent, ThreadItemDetails};
        let text = events.iter().rev().find_map(|event| match event.event() {
            ThreadEvent::ItemCompleted(completed) => match &completed.item.details {
                ThreadItemDetails::Plan(plan) if !plan.text.trim().is_empty() => Some(plan.text.clone()),
                _ => None,
            },
            _ => None,
        });
        self.set_loose_plan(text.as_deref());
    }
}
