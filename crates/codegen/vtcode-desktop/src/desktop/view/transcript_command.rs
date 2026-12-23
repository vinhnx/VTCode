//! Command detail surface for expanded transcript tool rows.
//!
//! The card reads like a shell invocation: a `$` prompt, the command in the
//! code font, and a quiet disclosure for long commands. Continuation lines
//! align under the command text, not under the prompt; the prompt and indent
//! are presentation only, so copy and assistive technology keep the raw
//! command. The code preview keeps the shared height cap — the disclosure,
//! not an unbounded block, owns the rest of a long command.

use super::*;

/// Command lines shown before the reader opts into the full command.
const COLLAPSED_COMMAND_LINES: usize = 3;
const OUTPUT_LINE_HEIGHT: f32 = 1.25;
const OUTPUT_VISIBLE_LINES: f32 = 8.0;

fn scroll_command_output(scroll: &ScrollHandle, target: Pixels) {
    let offset = scroll.offset();
    scroll.set_offset(point(offset.x, target.clamp(-scroll.max_offset().y, px(0.))));
}

/// What the card paints, plus whether a disclosure is needed. Derived in one
/// pass over the command so the preview and the disclosure cannot disagree
/// about where the cutoff sits.
pub(super) struct CommandPreview {
    pub visible: String,
    pub has_more: bool,
}

pub(super) fn command_preview(command: &str, expanded: bool) -> CommandPreview {
    let mut lines = command.lines();
    let head: Vec<&str> = lines.by_ref().take(COLLAPSED_COMMAND_LINES).collect();
    let has_more = lines.next().is_some();
    CommandPreview {
        visible: if has_more && !expanded {
            head.join("\n")
        } else {
            command.to_string()
        },
        has_more,
    }
}

/// Prefix the first line with a shell prompt and hang the rest under the
/// command text. Both are presentation-only: callers keep the raw command for
/// copy and assistive technology. `lines()` is used so a trailing newline does
/// not paint a phantom indented blank line and CRLF endings are normalized.
pub(super) fn prompt_command(visible: &str) -> String {
    let lines: Vec<&str> = visible.lines().collect();
    let mut prompted = String::with_capacity(visible.len() + 2 + lines.len() * 2);
    for (index, line) in lines.into_iter().enumerate() {
        if index > 0 {
            prompted.push('\n');
        }
        prompted.push_str(if index == 0 { "$ " } else { "  " });
        prompted.push_str(line);
    }
    prompted
}

impl DesktopView {
    pub(super) fn command_output_scroll(
        &mut self,
        index: usize,
        output: Option<&gpui_kit::SharedString>,
        cx: &mut Context<Self>,
    ) -> Option<(ScrollHandle, FocusHandle)> {
        let item = self.transcript.get(index)?;
        if item.command.is_none() || !item.expanded {
            return None;
        }
        let output = output?;
        // Borrow-first lookups: the common (already-registered) frame never
        // clones the row id; only the insert path pays for the owned key.
        let scrolls = &mut self.transcript_view.command_output_scrolls;
        if !scrolls.contains_key(item.id.as_str()) && scrolls.len() >= super::super::transcript::MAX_TRANSCRIPT_ITEMS {
            let live_ids: HashSet<_> = self.transcript.items().map(|item| item.id.as_str()).collect();
            scrolls.retain(|id, _| live_ids.contains(id.as_str()));
        }
        if !scrolls.contains_key(item.id.as_str()) {
            let _previous = scrolls.insert(
                item.id.clone(),
                transcript_view_state::CommandOutputScroll {
                    handle: ScrollHandle::default(),
                    focus: cx.focus_handle().tab_stop(true),
                    seen: None,
                },
            );
        }
        let state = scrolls.get_mut(item.id.as_str())?;
        if state.seen.as_ref() != Some(output) {
            let pinned = state.handle.offset().y + state.handle.max_offset().y <= px(1.);
            if pinned {
                state.handle.scroll_to_bottom();
            }
            state.seen = Some(output.clone());
        }
        Some((state.handle.clone(), state.focus.clone()))
    }

    pub(super) fn render_command_output(
        &self,
        item: &TranscriptItem,
        output: gpui_kit::SharedString,
        scroll: &(ScrollHandle, FocusHandle),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let output = crate::desktop::output_tail::output_with_truncation_notice(&output, item.output_truncated);
        let font_size = cx.theme().mono_font_size;
        // GPUI rounds resolved line heights to pixels before laying out text.
        let line_height = (font_size * OUTPUT_LINE_HEIGHT).round();
        let (scroll, focus) = scroll;
        let keyboard_scroll = scroll.clone();
        let focus_color = cx.theme().colors.accent.opacity(0.2);
        div()
            .id(format!("tool-output-{}", item.id))
            .lock_scroll_axis()
            .test_support()
            .role(gpui_kit::Role::Label)
            .aria_label(output.clone())
            .track_focus(focus)
            .focus_visible(move |style| style.bg(focus_color))
            .on_action({
                let scroll = scroll.clone();
                cx.listener(move |_, _: &TranscriptPrevious, _, cx| {
                    scroll_command_output(&scroll, scroll.offset().y + line_height);
                    cx.notify();
                })
            })
            .on_action({
                let scroll = scroll.clone();
                cx.listener(move |_, _: &TranscriptNext, _, cx| {
                    scroll_command_output(&scroll, scroll.offset().y - line_height);
                    cx.notify();
                })
            })
            .on_action({
                let scroll = scroll.clone();
                cx.listener(move |_, _: &TranscriptFirst, _, cx| {
                    scroll_command_output(&scroll, px(0.));
                    cx.notify();
                })
            })
            .on_action({
                let scroll = scroll.clone();
                cx.listener(move |_, _: &TranscriptLast, _, cx| {
                    scroll_command_output(&scroll, -scroll.max_offset().y);
                    cx.notify();
                })
            })
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, _, cx| {
                let modifiers = event.keystroke.modifiers;
                if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
                    return;
                }
                let max = keyboard_scroll.max_offset().y;
                if max <= px(0.) {
                    return;
                }
                let offset = keyboard_scroll.offset();
                let next = match key::Named::parse(event.keystroke.key.as_str()) {
                    Some(key::Named::Up) => offset.y + line_height,
                    Some(key::Named::Down) => offset.y - line_height,
                    Some(key::Named::PageUp) => offset.y + line_height * OUTPUT_VISIBLE_LINES,
                    Some(key::Named::PageDown) => offset.y - line_height * OUTPUT_VISIBLE_LINES,
                    Some(key::Named::Home) => px(0.),
                    Some(key::Named::End) => -max,
                    _ => return,
                };
                scroll_command_output(&keyboard_scroll, next);
                cx.stop_propagation();
                cx.notify();
            }))
            .w_full()
            .min_w_0()
            .pl_1()
            .mt_1()
            .max_h(line_height * OUTPUT_VISIBLE_LINES)
            .track_scroll(scroll)
            .overflow_y_scroll()
            .vertical_scrollbar(scroll)
            .whitespace_normal()
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(font_size)
            .line_height(line_height)
            .text_color(themes::muted_text(&cx.theme().colors))
            .child(render_output_text(&output))
    }

    pub(super) fn render_tool_command(
        &self,
        item: &TranscriptItem,
        command: &gpui_kit::SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (command_copy, command_typed) = (command.clone(), command.clone());
        let view = cx.entity().downgrade();
        let revealed = self.transcript_row_revealed(item.id.as_str());
        let colors = cx.theme().colors;
        let expanded = item.command_expanded;
        let preview = command_preview(command, expanded);
        // Paint the prompt inside the code block so continuation lines keep
        // the same indent as the command itself. The accessible label still
        // carries the exact command, without the presentation prefix.
        let prompted: gpui_kit::SharedString = prompt_command(&preview.visible).into();

        // Refine the shared capped code-block style: replacing it would drop
        // the height cap and leave a long command unbounded in the transcript.
        // The background matches the surrounding card so the command reads as
        // text on one surface instead of a nested code tile.
        // Kit normally gives a code block its own border and 16px padding.
        // Flatten those here so the prompt lines up with the disclosure and
        // captured output on the shared card surface. The remaining 4px left
        // inset matches the xsmall ghost button's own horizontal inset.
        let code_style = div()
            .whitespace_normal()
            .border_0()
            .px_0()
            .pl_1()
            .pt_0()
            .pb_0()
            .refine_style(&code_block_style(cx))
            .style()
            .clone();
        let toggle_id = item.id.clone();
        let toggle_label = if expanded {
            rust_i18n::t!("app.transcript.hide_full_command").to_string()
        } else {
            rust_i18n::t!("app.transcript.show_full_command").to_string()
        };

        let command_style = markdown_style(cx)
            .with_code_block(code_style)
            .with_code_background(colors.popover);
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_1()
                    .child(super::super::markdown::code_action_button(
                        format!("terminal-tool-command-{}", item.id),
                        IconName::Terminal,
                        rust_i18n::t!("app.side_pane.terminal_type_command").to_string(),
                        revealed,
                        move |window, app| {
                            let _typed = view.update(app, |view, cx| view.type_in_terminal(&command_typed, window, cx));
                        },
                    ))
                    .child(
                        // Unified with markdown fences: faded icon-only copy that
                        // idles at 0.1 opacity and restores on hover or focus.
                        // Kept above the code surface (not a pinned block action)
                        // so it stays above the first wrapped line without
                        // painting over it, and stays reachable by keyboard.
                        super::super::markdown::code_action_button(
                            format!("copy-tool-command-{}", item.id),
                            IconName::Copy,
                            rust_i18n::t!("app.markdown.copy_code").to_string(),
                            revealed,
                            move |window, app| {
                                app.write_to_clipboard(gpui_kit::ClipboardItem::new_string(command_copy.to_string()));
                                super::super::notifications::copied_to_clipboard(window, app);
                            },
                        ),
                    ),
            )
            .child(
                div()
                    .id(format!("tool-command-surface-{}", item.id))
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(command.clone())
                    .child(
                        render_code_preview_with_style(
                            format!("tool-command-{}", item.id),
                            "command.sh",
                            prompted,
                            command_style,
                        )
                        .code_block_actions(|_, _, _| div()),
                    ),
            )
            .when(preview.has_more, |surface| {
                surface.child(
                    desktop_ghost_button(format!("tool-command-expand-{}", item.id))
                        .accessibility_label(toggle_label.clone())
                        .tooltip(toggle_label.clone())
                        .xsmall()
                        .text_color(themes::muted_text(&colors))
                        .toggled(expanded)
                        .child(toggle_label)
                        .child(transcript_icon_slot(
                            Icon::new(if expanded {
                                IconName::ChevronUp
                            } else {
                                IconName::ChevronDown
                            })
                            .xsmall(),
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.transcript.toggle_tool_command(&toggle_id);
                            cx.notify();
                        })),
                )
            })
    }
}
