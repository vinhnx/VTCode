//! Goal tab: the thread goal with its state, objective, counters, and the
//! same quiet actions as the composer goal bar.

use super::super::goal::{goal_live_elapsed_label, goal_state_icon, goal_state_label};
use super::*;
use gpui_kit::{SharedString, rems};
use vtcode_exec_events::goal::GoalState;

impl DesktopView {
    pub(super) fn render_goal_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let pane = div()
            .id("side-pane-goal")
            .test_support()
            .track_focus(&self.side_pane.content_focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col();
        let Some(snapshot) = self.goal_bar.goal_snapshot.as_ref() else {
            return pane
                .child(centered_empty_state(
                    "No goal yet",
                    rust_i18n::t!("app.utilities.goal_empty").to_string(),
                    SidePaneTab::Goal.icon(),
                ))
                .into_any_element();
        };
        let state = goal_state_label(snapshot.state);
        let elapsed = goal_live_elapsed_label(snapshot, self.goal_bar.goal_snapshot_at);
        let summary = format!("{state}: {}, {}", snapshot.objective, snapshot.elapsed_label());
        let source: SharedString = snapshot.objective.clone().into();
        let prepared = prepared_markdown(&source);

        let header = div()
            .id("goal-pane-header")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(summary)
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .child(goal_state_icon("goal-pane-state-icon", snapshot.state, &colors))
            .child(
                div()
                    .id("goal-pane-state")
                    .test_support()
                    .aria_label(state.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_medium()
                    .text_color(colors.foreground)
                    .child(state),
            )
            .child(
                div()
                    .id("goal-pane-elapsed")
                    .test_support()
                    .aria_label(elapsed.clone())
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(themes::muted_text(&colors))
                    .child(elapsed),
            );

        let mut details = vec![goal_meta_row(
            "goal-pane-tokens",
            "Tokens",
            snapshot.tokens_label(),
            &colors,
        )];
        if let Some(continuation) = snapshot.continuation_label() {
            details.push(goal_meta_row("goal-pane-continuation", "Continuation", continuation, &colors));
        }
        let pause_message = snapshot
            .pause_message
            .as_ref()
            .filter(|message| !message.trim().is_empty())
            .map(|message| warning_alert("goal-pane-pause-message", message.clone(), &colors));

        let body = div()
            .id("goal-pane-body")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(
                div()
                    .id("goal-pane-objective")
                    .test_support()
                    .aria_label(prepared.accessible_text.clone())
                    .text_sm()
                    .text_color(colors.foreground)
                    .child(render_markdown_with_style(
                        "goal-pane-objective-view".to_string(),
                        prepared.markdown,
                        false,
                        markdown_style(cx).with_foreground(colors.foreground),
                    )),
            )
            .children(pause_message)
            .child(div().flex().flex_col().gap_1().children(details))
            .child(self.render_goal_pane_actions(snapshot.state, cx));

        pane.child(header)
            .child(pane_divider("goal-pane-divider", false, &colors))
            .child(scroll_column("goal-scroll", &self.side_pane.goal_scroll, body))
            .into_any_element()
    }

    fn render_goal_pane_actions(&self, state: GoalState, cx: &mut Context<Self>) -> AnyElement {
        let clear_label = rust_i18n::t!("app.composer.goal_clear").to_string();
        let mut actions = div().flex().items_center().gap_2().child(
            desktop_ghost_button("goal-pane-clear")
                .icon(IconName::Trash)
                .label(clear_label.clone())
                .accessibility_label(clear_label)
                .small()
                .on_click(cx.listener(|this, _, window, cx| {
                    let _ = this.execute_goal_command("clear".to_string(), window, cx);
                })),
        );
        if matches!(state, GoalState::Active) {
            let label = rust_i18n::t!("app.composer.goal_pause").to_string();
            actions = actions.child(
                desktop_ghost_button("goal-pane-pause")
                    .icon(IconName::Pause)
                    .label(label.clone())
                    .accessibility_label(label)
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        let _ = this.execute_goal_command("pause".to_string(), window, cx);
                    })),
            );
        } else if matches!(state, GoalState::Paused | GoalState::Unknown) {
            let label = rust_i18n::t!("app.composer.goal_resume").to_string();
            actions = actions.child(
                desktop_ghost_button("goal-pane-resume")
                    .icon(IconName::Play)
                    .label(label.clone())
                    .accessibility_label(label)
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        let _ = this.execute_goal_command("resume".to_string(), window, cx);
                    })),
            );
        }
        actions.into_any_element()
    }
}

fn goal_meta_row(
    id: &'static str,
    label: &'static str,
    value: String,
    colors: &gpui_kit::component::theme::ThemeColor,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(format!("{label}: {value}"))
        .flex()
        .items_center()
        .gap_3()
        .text_sm()
        .child(
            div()
                .w(rems(7.5))
                .flex_shrink_0()
                .text_color(themes::muted_text(colors))
                .child(label),
        )
        .child(div().flex_1().min_w_0().truncate().text_color(colors.foreground).child(value))
        .into_any_element()
}
