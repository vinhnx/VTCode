//! One agent in the Activity tab: what it was asked, what it did, and a box to
//! send it more.

use super::*;
use crate::desktop::activity_tasks::{TaskRow, TaskSource, TaskState};
use crate::desktop::markdown::{prepared_markdown, render_markdown};
use crate::desktop::view::agent_view_state::AgentMessage;
use vtcode_desktop_protocol::{SubagentKind, SubagentRunState};

/// How much of a long prompt shows before "Show more".
const PROMPT_LINES: usize = 6;
const PROMPT_BYTES: usize = 600;

/// The start of `text`, when it is long enough to be cut.
fn prompt_lead(text: &str) -> Option<&str> {
    let by_lines = text
        .match_indices('\n')
        .nth(PROMPT_LINES - 1)
        .map_or(text.len(), |(end, _)| end);
    let end = text.floor_char_boundary(by_lines.min(PROMPT_BYTES));
    text.get(..end)
        .map(str::trim_end)
        .filter(|lead| lead.len() < text.trim_end().len())
}

impl DesktopView {
    pub(super) fn render_agent_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(agent) = self.activity.agent.as_ref() else {
            return div().into_any_element();
        };
        let colors = cx.theme().colors;
        let entry = self.activity.entry(&agent.id);
        let live = entry.is_some_and(|entry| entry.state.is_live());
        let task = entry.map(|entry| TaskRow {
            key: format!("service-{}", entry.id),
            source: TaskSource::Service {
                id: entry.id.clone(),
                kind: SubagentKind::Delegated,
            },
            title: entry.display_label.clone().into(),
            state: TaskState::from_service(entry),
        });
        let title = task.as_ref().map_or_else(|| "Agent".into(), |task| task.title.clone());
        let state = task.as_ref().map(|task| {
            let elapsed = self
                .task_elapsed(&task.source)
                .map(|elapsed| humanize_elapsed(i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)));
            [Some(activity::task_state_label(task.state)), elapsed]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ")
        });
        let stop = task.as_ref().and_then(|task| self.stop_task_button("agent-stop", task, cx));
        let back = rust_i18n::t!("app.side_pane.back_to_activity").to_string();
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .child(
                desktop_ghost_button("agent-back")
                    .icon(IconName::ArrowLeft)
                    .small()
                    .accessibility_label(back.clone())
                    .tooltip(back)
                    .on_click(cx.listener(|view, _, window, cx| view.close_agent_view(window, cx))),
            )
            .child(div().flex_1().min_w_0().truncate().font_medium().child(title))
            .children(state.map(|state| {
                div()
                    .id("agent-state")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(state.clone())
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(themes::muted_text(&colors))
                    .child(state)
            }))
            .children(stop);

        let mut content = div().w_full().min_w_0().flex().flex_col().gap_3().px_3().pb_3();
        if agent.has_earlier {
            content = content.child(
                div().flex().justify_center().child(
                    desktop_ghost_button("agent-earlier")
                        .label(rust_i18n::t!("app.transcript.load_earlier").to_string())
                        .xsmall()
                        .desktop_disabled(agent.loading())
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.request_agent_history(true);
                            cx.notify();
                        })),
                ),
            );
        }
        let shown: Vec<_> = agent
            .messages
            .iter()
            .filter(|message| !message.text.trim().is_empty())
            .collect();
        for (position, message) in shown.iter().enumerate() {
            let is_prompt = position == 0 && !agent.has_earlier && message.role == "user";
            content = content.child(render_agent_message(message, is_prompt, agent.prompt_expanded, &colors, cx));
        }
        if shown.is_empty() {
            let note = match (&agent.error, agent.loading()) {
                (_, true) => "Loading the agent's transcript…".to_owned(),
                (Some(error), false) => error.clone(),
                (None, false) => "The agent has said nothing yet.".to_owned(),
            };
            // The list's short preview stands in until there is a transcript.
            let preview = entry
                .map(|entry| entry.preview.clone())
                .filter(|preview| !preview.trim().is_empty());
            content = content
                .child(
                    div()
                        .id("agent-note")
                        .test_support()
                        .aria_label(note.clone())
                        .text_sm()
                        .text_color(themes::muted_text(&colors))
                        .child(note),
                )
                .children(
                    preview
                        .map(|preview| render_code_preview("agent-preview".into(), "output.txt", preview.into(), cx)),
                );
        }
        let failed = agent.error.is_some() && !agent.loading();
        let load_error = agent
            .error
            .clone()
            .filter(|_| failed && !shown.is_empty())
            .map(|error| warning_alert("agent-load-error", error, &colors));
        let accepts_messages = entry.is_some_and(|entry| entry.state != SubagentRunState::Closed);
        let sending = agent.sending.is_some();
        let empty_message = agent.input.read(cx).value().trim().is_empty();
        let composer = accepts_messages.then(|| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .children(
                    agent
                        .send_error
                        .clone()
                        .map(|error| accessible_error("agent-send-error", error, &colors)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Input::new(&agent.input)
                                .id("agent-message")
                                .flex_1()
                                .min_w_0()
                                .small()
                                .aria_label("Message this agent"),
                        )
                        .child(
                            desktop_secondary_button("agent-send")
                                .label("Send")
                                .small()
                                .desktop_disabled(sending || empty_message || self.backend.is_none())
                                .on_click(cx.listener(|view, _, _, cx| view.send_agent_message(cx))),
                        ),
                )
        });
        let pane = div()
            .id("side-pane-agent")
            .test_support()
            .track_focus(&agent.focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(header)
            .children(
                self.activity
                    .notice
                    .clone()
                    .map(|notice| warning_alert("activity-notice", notice, &colors)),
            )
            .children(load_error)
            .child(scroll_column("agent-scroll", &agent.scroll, content))
            .when(failed, |pane| {
                pane.child(
                    div().px_3().py_1().child(
                        desktop_secondary_button("agent-retry")
                            .label("Try again")
                            .xsmall()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.request_agent_history(false);
                                cx.notify();
                            })),
                    ),
                )
            })
            .children(composer)
            .into_any_element();
        if live {
            self.ensure_activity_tick(cx);
        }
        pane
    }

    /// From a transcript row to the agents its call started or spoke to.
    pub(in crate::desktop::view) fn agent_links(
        &self,
        item: &TranscriptItem,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        item.subagent_ids
            .iter()
            .filter_map(|id| Some((id, self.activity.entry(id)?.display_label.clone())))
            .map(|(id, name)| {
                pane_link(
                    desktop_ghost_button(format!("tool-open-agent-{}-{id}", item.id))
                        .label("Open agent")
                        .accessibility_label(format!("Open agent: {name}"))
                        .tooltip(name)
                        .xsmall(),
                    PaneTarget::Subagent { id: id.clone() },
                    self,
                    cx,
                )
                .into_any_element()
            })
            .collect()
    }
}

fn render_agent_message(
    message: &AgentMessage,
    is_prompt: bool,
    expanded: bool,
    colors: &gpui_kit::component::theme::ThemeColor,
    cx: &mut Context<DesktopView>,
) -> AnyElement {
    let id = format!("agent-message-{}", message.index);
    if message.role == "tool" {
        return div()
            .id(id)
            .test_support()
            .aria_label(message.text.clone())
            .truncate()
            .text_sm()
            .text_color(themes::muted_text(colors))
            .child(message.text.clone())
            .into_any_element();
    }
    let lead = is_prompt.then(|| prompt_lead(&message.text)).flatten();
    let prepared = match lead {
        Some(lead) if !expanded => prepared_markdown(&format!("{lead}…").into()),
        _ => message.prepared.clone(),
    };
    let toggle = lead.is_some().then(|| {
        desktop_ghost_button("agent-prompt-toggle")
            .label(if expanded { "Show less" } else { "Show more" })
            .xsmall()
            .aria_expanded(expanded)
            .on_click(cx.listener(|view, _, _, cx| {
                if let Some(agent) = view.activity.agent.as_mut() {
                    agent.prompt_expanded = !agent.prompt_expanded;
                }
                cx.notify();
            }))
    });
    div()
        .id(id.clone())
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(prepared.accessible_text)
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .items_start()
        .gap_1()
        .when(message.role == "user", |row| {
            row.p_3()
                .rounded_lg()
                .border_1()
                .border_color(themes::soft_edge_color(colors))
                .bg(colors.popover)
        })
        .child(render_markdown(format!("{id}-md"), prepared.markdown, false, cx))
        .children(toggle)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_long_prompt_is_cut() {
        assert_eq!(prompt_lead("Short prompt.\n"), None);
        assert_eq!(prompt_lead("1\n2\n3\n4\n5\n6"), None);
        assert_eq!(prompt_lead("1\n2\n3\n4\n5\n6\n7"), Some("1\n2\n3\n4\n5\n6"));
        let wide = "é".repeat(PROMPT_BYTES);
        assert_eq!(prompt_lead(&wide).map(str::len), Some(PROMPT_BYTES));
    }
}
