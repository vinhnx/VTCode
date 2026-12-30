//! Actions on a fenced code block in Markdown.

use super::*;
use crate::desktop::{notifications, themes};

/// Fenced-code header row: the language tag (when the fence names one)
/// pinned left of the faded copy icon, sharing the block's top-right action
/// corner. Kit suppresses its own language label whenever custom actions
/// exist, so fences would otherwise lose the `rust`/`bash` cue entirely.
/// The tag shows the canonical language name (Kit's `language_name` alias
/// map: `rs` renders as `rust`, `sh` as `bash`), matching what the
/// highlighter actually resolves rather than the raw fence token.
pub(super) fn fenced_copy_action(
    id: impl Into<gpui_kit::ElementId>,
    lang: Option<SharedString>,
    code: String,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    use gpui_kit::Styled;

    let run_code = code.clone();
    let copy = move |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
        notifications::copied_to_clipboard(window, cx);
    };
    let theme = cx.theme();
    let command = lang
        .as_deref()
        .filter(|lang| is_shell_fence(lang) && !run_code.trim().is_empty())
        .map(|_| run_code);
    let lang = lang.filter(|lang| !lang.is_empty()).map(|lang| canonical_fence_language(&lang));
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        // Match Kit's pinned action corner: the actions wrapper already
        // paints the block background behind this row, so the label and
        // icon read as one header pill instead of floating text. The fill
        // comes from `code_background_color` (`secondary`, or the code theme's); keep
        // the pill on the same fill so the header reads as part of the
        // viewer, not a floating chip.
        .bg(code_background_color(cx))
        .rounded(theme.radius_lg)
        .when_some(lang, |row, lang| {
            row.child(
                div()
                    .font_family(theme.font_family.clone())
                    .text_xs()
                    .text_color(
                        themes::active_code_surface(cx)
                            .map_or_else(|| themes::muted_text(&theme.colors), |surface| surface.muted),
                    )
                    .child(lang),
            )
        })
        .children(command.map(|command| {
            code_action_button(
                "type-code",
                gpui_kit::assets::IconName::Terminal,
                rust_i18n::t!("app.side_pane.terminal_type_command").to_string(),
                false,
                move |window, cx| window.dispatch_action(Box::new(TypeInTerminal { command: command.clone() }), cx),
            )
        }))
        .child(code_action_button(
            id,
            gpui_kit::component::IconName::Copy,
            rust_i18n::t!("app.markdown.copy_code").to_string(),
            false,
            copy,
        ))
}

/// Whether a fence holds commands for a shell. A recorded session (`console`)
/// mixes prompts and output in, so it does not.
fn is_shell_fence(token: &str) -> bool {
    matches!(token.to_ascii_lowercase().as_str(), "bash" | "fish" | "sh" | "shell" | "zsh")
}

/// Canonical display name for a fence language token. Delegates to Kit's
/// `language_name` alias map, so the header tag agrees with the grammar the
/// highlighter resolves (`rs` renders as `rust`, `sh` as `bash`) by
/// construction — there is no mirrored table here to drift. Unknown tokens
/// pass through lowercased, matching Kit's `to_lowercase` fallback; empty
/// input yields no tag.
///
/// `code_fence_language` (extension -> token, for file paths) feeds this
/// function (token -> display name, for fence headers): `main.rs` resolves
/// to `rust` via the extension table, then renders as `rust` via Kit's
/// alias table. Alias tokens never hit the extension table.
pub(super) fn canonical_fence_language(token: &str) -> SharedString {
    gpui_kit::component::highlighter::language_name(token)
}

#[cfg(test)]
mod tests {
    use super::is_shell_fence;

    #[test]
    fn only_shell_fences_can_be_typed_in_the_terminal() {
        for token in ["bash", "sh", "zsh", "fish", "shell", "Bash"] {
            assert!(is_shell_fence(token), "{token}");
        }
        for token in ["", "console", "shell-session", "powershell", "rust", "text", "bash "] {
            assert!(!is_shell_fence(token), "{token}");
        }
    }
}
