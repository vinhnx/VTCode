//! Plan tab: one plan as a readable document, and the card in the
//! conversation that opens it.

use super::*;
use crate::desktop::markdown::render_markdown_view;
use crate::desktop::notifications;
use crate::desktop::view::plan_pane_state::ShownPlan;
use gpui_kit::{ClipboardItem, SharedString, rems};

/// Widest comfortable line for prose.
const READING_WIDTH_REMS: f32 = 44.;

/// The plan's own title: its first line that says something.
fn plan_title(markdown: &str) -> Option<&str> {
    markdown
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| line.chars().any(char::is_alphanumeric))
}

impl DesktopView {
    pub(super) fn render_plan_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let pane = div()
            .id("side-pane-plan")
            .test_support()
            .track_focus(&self.side_pane.content_focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col();
        let Some(plan) = self.shown_plan() else {
            return pane
                .child(centered_empty_state(
                    "No plan yet",
                    "A plan written in this conversation opens here.",
                    SidePaneTab::Plan.icon(),
                ))
                .into_any_element();
        };
        // Its own id per plan, so a newly opened one starts at the top.
        let view_id = plan
            .row_id
            .as_ref()
            .map_or("plan-text".to_owned(), |id| format!("plan-text-{id}"));
        pane.child(self.render_plan_header(&plan, cx))
            .child(
                div().flex_1().min_h_0().w_full().px_4().flex().justify_center().child(
                    div()
                        .h_full()
                        .w_full()
                        .min_w_0()
                        .max_w(rems(READING_WIDTH_REMS))
                        .child(render_markdown_view(view_id, plan.text, "", cx)),
                ),
            )
            .into_any_element()
    }

    fn render_plan_header(&self, plan: &ShownPlan, cx: &mut Context<Self>) -> AnyElement {
        let is_newest = self.newest_plan().is_none_or(|newest| newest.row_id == plan.row_id);
        let note = if !is_newest {
            Some("A newer plan is available")
        } else if plan.predates_last_message {
            Some("Not updated since your last message")
        } else {
            None
        };
        let text = plan.text.clone();
        let label = "Copy plan";
        div()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .truncate()
                    .text_sm()
                    .text_color(themes::muted_text(&cx.theme().colors))
                    .children(note.map(|note| div().id("plan-note").test_support().aria_label(note).child(note))),
            )
            .when(!is_newest, |header| {
                header.child(
                    desktop_secondary_button("plan-show-newest")
                        .label("Show newest")
                        .small()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.plan_pane.picked = None;
                            cx.notify();
                        })),
                )
            })
            .child(
                desktop_ghost_button("plan-copy")
                    .icon(IconName::Copy)
                    .small()
                    .accessibility_label(label)
                    .tooltip(label)
                    .on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                        notifications::copied_to_clipboard(window, cx);
                    }),
            )
            .into_any_element()
    }

    /// The conversation's stand-in for a plan: its title and the way to it.
    pub(in crate::desktop::view) fn render_plan_card(
        &self,
        item: &TranscriptItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let title: SharedString = plan_title(&item.text).unwrap_or(&item.title).to_owned().into();
        let label = "Open plan";
        div()
            .id(format!("plan-card-{}", item.id))
            .test_support()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap_3()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(themes::soft_edge_color(&colors))
            .bg(colors.popover)
            .child(
                Icon::new(SidePaneTab::Plan.icon())
                    .small()
                    .text_color(themes::muted_text(&colors)),
            )
            .child(div().flex_1().min_w_0().truncate().child(title.clone()))
            .child(pane_link(
                desktop_secondary_button(format!("plan-open-{}", item.id))
                    .label(label)
                    .accessibility_label(format!("{label}: {title}"))
                    .small(),
                PaneTarget::Plan { row_id: Some(item.id.clone()) },
                self,
                cx,
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::plan_title;

    #[test]
    fn a_plan_is_named_by_its_first_line_with_words() {
        assert_eq!(plan_title("\n---\n## Retry plan ##\n\nBody"), Some("Retry plan ##"));
        assert_eq!(plan_title("Wrap it.\n# Later"), Some("Wrap it."));
        assert_eq!(plan_title("\n***\n"), None);
    }
}
