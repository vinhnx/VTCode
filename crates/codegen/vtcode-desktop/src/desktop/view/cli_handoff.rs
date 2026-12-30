//! CLI handoff card: continue the selected thread in a terminal as an
//! independent fork.
//!
//! One shared action behind the thread-header button, `/cli`, and the ⌘K
//! palette entry. The command comes from the settings terminal row builder so
//! both surfaces can never disagree. The terminal chosen in Settings opens at
//! the workspace with the command copied for pasting.
use super::*;
use crate::desktop::files;

/// Hints under the fork command. English literals: the repo does not add
/// locale keys without full native-quality translations, and the command
/// itself is locale-independent.
const HANDOFF_PASTE_HINT: &str =
    "Paste in any terminal to continue this thread as an independent copy. Opening a terminal copies it automatically.";
const HANDOFF_COPIED_STATUS: &str = "Copied \u{2014} paste it in the terminal to continue this thread.";
const HANDOFF_RUNNING_SUFFIX: &str = " A turn is running; the copy includes only completed turns.";

/// A running turn discloses that the fork is cut from the last archive, not
/// the in-flight turn.
fn handoff_hint(running: bool) -> String {
    if running {
        format!("{HANDOFF_PASTE_HINT}{HANDOFF_RUNNING_SUFFIX}")
    } else {
        HANDOFF_PASTE_HINT.to_string()
    }
}

const NO_SESSION_ERROR: &str = "Select a thread first to continue it in the CLI.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CliHandoff {
    pub(super) session_id: String,
    pub(super) command: String,
}

impl DesktopView {
    /// Whether a composer handoff CTA can act: a thread is selected and the
    /// service/workspace are ready. A running turn still allows handoff; the
    /// card discloses that the fork carries only completed turns.
    pub(super) fn cli_handoff_available(&self) -> bool {
        self.selected_session_id.is_some() && self.submit_allowed()
    }

    /// Open the handoff card for the selected thread. Idempotent: reopening
    /// refreshes the command when the selection changed.
    pub(super) fn open_cli_handoff(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.selected_session_id.clone() else {
            self.cli_handoff = None;
            self.error = Some(NO_SESSION_ERROR.to_string());
            cx.notify();
            return;
        };
        let command = Self::terminal_command_for_session(Some(&session_id));
        self.cli_handoff = Some(CliHandoff { session_id, command });
        cx.notify();
    }

    pub(super) fn dismiss_cli_handoff(&mut self, cx: &mut Context<Self>) {
        self.cli_handoff = None;
        cx.notify();
    }

    /// Adjust the service slash catalog for this client after every refresh:
    /// append the desktop-only `/cli` (the CLI has no such command, so the
    /// service never sends it) and drop `/desktop` (natively intercepted as
    /// an already-here notice; suggesting it would promise a second window).
    /// Descriptions stay English like the service set.
    pub(super) fn localize_slash_catalog(&mut self) {
        let cli = composer_controls::SlashCommandName::Cli.as_str();
        let desktop = composer_controls::SlashCommandName::Desktop.as_str();
        self.composer_panel.slash_commands.retain(|command| command.name != desktop);
        if !self.composer_panel.slash_commands.iter().any(|command| command.name == cli) {
            self.composer_panel.slash_commands.push(protocol::SlashCommandInfo {
                name: cli.to_string(),
                description: "Continue the selected thread in the CLI".to_string(),
                aliases: Vec::new(),
            });
        }
    }

    /// Copy the fork command, then open the chosen terminal at the workspace.
    /// The copy comes first, so a failed launch still leaves a working paste.
    /// A missing selection reports through the refresh.
    pub(super) fn open_cli_handoff_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_cli_handoff(cx);
        let Some(handoff) = self.cli_handoff.clone() else {
            return;
        };
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(handoff.command));
        super::super::notifications::copied_to_clipboard(window, cx);
        self.status = HANDOFF_COPIED_STATUS.to_string();
        cx.notify();
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let terminal = self.preferences.cli_terminal().external_editor();
        self.cli_handoff_launch = Some(cx.spawn(async move |view, cx| {
            let result = cx
                .background_spawn(async move { files::open_terminal(&workspace, terminal) })
                .await;
            let _updated = view.update(cx, |view, cx| {
                if let Err(error) = result {
                    view.error = Some(error);
                    cx.notify();
                }
            });
        }));
    }

    /// Composer card mirroring the retained-submission panel: title, command,
    /// hint, and copy / open-terminal / dismiss actions.
    pub(super) fn render_cli_handoff_card(&self, handoff: &CliHandoff, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let copy_command = handoff.command.clone();
        let hint = handoff_hint(self.running);
        div()
            .w_full()
            .rounded_md()
            .border_1()
            .border_color(themes::hairline(colors.popover, colors.foreground))
            .bg(colors.popover)
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(row_title(rust_i18n::t!(i18n::SETTINGS_CONNECTIONS_TERMINAL).to_string(), &colors))
            .child(div().id("cli-handoff-command").test_support().child(handoff.command.clone()))
            .child(
                div()
                    .id("cli-handoff-hint")
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(hint.clone())
                    .child(hint),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        desktop_primary_button("cli-handoff-terminal")
                            .label(rust_i18n::t!(i18n::SETTINGS_CONNECTIONS_TERMINAL).to_string())
                            .on_click(cx.listener(|view, _, window, cx| view.open_cli_handoff_terminal(window, cx))),
                    )
                    .child(
                        desktop_secondary_button("cli-handoff-copy")
                            .label(rust_i18n::t!(i18n::FILE_PREVIEW_COPY).to_string())
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(copy_command.clone()));
                                super::super::notifications::copied_to_clipboard(window, cx);
                            }),
                    )
                    .child(
                        desktop_secondary_button("cli-handoff-dismiss")
                            .label(rust_i18n::t!("app.composer.dismiss").to_string())
                            .on_click(cx.listener(|view, _, _, cx| view.dismiss_cli_handoff(cx))),
                    ),
            )
    }
}
