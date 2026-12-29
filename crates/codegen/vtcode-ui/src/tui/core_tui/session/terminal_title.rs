use std::collections::HashSet;
use std::io::Write;

use crate::tui::config::constants::ui;
use crate::tui::core_tui::blocked_status::is_git_status;

use super::{Session, title_spinner_frame};

use vtcode_commons::ansi_codes::{set_iterm2_profile, set_terminal_title_and_icon};
use vtcode_commons::terminal_detection::{
    ITERM2_PROFILE_NAME, original_iterm2_profile_name, should_apply_iterm2_profile_now,
};

const MAX_TITLE_LENGTH: usize = 128;
const ASCII_ELLIPSIS: &str = "...";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TerminalTitleItem {
    AppName,
    Project,
    Spinner,
    Status,
    Thread,
    GitBranch,
    Model,
    TaskProgress,
}

impl TerminalTitleItem {
    fn from_id(id: &str) -> Option<Self> {
        match id.trim() {
            "app-name" => Some(Self::AppName),
            "project" => Some(Self::Project),
            "spinner" => Some(Self::Spinner),
            "status" => Some(Self::Status),
            "thread" => Some(Self::Thread),
            "git-branch" => Some(Self::GitBranch),
            "model" => Some(Self::Model),
            "task-progress" => Some(Self::TaskProgress),
            _ => None,
        }
    }

    fn default_items() -> [Self; 2] {
        [Self::Spinner, Self::Project]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TerminalTitleStatus {
    Ready,
    Thinking,
    Working,
    Waiting,
    Undoing,
    ActionRequired,
}

/// Words that open a live status for each classification (lowercase). They are
/// matched at the start only: the rest of a status names the command or file a
/// tool works on, such as `Running command: git revert HEAD`.
const ATTENTION_OPENERS: &[&str] = &[
    "action required",
    "approval",
    "input required",
    "blocked",
    "tools disabled",
    "recovery",
];
const UNDOING_OPENERS: &[&str] = &["undo", "rewind", "revert"];
const WAITING_OPENERS: &[&str] = &["waiting", "queued", "paused"];
const THINKING_OPENERS: &[&str] = &["thinking", "processing"];

impl TerminalTitleStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Thinking => "Thinking",
            Self::Working => "Working",
            Self::Waiting => "Waiting",
            Self::Undoing => "Undoing",
            Self::ActionRequired => "Action Required",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RenderedTitlePart {
    text: String,
    spinner: bool,
}

impl Session {
    fn extract_project_name(&self) -> String {
        self.workspace_root
            .as_ref()
            .and_then(|path| {
                path.file_name()
                    .or_else(|| path.parent()?.file_name())
                    .map(|name| name.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| self.app_name.clone())
    }

    fn strip_spinner_prefix(text: &str) -> &str {
        text.trim_start_matches(|c: char| {
            c == '⠋'
                || c == '⠙'
                || c == '⠹'
                || c == '⠸'
                || c == '⠼'
                || c == '⠴'
                || c == '⠦'
                || c == '⠧'
                || c == '⠇'
                || c == '⠏'
                || c == '-'
                || c == '\\'
                || c == '|'
                || c == '/'
                || c == '.'
        })
        .trim_start()
    }

    /// Left status text that reports live activity. The configured footer text
    /// (Git branch or custom command output) describes the workspace, so it
    /// never classifies the title, including after a live status restores it.
    fn live_status_text(&self) -> Option<&str> {
        let left = self.input_status_left.as_deref()?.trim();
        let configured = is_git_status(left) || self.footer_context_status.as_deref() == Some(left);
        (!configured).then(|| Self::strip_spinner_prefix(left))
    }

    fn terminal_title_status(&self) -> TerminalTitleStatus {
        let live = self.live_status_text().unwrap_or_default().to_ascii_lowercase();
        let opens_with = |openers: &[&str]| openers.iter().any(|opener| live.starts_with(opener));

        if self.title_attention_required() || opens_with(ATTENTION_OPENERS) {
            TerminalTitleStatus::ActionRequired
        } else if opens_with(UNDOING_OPENERS) {
            TerminalTitleStatus::Undoing
        } else if opens_with(WAITING_OPENERS) {
            TerminalTitleStatus::Waiting
        } else if self.thinking_spinner.is_active || opens_with(THINKING_OPENERS) {
            TerminalTitleStatus::Thinking
        } else if self.loading_activity_active() {
            TerminalTitleStatus::Working
        } else {
            TerminalTitleStatus::Ready
        }
    }

    fn resolve_terminal_title_items(&self) -> Option<Vec<TerminalTitleItem>> {
        let items = match &self.terminal_title_items {
            Some(items) if items.is_empty() => return None,
            Some(items) => items
                .iter()
                .filter_map(|item| TerminalTitleItem::from_id(item))
                .collect::<Vec<_>>(),
            None => TerminalTitleItem::default_items().to_vec(),
        };

        (!items.is_empty()).then_some(items)
    }

    fn title_item_value(&self, item: TerminalTitleItem) -> Option<RenderedTitlePart> {
        let status = self.terminal_title_status();
        let text = match item {
            TerminalTitleItem::AppName => Some(self.app_name.clone()),
            TerminalTitleItem::Project => Some(self.extract_project_name()),
            TerminalTitleItem::Spinner => self.spinner_title_value(status),
            TerminalTitleItem::Status => Some(status.label().to_string()),
            TerminalTitleItem::Thread => self.terminal_title_thread_label.clone(),
            TerminalTitleItem::GitBranch => self.terminal_title_git_branch.clone(),
            TerminalTitleItem::Model => strip_header_value(&self.header_context.model, ui::HEADER_MODEL_PREFIX),
            TerminalTitleItem::TaskProgress => self.terminal_title_task_progress.clone(),
        }?;

        Some(RenderedTitlePart { text, spinner: item == TerminalTitleItem::Spinner })
    }

    fn spinner_title_value(&self, status: TerminalTitleStatus) -> Option<String> {
        match status {
            TerminalTitleStatus::Ready => None,
            TerminalTitleStatus::ActionRequired => Some("!".to_string()),
            _ if self.loading_activity_active() => {
                if self.appearance.should_animate_progress_status() {
                    // Follow the shared shimmer phase so the title and the
                    // footer's loading shimmer advance together.
                    Some(title_spinner_frame(self.shimmer_state.phase()).to_string())
                } else {
                    // Reduced motion / screen reader policy: static label.
                    Some(status.label().to_string())
                }
            }
            // Loading already ended (e.g. Undoing between steps): static label.
            _ => Some(status.label().to_string()),
        }
    }

    fn render_terminal_title(&self) -> Option<String> {
        let items = self.resolve_terminal_title_items()?;
        let mut parts = Vec::new();
        let mut seen = HashSet::new();
        for item in items {
            let Some(part) = self.title_item_value(item) else {
                continue;
            };
            let key = normalize_title_part(&part.text);
            if key.is_empty() || seen.contains(&key) {
                continue;
            }
            seen.insert(key);
            parts.push(part);
        }
        if parts.is_empty() {
            return None;
        }

        let mut title = String::new();
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                let previous_spinner = parts[index - 1].spinner;
                title.push_str(if previous_spinner || part.spinner { " " } else { " | " });
            }
            title.push_str(&part.text);
        }

        sanitize_terminal_title(&title)
    }

    pub(crate) fn set_terminal_title_items(&mut self, items: Option<Vec<String>>) {
        self.terminal_title_items = items;
    }

    pub(crate) fn update_terminal_title(&mut self) {
        let Some(new_title) = self.render_terminal_title() else {
            self.clear_terminal_title();
            return;
        };

        if self.last_terminal_title.as_ref() != Some(&new_title) {
            if let Err(error) = write_terminal_title(&new_title) {
                tracing::debug!(%error, "failed to update terminal title");
            } else {
                self.last_terminal_title = Some(new_title);
            }
        }
    }

    /// Forget the last written title so the next update writes it again, for
    /// example after another program owned the terminal and changed it.
    pub(crate) fn forget_terminal_title(&mut self) {
        self.last_terminal_title = None;
    }

    #[cfg(test)]
    pub(crate) fn last_terminal_title(&self) -> Option<&str> {
        self.last_terminal_title.as_deref()
    }

    pub(crate) fn clear_terminal_title(&mut self) {
        if self.last_terminal_title.is_none() {
            return;
        }

        if let Err(error) = write_terminal_title("") {
            tracing::debug!(%error, "failed to clear terminal title");
            return;
        }
        self.last_terminal_title = None;
    }
}

fn strip_header_value(value: &str, prefix: &str) -> Option<String> {
    let trimmed = value.trim();
    let stripped = trimmed.trim_prefix(prefix).trim();
    if stripped.is_empty() || stripped == ui::HEADER_UNKNOWN_PLACEHOLDER {
        None
    } else {
        Some(stripped.to_string())
    }
}

fn terminal_title_sequence(title: &str) -> String {
    set_terminal_title_and_icon(title)
}

fn write_terminal_title(title: &str) -> std::io::Result<()> {
    // stderr is the TUI's canonical stream (CrosstermBackend + restore path);
    // stdout may be redirected or a pipe, where title sequences would leak.
    let mut stderr = std::io::stderr();
    stderr.write_all(terminal_title_sequence(title).as_bytes())?;
    stderr.flush()
}

/// One-shot switch to the installed VT Code iTerm2 profile, if applicable.
///
/// Called once at TUI startup (never on title updates): the profile carries
/// the tab icon, and repeated switches would fight manual profile changes
/// mid-session. Sessions without the installed profile file are untouched,
/// so deleting it uninstalls the behavior.
///
/// `OSC 1337;SetProfile=` is a sticky session-profile change with no automatic
/// reversion, so the session's original profile is recorded here and restored
/// by the canonical teardown path ([`restore_tui`](super::super::panic_hook::restore_tui)).
/// Sessions whose original profile is unknown or already [`ITERM2_PROFILE_NAME`]
/// are skipped rather than left switched.
pub(crate) fn apply_iterm2_profile_once() {
    if !cfg!(target_os = "macos") {
        return;
    }
    if !should_apply_iterm2_profile_now() {
        return;
    }
    let Some(original) = original_iterm2_profile_name() else {
        return;
    };
    if let Err(error) = write_iterm2_profile_switch() {
        tracing::debug!(%error, "failed to switch to iTerm2 profile");
        return;
    }
    super::super::panic_hook::state::mark_iterm2_profile_switched(original);
}

fn write_iterm2_profile_switch() -> std::io::Result<()> {
    // Same canonical stream as the title (see `write_terminal_title`).
    let mut stderr = std::io::stderr();
    stderr.write_all(set_iterm2_profile(ITERM2_PROFILE_NAME).as_bytes())?;
    stderr.flush()
}

fn sanitize_terminal_title(title: &str) -> Option<String> {
    let collapsed = title
        .chars()
        .filter_map(|ch| {
            if is_stripped_terminal_title_char(ch) {
                None
            } else if ch.is_control() {
                Some(' ')
            } else {
                Some(ch)
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    if collapsed.is_empty() {
        return None;
    }

    Some(truncate_title(&collapsed))
}

fn is_stripped_terminal_title_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{00ad}'
            | '\u{200b}'
            | '\u{200c}'
            | '\u{200d}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

fn truncate_title(title: &str) -> String {
    vtcode_commons::formatting::truncate_within(title, MAX_TITLE_LENGTH, ASCII_ELLIPSIS)
}

fn normalize_title_part(value: &str) -> String {
    vtcode_commons::formatting::collapse_whitespace(value).to_ascii_lowercase()
}

#[cfg(test)]
mod tests;
