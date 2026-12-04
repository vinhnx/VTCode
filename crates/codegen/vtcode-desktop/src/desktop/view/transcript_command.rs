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
    pub(super) fn render_tool_command(
        &self,
        item: &TranscriptItem,
        command: &gpui_kit::SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let command_copy = command.clone();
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

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(div().flex().justify_end().child(
                // Unified with markdown fences: faded icon-only copy that
                // idles at 0.1 opacity and restores on hover or focus.
                // Kept above the code surface (not a pinned block action)
                // so it stays above the first wrapped line without
                // painting over it, and stays reachable by keyboard.
                super::super::markdown::code_copy_button(
                    format!("copy-tool-command-{}", item.id),
                    rust_i18n::t!("app.markdown.copy_code").to_string(),
                    revealed,
                    move |window, app| {
                        app.write_to_clipboard(gpui_kit::ClipboardItem::new_string(command_copy.to_string()));
                        super::super::notifications::copied_to_clipboard(window, app);
                    },
                ),
            ))
            .child(
                div()
                    .id(format!("tool-command-surface-{}", item.id))
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(command.clone())
                    .child(
                        render_code_preview(format!("tool-command-{}", item.id), "command.sh", prompted, cx)
                            .style(
                                markdown_style(cx)
                                    .with_code_block(code_style)
                                    .with_code_background(colors.popover),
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
