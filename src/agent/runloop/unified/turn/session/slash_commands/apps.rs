use crate::agent::runloop::ui_list;
use crate::agent::runloop::ui_list::Tone;
use crate::agent::runloop::unified::turn::session::ask::TextQuestion;
use std::path::Path;

use anyhow::Result;
use vtcode_commons::resolve_editor_target;
use vtcode_core::config::EditorToolConfig;
use vtcode_core::config::loader::ConfigManager;
use vtcode_tui_runtime::terminal_setup::terminal_app::{EditorLaunchConfig, TerminalAppLauncher};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{
    InlineListItem, InlineListSelection, ListOverlayRequest, TransientRequest, TransientSubmission, WizardStep,
};

use vtcode_core::hooks::SessionEndReason;

use super::{Session, SlashCommandControl};
use crate::agent::runloop::unified::external_editor::run_blocking_with_event_loop_suspended;
use crate::agent::runloop::unified::external_url_guard::{
    ExternalUrlGuardContext, ExternalUrlOpenOutcome, request_external_url_open,
};
use crate::agent::runloop::unified::overlay_prompt::{OverlayWaitOutcome, show_overlay_and_wait};
use crate::agent::runloop::unified::palettes::{ActivePalette, refresh_runtime_config};
use crate::agent::runloop::unified::settings_interactive::{
    create_settings_palette_state, resolve_settings_view_path, show_settings_palette,
};
use crate::agent::runloop::unified::url_guard::open_external_url;

const DOCS_URL: &str = "https://deepwiki.com/vinhnx/vtcode";
const FEEDBACK_URL: &str = "https://github.com/vinhnx/VTCode/issues/new/choose";
const DONATE_URL: &str = "https://buymeacoffee.com/vinhnx";
const PROJECT_URL: &str = "https://github.com/sponsors/vinhnx";
const EXTERNAL_EDITOR_TITLE: &str = "External Editor";
const FILE_OPENER_SETTINGS_PATH: &str = "file_opener";
const EDITOR_ENABLED_ID: &str = "tools_editor_enabled";
const EDITOR_PRESET_ID: &str = "tools_editor_preset";
const EDITOR_SUSPEND_ID: &str = "tools_editor_suspend";
const EDITOR_FOLLOW_UP_ID: &str = "tools_editor_follow_up";
const WORKFLOW_ENABLED: &str = "enabled";
const WORKFLOW_DISABLED: &str = "disabled";
const WORKFLOW_DONE: &str = "done";
const WORKFLOW_FILE_OPENER: &str = "file_opener";

pub(crate) async fn handle_new_session(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    s.renderer.line(MessageStyle::Info, "Starting new session...")?;
    // Instant feedback before the teardown + re-bootstrap gap: the fresh
    // prompt can take seconds to rebuild (registry + hydrate + MCP), so
    // paint the transition state now. Otherwise `/new` looks untriggered
    // while the old transcript sits frozen through teardown.
    s.handle
        .set_activity_state(vtcode_commons::ui_protocol::ActivityState::PreparingFreshExecutionThread);
    s.handle.force_redraw();
    Ok(SlashCommandControl::BreakWithReason(SessionEndReason::NewSession))
}

/// Headless browser open for an explicitly typed command: there is no surface to
/// confirm on, and waiting on the guard modal would wedge the turn until
/// cancel. The slash command itself is the user intent, so open directly and
/// report the outcome as text.
fn report_direct_url_open(renderer: &mut AnsiRenderer, url: &str, opened: &str) -> Result<()> {
    match open_external_url(url) {
        Ok(()) => {
            renderer.line(MessageStyle::Info, &format!("{opened}: {url}"))?;
        }
        Err(err) => {
            renderer.line(MessageStyle::Error, &format!("Failed to open browser: {err}"))?;
            renderer.line(MessageStyle::Info, &format!("Please visit: {url}"))?;
        }
    }
    renderer.line_if_not_empty(MessageStyle::Output)?;
    Ok(())
}

pub(crate) async fn handle_open_docs(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    open_link(s, DOCS_URL, "Opening documentation in browser", "documentation").await
}

pub(crate) async fn handle_open_feedback(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    open_link(s, FEEDBACK_URL, "Opening a new GitHub issue", "feedback").await
}

async fn open_link(s: &mut Session<'_>, url: &str, opening: &str, name: &str) -> Result<SlashCommandControl> {
    if !s.renderer.supports_inline_ui() {
        report_direct_url_open(&mut s.renderer, url, opening)?;
        return Ok(SlashCommandControl::Continue);
    }
    let outcome = request_external_url_open(
        ExternalUrlGuardContext::new(&s.handle, &mut s.session, &s.ctrl_c_state, &s.ctrl_c_notify),
        url,
    )
    .await?;
    match outcome {
        ExternalUrlOpenOutcome::Opened => s.renderer.line(MessageStyle::Info, &format!("{opening}: {url}"))?,
        ExternalUrlOpenOutcome::OpenFailed(err) => {
            s.renderer
                .line(MessageStyle::Error, &format!("Failed to open browser: {err}"))?;
            s.renderer.line(MessageStyle::Info, &format!("Please visit: {url}"))?;
        }
        ExternalUrlOpenOutcome::Cancelled => s
            .renderer
            .line(MessageStyle::Info, &format!("Cancelled opening the {name} link."))?,
        ExternalUrlOpenOutcome::Exit => {
            return Ok(SlashCommandControl::BreakWithReason(SessionEndReason::Exit));
        }
        ExternalUrlOpenOutcome::Unsupported => s
            .renderer
            .line(MessageStyle::Error, &format!("Blocked unsupported {name} link target."))?,
    }
    s.renderer.line_if_not_empty(MessageStyle::Output)?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_open_donate_links(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    s.renderer.line(
        MessageStyle::Info,
        "I build VT Code in my spare time. It supports open-weight models and will stay open source, no matter what. If it has saved you some time, you can buy me a coffee:",
    )?;
    // Two link targets and no picker: print both instead of opening either
    // unprompted or wedging the turn on a selection modal.
    if !s.renderer.supports_inline_ui() {
        s.renderer.line(MessageStyle::Info, "Support VT Code in your browser:")?;
        s.renderer.line(MessageStyle::Output, &format!("Coffee: {DONATE_URL}"))?;
        s.renderer.line(MessageStyle::Output, &format!("Project: {PROJECT_URL}"))?;
        s.renderer.line_if_not_empty(MessageStyle::Output)?;
        return Ok(SlashCommandControl::Continue);
    }
    let request = TransientRequest::List(ListOverlayRequest {
        title: "Support VT Code".to_string(),
        lines: vec![
            "Choose a link to open in your browser.".to_string(),
            format!("Coffee: {DONATE_URL}"),
            format!("Project: {PROJECT_URL}"),
        ],
        footer_hint: Some("Esc cancels".to_string()),
        items: vec![
            ui_list::action(
                "Sponsor VT Code development",
                DONATE_URL.to_string(),
                Some("Support".to_string()),
                Tone::Accent,
                Some(InlineListSelection::ConfigAction(DONATE_URL.to_string())),
            ),
            ui_list::action(
                "Sponsor VT Code development on GitHub",
                PROJECT_URL.to_string(),
                Some("GitHub".to_string()),
                Tone::Accent,
                Some(InlineListSelection::ConfigAction(PROJECT_URL.to_string())),
            ),
        ],
        selected: Some(InlineListSelection::ConfigAction(DONATE_URL.to_string())),
        ..Default::default()
    });

    let outcome =
        show_overlay_and_wait(&s.handle, &mut s.session, request, &s.ctrl_c_state, &s.ctrl_c_notify, |submission| {
            match submission {
                TransientSubmission::Selection(InlineListSelection::ConfigAction(url))
                    if url == DONATE_URL || url == PROJECT_URL =>
                {
                    Some(url)
                }
                _ => None,
            }
        })
        .await?;

    s.handle.close_modal();
    s.handle.force_redraw();

    match outcome {
        OverlayWaitOutcome::Submitted(url) => match open_external_url(&url) {
            Ok(()) => s.renderer.line(MessageStyle::Info, &format!("Opening browser: {url}"))?,
            Err(err) => s
                .renderer
                .line(MessageStyle::Error, &format!("Failed to open browser: {err}"))?,
        },
        OverlayWaitOutcome::Exit => {
            return Ok(SlashCommandControl::BreakWithReason(SessionEndReason::Exit));
        }
        OverlayWaitOutcome::Cancelled | OverlayWaitOutcome::Interrupted | OverlayWaitOutcome::Deferred => {
            s.renderer.line(MessageStyle::Info, "Cancelled opening support link.")?;
        }
    }

    s.renderer.line_if_not_empty(MessageStyle::Output)?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_launch_editor(s: &mut Session<'_>, file: Option<String>) -> Result<SlashCommandControl> {
    launch_editor_from_context(s, file).await
}

pub(crate) async fn launch_editor_from_context(
    s: &mut Session<'_>,
    file: Option<String>,
) -> Result<SlashCommandControl> {
    let launcher = TerminalAppLauncher::new(s.config.workspace.clone());
    let editor_config = s.vt_cfg.as_ref().map(|config| config.tools.editor.clone()).unwrap_or_default();
    if !editor_config.enabled {
        s.renderer
            .line(MessageStyle::Warning, "External editor is disabled (`tools.editor.enabled = false`).")?;
        s.renderer.line_if_not_empty(MessageStyle::Output)?;
        return Ok(SlashCommandControl::Continue);
    }

    let file_target = match file.as_deref() {
        Some(value) => match resolve_editor_target(value, &s.config.workspace) {
            Some(target) => Some(target),
            None => {
                s.renderer
                    .line(MessageStyle::Error, &format!("Invalid file target for editor: {value}"))?;
                s.renderer.line_if_not_empty(MessageStyle::Output)?;
                return Ok(SlashCommandControl::Continue);
            }
        },
        None => None,
    };

    let opening_existing_file = file_target.is_some();
    let wait_for_editor = should_wait_for_editor(opening_existing_file, &editor_config);
    let is_transient_open = opening_existing_file && !wait_for_editor;

    if !is_transient_open {
        s.renderer.line(
            MessageStyle::Info,
            if opening_existing_file {
                "Launching editor, with the existing file, close the tab or editor to continue on the VT Code session..."
            } else {
                "Launching editor with current input..."
            },
        )?;
    }

    let launch_config = launch_config_from_settings(&editor_config, wait_for_editor);

    let launch_result =
        run_blocking_with_event_loop_suspended(&s.handle, editor_config.suspend_tui && wait_for_editor, move || {
            launcher.launch_editor_target_with_config(file_target, launch_config)
        })
        .await;

    if launch_result.is_ok() && is_transient_open {
        s.handle.force_redraw();
        return Ok(SlashCommandControl::Continue);
    }

    let (message_style, message) = match launch_result {
        Ok(Some(edited_content)) => {
            s.handle.set_input(edited_content);
            (MessageStyle::Info, "Editor closed. Input updated with edited content.".to_owned())
        }
        Ok(None) => (MessageStyle::Info, "Editor closed.".to_owned()),
        Err(err) => (MessageStyle::Error, format!("Failed to launch editor: {err}")),
    };

    s.handle.force_redraw();
    s.renderer.line(message_style, &message)?;
    s.renderer.line_if_not_empty(MessageStyle::Output)?;
    Ok(SlashCommandControl::Continue)
}

pub(crate) async fn handle_configure_editor(s: &mut Session<'_>) -> Result<SlashCommandControl> {
    let editor_config = s.vt_cfg.as_ref().map(|config| config.tools.editor.clone()).unwrap_or_default();
    let current_preset = EditorPreset::from_saved(&editor_config.preferred_editor);

    let steps = build_editor_config_steps(&editor_config, current_preset);
    let outcome = s.ask(EXTERNAL_EDITOR_TITLE, steps).await?;

    let Some(selections) = outcome else {
        return Ok(SlashCommandControl::Continue);
    };
    let Some(mut choices) = parse_editor_workflow_answers(&selections) else {
        return Ok(SlashCommandControl::Continue);
    };

    if choices.preset == EditorPreset::Custom {
        let custom_command = prompt_for_custom_editor_command(s, &editor_config).await?;
        let Some(custom_command) = custom_command else {
            return Ok(SlashCommandControl::Continue);
        };
        choices.custom_command = Some(custom_command);
    }

    let open_file_opener_settings = choices.open_file_opener_settings;
    persist_editor_workflow_choices(&s.config.workspace, choices)?;
    refresh_runtime_config(s).await?;

    s.renderer.line(MessageStyle::Info, "Saved external editor settings.")?;
    s.renderer.line(
        MessageStyle::Output,
        "Use `/config file_opener` if you also want terminal hyperlinks to target a specific editor URI scheme.",
    )?;
    s.renderer.line_if_not_empty(MessageStyle::Output)?;

    if open_file_opener_settings {
        let workspace_path = s.config.workspace.clone();
        let vt_snapshot = s.vt_cfg.clone();
        let mut settings_state = create_settings_palette_state(&workspace_path, vt_snapshot.as_ref())?;
        settings_state.view_path = Some(resolve_settings_view_path(FILE_OPENER_SETTINGS_PATH));
        if show_settings_palette(&mut s.renderer, &settings_state, None)? {
            s.palette_state = Some(ActivePalette::Settings { state: Box::new(settings_state), esc_armed: false });
        }
    }

    Ok(SlashCommandControl::Continue)
}

fn should_wait_for_editor(opening_existing_file: bool, editor_config: &EditorToolConfig) -> bool {
    if !opening_existing_file {
        return true;
    }

    editor_config.suspend_tui && editor_likely_requires_terminal(editor_config)
}

fn editor_likely_requires_terminal(editor_config: &EditorToolConfig) -> bool {
    editor_command_from_settings(editor_config)
        .as_deref()
        .is_some_and(editor_command_requires_terminal)
}

fn editor_command_from_settings(editor_config: &EditorToolConfig) -> Option<String> {
    if !editor_config.preferred_editor.trim().is_empty() {
        return Some(editor_config.preferred_editor.trim().to_string());
    }

    ["VISUAL", "EDITOR"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn editor_command_requires_terminal(command: &str) -> bool {
    TerminalAppLauncher::editor_command_requires_terminal(Some(command))
}

fn launch_config_from_settings(editor_config: &EditorToolConfig, wait_for_editor: bool) -> EditorLaunchConfig {
    EditorLaunchConfig {
        preferred_editor: (!editor_config.preferred_editor.trim().is_empty())
            .then(|| editor_config.preferred_editor.clone()),
        wait_for_editor,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorPreset {
    Auto,
    Vscode,
    Zed,
    Neovim,
    Vim,
    SublimeText,
    Custom,
}

const EDITOR_PRESET_CHOICES: [EditorPreset; 7] = [
    EditorPreset::Auto,
    EditorPreset::Vscode,
    EditorPreset::Zed,
    EditorPreset::Neovim,
    EditorPreset::Vim,
    EditorPreset::SublimeText,
    EditorPreset::Custom,
];

impl EditorPreset {
    fn from_saved(preferred_editor: &str) -> Self {
        let trimmed = preferred_editor.trim();
        if trimmed.is_empty() {
            return Self::Auto;
        }

        let program = trimmed.split_whitespace().next().unwrap_or_default();
        let program = Path::new(program)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(trimmed)
            .to_ascii_lowercase();

        match program.as_str() {
            "code" | "code-insiders" => Self::Vscode,
            "zed" => Self::Zed,
            "nvim" => Self::Neovim,
            "vim" | "vi" => Self::Vim,
            "subl" => Self::SublimeText,
            _ => Self::Custom,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (VS Code first)",
            Self::Vscode => "VS Code",
            Self::Zed => "Zed",
            Self::Neovim => "Neovim",
            Self::Vim => "Vim",
            Self::SublimeText => "Sublime Text",
            Self::Custom => "Custom",
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Vscode => "vscode",
            Self::Zed => "zed",
            Self::Neovim => "neovim",
            Self::Vim => "vim",
            Self::SublimeText => "sublime_text",
            Self::Custom => "custom",
        }
    }

    fn from_value(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "vscode" => Some(Self::Vscode),
            "zed" => Some(Self::Zed),
            "neovim" => Some(Self::Neovim),
            "vim" => Some(Self::Vim),
            "sublime_text" => Some(Self::SublimeText),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    fn default_command(self) -> Option<&'static str> {
        match self {
            Self::Auto | Self::Custom => None,
            Self::Vscode => Some("code --wait"),
            Self::Zed => Some("zed"),
            Self::Neovim => Some("nvim"),
            Self::Vim => Some("vim"),
            Self::SublimeText => Some("subl -w"),
        }
    }

    fn picker_subtitle(self) -> String {
        match self {
            Self::Auto => "Use env vars when set; otherwise probe installed editors with VS Code first.".to_string(),
            Self::Custom => "Enter a raw editor command in the next step.".to_string(),
            _ => format!("Save `{}` as the preferred editor command.", self.default_command().unwrap_or_default()),
        }
    }

    fn preferred_editor(self, custom_command: Option<String>) -> String {
        match self {
            Self::Auto => String::new(),
            Self::Vscode | Self::Zed | Self::Neovim | Self::Vim | Self::SublimeText => {
                self.default_command().unwrap_or_default().to_string()
            }
            Self::Custom => custom_command.unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EditorWorkflowChoices {
    enabled: bool,
    preset: EditorPreset,
    custom_command: Option<String>,
    suspend_tui: bool,
    open_file_opener_settings: bool,
}

fn build_editor_config_steps(editor_config: &EditorToolConfig, current_preset: EditorPreset) -> Vec<WizardStep> {
    vec![
        WizardStep {
            title: "Enable".to_string(),
            question: format!(
                "External editor launch is currently {}.",
                if editor_config.enabled { "enabled" } else { "disabled" }
            ),
            items: vec![
                request_choice_item(
                    EDITOR_ENABLED_ID,
                    "Enabled",
                    "Allow external editor and single-click file links to open in the configured editor.",
                    WORKFLOW_ENABLED,
                ),
                request_choice_item(
                    EDITOR_ENABLED_ID,
                    "Disabled",
                    "Keep editor settings saved, but block external editor launching.",
                    WORKFLOW_DISABLED,
                ),
            ],

            answer: Some(InlineListSelection::RequestUserInputAnswer {
                question_id: EDITOR_ENABLED_ID.to_string(),
                selected: vec![if editor_config.enabled {
                    WORKFLOW_ENABLED.to_string()
                } else {
                    WORKFLOW_DISABLED.to_string()
                }],
                other: None,
            }),
            ..WizardStep::default()
        },
        WizardStep {
            title: "Preset".to_string(),
            question: format!("Current editor preset: {}.", current_preset.label()),
            items: EDITOR_PRESET_CHOICES.into_iter().map(preset_choice_item).collect(),

            answer: Some(InlineListSelection::RequestUserInputAnswer {
                question_id: EDITOR_PRESET_ID.to_string(),
                selected: vec![current_preset.value().to_string()],
                other: None,
            }),
            ..WizardStep::default()
        },
        WizardStep {
            title: "Suspend TUI".to_string(),
            question: format!(
                "Suspending the event loop is currently {}.",
                if editor_config.suspend_tui { "on" } else { "off" }
            ),
            items: vec![
                request_choice_item(
                    EDITOR_SUSPEND_ID,
                    "Suspend TUI",
                    "Pause the TUI event loop while the external editor is active.",
                    WORKFLOW_ENABLED,
                ),
                request_choice_item(
                    EDITOR_SUSPEND_ID,
                    "Keep TUI live",
                    "Do not suspend the event loop while the editor is open.",
                    WORKFLOW_DISABLED,
                ),
            ],

            answer: Some(InlineListSelection::RequestUserInputAnswer {
                question_id: EDITOR_SUSPEND_ID.to_string(),
                selected: vec![if editor_config.suspend_tui {
                    WORKFLOW_ENABLED.to_string()
                } else {
                    WORKFLOW_DISABLED.to_string()
                }],
                other: None,
            }),
            ..WizardStep::default()
        },
        WizardStep {
            title: "Next".to_string(),
            question: "Do you also want to jump to terminal hyperlink settings after saving?".to_string(),
            items: vec![
                request_choice_item(
                    EDITOR_FOLLOW_UP_ID,
                    "Done",
                    "Save these editor settings and return to the session.",
                    WORKFLOW_DONE,
                ),
                request_choice_item(
                    EDITOR_FOLLOW_UP_ID,
                    "Open File Opener",
                    "Save these settings, then open `/config file_opener` for terminal hyperlink behavior.",
                    WORKFLOW_FILE_OPENER,
                ),
            ],

            answer: Some(InlineListSelection::RequestUserInputAnswer {
                question_id: EDITOR_FOLLOW_UP_ID.to_string(),
                selected: vec![WORKFLOW_DONE.to_string()],
                other: None,
            }),
            ..WizardStep::default()
        },
    ]
}

async fn prompt_for_custom_editor_command(
    s: &mut Session<'_>,
    editor_config: &EditorToolConfig,
) -> Result<Option<String>> {
    let placeholder = if editor_config.preferred_editor.trim().is_empty() {
        EditorPreset::Vscode.default_command().unwrap_or_default().to_string()
    } else {
        editor_config.preferred_editor.clone()
    };
    let command = s
        .ask_text(TextQuestion {
            title: EXTERNAL_EDITOR_TITLE,
            question: "Enter the raw editor command. Include any flags you want VT Code to keep using.",
            label: "Editor command",
            placeholder: &placeholder,
            default: Some(placeholder.clone()),
        })
        .await?;
    if command.as_deref() == Some("") {
        s.renderer
            .line(MessageStyle::Warning, "Custom editor command was not saved because the command was empty.")?;
        return Ok(None);
    }
    Ok(command)
}

fn parse_editor_workflow_answers(selections: &[InlineListSelection]) -> Option<EditorWorkflowChoices> {
    let enabled = request_answer_value(selections, EDITOR_ENABLED_ID)?;
    let preset = EditorPreset::from_value(&request_answer_value(selections, EDITOR_PRESET_ID)?)?;
    let suspend_tui = request_answer_value(selections, EDITOR_SUSPEND_ID)?;
    let follow_up = request_answer_value(selections, EDITOR_FOLLOW_UP_ID)?;

    Some(EditorWorkflowChoices {
        enabled: enabled == WORKFLOW_ENABLED,
        preset,
        custom_command: None,
        suspend_tui: suspend_tui == WORKFLOW_ENABLED,
        open_file_opener_settings: follow_up == WORKFLOW_FILE_OPENER,
    })
}

fn preset_choice_item(preset: EditorPreset) -> InlineListItem {
    let subtitle = preset.picker_subtitle();
    request_choice_item(EDITOR_PRESET_ID, preset.label(), &subtitle, preset.value())
}

fn request_answer_value(selections: &[InlineListSelection], question_id: &str) -> Option<String> {
    selections.iter().find_map(|selection| match selection {
        InlineListSelection::RequestUserInputAnswer { question_id: current_id, selected, other }
            if current_id == question_id =>
        {
            other
                .as_ref()
                .filter(|value| !value.trim().is_empty())
                .cloned()
                .or_else(|| selected.first().cloned())
        }
        _ => None,
    })
}

fn request_choice_item(question_id: &str, title: &str, subtitle: &str, value: &str) -> InlineListItem {
    ui_list::action(
        title.to_string(),
        subtitle.to_string(),
        None,
        Tone::Neutral,
        Some(InlineListSelection::RequestUserInputAnswer {
            question_id: question_id.to_string(),
            selected: vec![value.to_string()],
            other: None,
        }),
    )
    .with_search_value(format!("{title} {subtitle} {value}"))
}

fn persist_editor_workflow_choices(workspace: &Path, choices: EditorWorkflowChoices) -> Result<()> {
    let mut manager = ConfigManager::load_from_workspace(workspace)?;
    let mut config = manager.config().clone();
    config.tools.editor.enabled = choices.enabled;
    config.tools.editor.preferred_editor = choices.preset.preferred_editor(choices.custom_command);
    config.tools.editor.suspend_tui = choices.suspend_tui;
    manager.save_config(&config)?;
    Ok(())
}
#[cfg(test)]
#[path = "apps_tests.rs"]
mod tests;
