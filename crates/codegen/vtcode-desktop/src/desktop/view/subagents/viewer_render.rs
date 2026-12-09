//! Read-only subagent transcript viewer panel.

use super::*;

impl DesktopView {
    pub(in crate::desktop::view) fn render_subagent_viewer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(viewer) = self.inspector.subagents.viewer.as_ref() else {
            return div().into_any_element();
        };
        let colors = cx.theme().colors;
        let loading = viewer.pending.as_ref().is_some_and(|(_, kind)| *kind != PageKind::Follow);
        let activity = self
            .subagent_entry(&viewer.child_session_id)
            .filter(|entry| entry.state.is_live())
            .map(|entry| preview_tail(&entry.preview, VIEWER_ACTIVITY_LINES))
            .filter(|tail| !tail.is_empty());
        let live = activity.is_some();
        let can_load_earlier = viewer.has_earlier && viewer.messages.len() < MAX_VIEWER_MESSAGES && !loading;
        let messages = viewer
            .messages
            .iter()
            .enumerate()
            .map(|(index, message)| {
                if message.role == "tool" {
                    // A tool call is one muted line, not a chat bubble.
                    return div()
                        .id(gpui_kit::SharedString::from(format!("subagent-message-{index}")))
                        .test_support()
                        .aria_label(message.text.clone())
                        .px_2()
                        .text_xs()
                        .text_color(colors.muted_foreground)
                        .truncate()
                        .child(message.text.clone())
                        .into_any_element();
                }
                let user = message.role == "user";
                let source: gpui_kit::SharedString = message.text.clone().into();
                let prepared = prepared_markdown(&source);
                div()
                    .id(gpui_kit::SharedString::from(format!("subagent-message-{index}")))
                    .test_support()
                    .aria_label(prepared.accessible_text.clone())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .when(user, |bubble| bubble.bg(colors.secondary))
                    .child(div().text_xs().text_color(colors.muted_foreground).child(if user {
                        "Message"
                    } else {
                        "Subagent"
                    }))
                    .child(render_markdown_with_style(
                        format!("subagent-message-text-{index}"),
                        prepared.markdown,
                        false,
                        markdown_style(cx),
                    ))
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let empty = messages.is_empty() && !loading && viewer.error.is_none();
        div()
            .id("subagent-viewer")
            .test_support()
            .track_focus(&viewer.focus)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(div().flex_1().min_w_0().truncate().font_medium().child(viewer.title.clone()))
                    .child(
                        desktop_ghost_button("subagent-viewer-refresh")
                            .label("Refresh")
                            .small()
                            .desktop_disabled(loading)
                            .on_click(cx.listener(|view, _, _, cx| {
                                // A manual read that cannot be sent reports it in the viewer.
                                let _ = view.request_subagent_page(PageKind::Newest, cx);
                            })),
                    )
                    .child(
                        desktop_ghost_button("close-subagent-viewer")
                            .label("Close")
                            .small()
                            .on_click(cx.listener(|view, _, window, cx| view.close_subagent_viewer(window, cx))),
                    ),
            )
            .child(
                div()
                    .id("subagent-viewer-readonly")
                    .test_support()
                    .px_3()
                    .text_sm()
                    .text_color(colors.muted_foreground)
                    .child("This chat is read-only. Message the subagent from the main thread."),
            )
            .when(viewer.has_earlier, |panel| {
                panel.child(
                    div().px_3().py_1().child(
                        desktop_ghost_button("subagent-viewer-earlier")
                            .label("Load earlier messages")
                            .small()
                            .desktop_disabled(!can_load_earlier)
                            .on_click(cx.listener(|view, _, _, cx| {
                                // A manual read that cannot be sent reports it in the viewer.
                                let _ = view.request_subagent_page(PageKind::Earlier, cx);
                            })),
                    ),
                )
            })
            .when(loading, |panel| {
                panel.child(
                    div()
                        .id("subagent-viewer-loading")
                        .test_support()
                        .px_3()
                        .text_sm()
                        .child("Loading transcript…"),
                )
            })
            .when_some(viewer.error.clone(), |panel, error| {
                panel.child(warning_alert("subagent-viewer-error", error, &colors))
            })
            .when(empty, |panel| {
                panel.child(div().px_3().text_sm().text_color(colors.muted_foreground).child(if live {
                    "No transcript has been saved yet. It appears here as the subagent runs."
                } else {
                    "No transcript has been saved yet. Refresh after the subagent makes progress."
                }))
            })
            .child(
                div()
                    .id("subagent-viewer-body")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&viewer.scroll)
                    .overflow_y_scroll()
                    .vertical_scrollbar(&viewer.scroll)
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(messages),
            )
            .when_some(activity, |panel, activity| {
                panel.child(
                    div()
                        .id("subagent-viewer-activity")
                        .test_support()
                        .aria_label(format!("Live activity: {activity}"))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(colors.border)
                        .child(div().text_xs().text_color(colors.muted_foreground).child("Live activity"))
                        .child(div().text_sm().whitespace_normal().child(activity)),
                )
            })
            .into_any_element()
    }
}
