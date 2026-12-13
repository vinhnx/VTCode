//! Subagents tab rendering: the tab strip, the selected agent's panel with
//! collapsible details and its transcript, and transcript `View` links.
//!
//! Agent colors resolve through `themes::agent_accent` (theme hues only) and
//! are supplemental: every tab and header still names its state in text.
//! Live states shimmer, as the CLI's local-agents panel does.

use super::*;
use crate::desktop::themes::agent_accent;

/// Accent dot diameter beside an agent label.
const ACCENT_DOT: f32 = 8.0;

fn state_tone(state: protocol::SubagentRunState, colors: &gpui_kit::component::theme::ThemeColor) -> gpui_kit::Hsla {
    match state {
        protocol::SubagentRunState::Failed | protocol::SubagentRunState::Error => colors.danger,
        protocol::SubagentRunState::Completed => colors.success,
        _ => colors.muted_foreground,
    }
}

impl DesktopView {
    pub(in crate::desktop::view) fn render_utilities_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let active = self.inspector.subagents.utilities_tab;
        let live = self
            .inspector
            .subagents
            .entries
            .iter()
            .filter(|entry| entry.state.is_live())
            .count();
        let subagents_label = if live == 0 {
            rust_i18n::t!("app.subagents.tab").to_string()
        } else {
            rust_i18n::t!("app.subagents.tab_live", n = live).to_string()
        };
        div()
            .id("utilities-tabs")
            .test_support()
            .role(gpui_kit::Role::TabList)
            .flex()
            .gap_1()
            .pb_2()
            .child(
                desktop_ghost_button("utilities-tab-overview")
                    .label(rust_i18n::t!("app.subagents.overview_tab").to_string())
                    .small()
                    .toggled(active == UtilitiesTab::Overview)
                    .selected(active == UtilitiesTab::Overview)
                    .on_click(cx.listener(|view, _, _, cx| view.set_utilities_tab(UtilitiesTab::Overview, cx))),
            )
            .child(
                desktop_ghost_button("utilities-tab-subagents")
                    .label(subagents_label.clone())
                    .accessibility_label(subagents_label)
                    .small()
                    .toggled(active == UtilitiesTab::Subagents)
                    .selected(active == UtilitiesTab::Subagents)
                    .on_click(cx.listener(|view, _, _, cx| view.set_utilities_tab(UtilitiesTab::Subagents, cx))),
            )
            .into_any_element()
    }

    /// The agent's accent dot, or a neutral one when its token names no hue.
    fn subagent_accent_dot(&self, entry: &protocol::SubagentSummary, cx: &App) -> gpui_kit::Div {
        let colors = cx.theme().colors;
        let accent = entry
            .color
            .as_deref()
            .and_then(|token| agent_accent(token, &colors, colors.background))
            .unwrap_or(colors.muted_foreground);
        div().flex_none().size(px(ACCENT_DOT)).rounded_full().bg(accent)
    }

    /// A state label: shimmering while the agent works, tinted once settled.
    fn subagent_state_label(&self, id: String, entry: &protocol::SubagentSummary, cx: &App) -> AnyElement {
        let colors = cx.theme().colors;
        let status = state_label(entry.state, entry.exit_code);
        if entry.state.is_live() {
            shimmer_label(id, status, colors.muted_foreground, cx)
        } else {
            div()
                .text_color(state_tone(entry.state, &colors))
                .child(status)
                .into_any_element()
        }
    }

    pub(in crate::desktop::view) fn render_subagents_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let state = &self.inspector.subagents;
        let panel = div()
            .id("subagents-list")
            .test_support()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2();
        let Some(selected) = state.selected_entry() else {
            return panel
                .child(
                    div()
                        .id("subagents-empty")
                        .test_support()
                        .py_2()
                        .text_sm()
                        .text_color(colors.muted_foreground)
                        .child(rust_i18n::t!("app.subagents.empty").to_string()),
                )
                .into_any_element();
        };
        let tabs = state.entries.iter().enumerate().map(|(index, entry)| {
            let active = entry.id == selected.id;
            let status = state_label(entry.state, entry.exit_code);
            let label: AnyElement = if entry.state.is_live() {
                shimmer_label(format!("subagent-tab-label-{index}"), entry.display_label.clone(), colors.foreground, cx)
            } else {
                div().child(entry.display_label.clone()).into_any_element()
            };
            let id = entry.id.clone();
            desktop_ghost_button(gpui_kit::SharedString::from(format!("subagent-tab-{index}")))
                .small()
                .toggled(active)
                .selected(active)
                .accessibility_label(format!("{}: {status}", entry.display_label))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(self.subagent_accent_dot(entry, cx))
                        .child(label),
                )
                .on_click(cx.listener(move |view, _, _, cx| view.select_subagent(id.clone(), cx)))
                .into_any_element()
        });
        panel
            .child(
                div()
                    .id("subagent-tabs")
                    .test_support()
                    .role(gpui_kit::Role::TabList)
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(tabs.collect::<Vec<_>>()),
            )
            .child(self.render_subagent_tab(selected, cx))
            .when(state.truncated, |panel| {
                panel.child(
                    div().text_xs().text_color(colors.muted_foreground).child(
                        rust_i18n::t!("app.subagents.truncated", n = protocol::MAX_SUBAGENT_ENTRIES).to_string(),
                    ),
                )
            })
            .into_any_element()
    }

    /// The selected tab: a header that collapses the details, then the
    /// transcript filling the rest of the pane.
    fn render_subagent_tab(&self, entry: &protocol::SubagentSummary, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let collapsed = self.inspector.subagents.details_collapsed;
        let toggle_label = if collapsed {
            rust_i18n::t!("app.subagents.show_details").to_string()
        } else {
            rust_i18n::t!("app.subagents.hide_details").to_string()
        };
        let preview = preview_tail(&entry.preview, DETAILS_PREVIEW_LINES);
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(self.subagent_accent_dot(entry, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_medium()
                    .child(entry.display_label.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(kind_label(entry.kind)),
            )
            .child(
                div()
                    .text_xs()
                    .child(self.subagent_state_label("subagent-panel-state".into(), entry, cx)),
            )
            .child(
                desktop_ghost_button("subagent-details-toggle")
                    .icon(if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .small()
                    .tooltip(toggle_label.clone())
                    .accessibility_label(toggle_label)
                    .aria_expanded(!collapsed)
                    .on_click(cx.listener(|view, _, _, cx| view.toggle_subagent_details(cx))),
            );
        let details = div()
            .id("subagent-details")
            .test_support()
            .flex()
            .flex_col()
            .gap_1()
            .when_some(entry.summary.clone(), |details, summary| {
                details.child(div().text_xs().text_color(colors.muted_foreground).child(summary))
            })
            .when(!preview.is_empty(), |details| {
                details.child(
                    div()
                        .id("subagent-details-preview")
                        .test_support()
                        .aria_label(
                            rust_i18n::t!("app.subagents.live_activity_aria", activity = preview.clone()).to_string(),
                        )
                        .text_xs()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_color(colors.muted_foreground)
                        .whitespace_normal()
                        .child(preview),
                )
            });
        div()
            .id("subagent-panel")
            .test_support()
            .role(gpui_kit::Role::TabPanel)
            .aria_label(entry.display_label.clone())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_md()
            .bg(colors.secondary)
            .child(header)
            .when(!collapsed, |panel| panel.child(details))
            .child(match entry.session_id {
                Some(_) => self.render_subagent_transcript(cx),
                None => div()
                    .id("subagent-no-transcript")
                    .test_support()
                    .text_sm()
                    .text_color(colors.muted_foreground)
                    .child(rust_i18n::t!("app.subagents.no_transcript").to_string())
                    .into_any_element(),
            })
            .into_any_element()
    }

    fn render_subagent_transcript(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let Some(viewer) = self.inspector.subagents.viewer.as_ref() else {
            return div().into_any_element();
        };
        let loading = viewer.pending.as_ref().is_some_and(|(_, kind)| *kind != PageKind::Follow);
        let live = self
            .subagent_entry(&viewer.child_session_id)
            .is_some_and(|entry| entry.state.is_live());
        let can_load_earlier = viewer.has_earlier && viewer.messages.len() < MAX_VIEWER_MESSAGES && !loading;
        let messages = viewer
            .messages
            .iter()
            .enumerate()
            .map(|(index, message)| render_subagent_message(index, message, cx))
            .collect::<Vec<_>>();
        let empty = messages.is_empty() && !loading && viewer.error.is_none();
        div()
            .id("subagent-viewer")
            .test_support()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_1()
            .border_t_1()
            .border_color(colors.border)
            .pt_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("subagent-viewer-readonly")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(rust_i18n::t!("app.subagents.read_only").to_string()),
                    )
                    .when(viewer.has_earlier, |bar| {
                        bar.child(
                            desktop_ghost_button("subagent-viewer-earlier")
                                .label(rust_i18n::t!("app.subagents.load_earlier").to_string())
                                .small()
                                .desktop_disabled(!can_load_earlier)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    // A manual read that cannot be sent reports it in the transcript.
                                    let _ = view.request_subagent_page(PageKind::Earlier, cx);
                                })),
                        )
                    })
                    .child(
                        desktop_ghost_button("subagent-viewer-refresh")
                            .label(rust_i18n::t!("app.subagents.refresh").to_string())
                            .small()
                            .desktop_disabled(loading)
                            .on_click(cx.listener(|view, _, _, cx| {
                                // A manual read that cannot be sent reports it in the transcript.
                                let _ = view.request_subagent_page(PageKind::Newest, cx);
                            })),
                    ),
            )
            .when(loading, |panel| {
                panel.child(
                    div()
                        .id("subagent-viewer-loading")
                        .test_support()
                        .text_sm()
                        .child(shimmer_label(
                            "subagent-viewer-loading-label",
                            rust_i18n::t!("app.subagents.loading").to_string(),
                            colors.muted_foreground,
                            cx,
                        )),
                )
            })
            .when_some(viewer.error.clone(), |panel, error| {
                panel.child(warning_alert("subagent-viewer-error", error, &colors))
            })
            .when(empty, |panel| {
                panel.child(div().text_sm().text_color(colors.muted_foreground).child(if live {
                    rust_i18n::t!("app.subagents.empty_live").to_string()
                } else {
                    rust_i18n::t!("app.subagents.empty_idle").to_string()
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
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(messages),
            )
            .into_any_element()
    }

    /// Transcript links for the children an `agent` row addressed. Only
    /// children the live list still reports get a link, so a restored row
    /// for a vanished child renders nothing rather than a broken affordance.
    /// A link opens that child's tab in Utilities > Subagents.
    pub(in crate::desktop::view) fn render_agent_target_links(
        &self,
        item_id: &str,
        targets: &[gpui_kit::SharedString],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let links = targets
            .iter()
            .filter_map(|target| {
                self.inspector
                    .subagents
                    .entries
                    .iter()
                    .find(|entry| entry.id == target.as_ref() && entry.session_id.is_some())
            })
            .enumerate()
            .map(|(index, entry)| {
                let id = entry.id.clone();
                let label = &entry.display_label;
                desktop_ghost_button(gpui_kit::SharedString::from(format!("agent-transcript-{item_id}-{index}")))
                    .label(rust_i18n::t!("app.subagents.view", label = label).to_string())
                    .accessibility_label(rust_i18n::t!("app.subagents.view_aria", label = label).to_string())
                    .small()
                    .on_click(cx.listener(move |view, _, _, cx| view.show_subagent(id.clone(), cx)))
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        (!links.is_empty()).then(|| {
            div()
                .id(gpui_kit::SharedString::from(format!("agent-transcript-links-{item_id}")))
                .test_support()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(links)
                .into_any_element()
        })
    }
}

/// One transcript message: tool calls as a muted line, turns as bubbles.
fn render_subagent_message(index: usize, message: &SessionHistoryMessage, cx: &App) -> AnyElement {
    let colors = cx.theme().colors;
    let id = gpui_kit::SharedString::from(format!("subagent-message-{index}"));
    if message.role == "tool" {
        return div()
            .id(id)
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
        .id(id)
        .test_support()
        .aria_label(prepared.accessible_text.clone())
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded_md()
        .bg(if user { colors.background } else { colors.secondary })
        .child(div().text_xs().text_color(colors.muted_foreground).child(if user {
            rust_i18n::t!("app.subagents.role_message").to_string()
        } else {
            rust_i18n::t!("app.subagents.role_subagent").to_string()
        }))
        .child(render_markdown_with_style(
            format!("subagent-message-text-{index}"),
            prepared.markdown,
            false,
            markdown_style(cx),
        ))
        .into_any_element()
}
