//! Keyboard help: one binding table, laid out for the width at hand.
//!
//! The overlay is shorter than the table on small terminals, so the body
//! scrolls and its last row says how to reach the rest.

use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

use crate::tui::core_tui::session::Session;
use crate::tui::core_tui::session::action::Action;
use crate::tui::core_tui::session::cta::CtaCommand;
use crate::tui::core_tui::session::modal::ModalRenderStyles;
use crate::tui::core_tui::session::text_utils::display_width;

/// How a row names its key.
#[derive(Clone, Copy)]
enum HelpKeys {
    Fixed(&'static str),
    /// Shows the user's own binding for the action.
    Bound(Action),
}

struct HelpBinding {
    keys: HelpKeys,
    label: &'static str,
    /// What a click on the row runs once help has closed.
    command: Option<CtaCommand>,
}

const fn fixed(keys: &'static str, label: &'static str) -> HelpBinding {
    HelpBinding { keys: HelpKeys::Fixed(keys), label, command: None }
}

/// A rebindable key that only makes sense in context, or that ends work.
const fn bound(action: Action, label: &'static str) -> HelpBinding {
    HelpBinding {
        keys: HelpKeys::Bound(action),
        label,
        command: None,
    }
}

const fn button(action: Action, label: &'static str) -> HelpBinding {
    HelpBinding {
        keys: HelpKeys::Bound(action),
        label,
        command: Some(CtaCommand::Action(action)),
    }
}

struct HelpGroup {
    title: &'static str,
    /// Most used first.
    bindings: &'static [HelpBinding],
}

const HELP_GROUPS: &[HelpGroup] = &[
    HelpGroup {
        title: "Prompt",
        bindings: &[
            fixed("Enter", "run / steer busy turn"),
            fixed("Tab, Ctrl+Enter", "queue for next turn"),
            fixed("Shift/Alt+Enter", "new line"),
            fixed("Esc", "stop turn / close"),
            fixed("Esc Esc", "clear / open rewind"),
            bound(Action::Interrupt, "interrupt / copy"),
            bound(Action::Exit, "exit (empty prompt)"),
            fixed("@path", "file reference"),
            fixed("!cmd", "shell mode"),
            button(Action::GeneratePromptSuggestion, "prompt suggest"),
            fixed("Ctrl+P/N", "history"),
            fixed("Ctrl+R/S", "history search"),
            bound(Action::EditQueue, "edit queued prompt"),
        ],
    },
    HelpGroup {
        title: "Commands and views",
        bindings: &[
            fixed("/", "commands"),
            fixed("?", "shortcuts"),
            button(Action::OpenTranscriptReview, "open/close details"),
            fixed("Click", "tool row opens details"),
            HelpBinding {
                keys: HelpKeys::Fixed("Alt+S"),
                label: "background tasks",
                command: Some(CtaCommand::ToggleLocalAgents),
            },
            button(Action::ToggleTaskPanel, "tasks panel"),
            button(Action::ToggleQueuePanel, "queued prompts"),
            button(Action::BackgroundOperation, "run in background"),
            bound(Action::ForceCancel, "force-stop command"),
            fixed("Shift+Tab", "switch agent"),
            button(Action::OpenModelPicker, "model picker"),
            bound(Action::ScrollPageUp, "scroll up"),
            bound(Action::ScrollPageDown, "scroll down"),
            button(Action::JumpToLastChange, "jump to last change"),
            bound(Action::ToggleTranscriptRenderMode, "rich/raw review"),
            button(Action::ToggleToolDisplayMode, "toggle tool summaries"),
            fixed("F8", "last error details"),
            fixed("Ctrl+O", "copy response"),
            button(Action::ClearScreen, "clear screen"),
            // Ctrl+I works too, but is Tab without the Kitty protocol.
            fixed("Ctrl+/", "show/hide lists"),
            button(Action::FocusInput, "focus input"),
        ],
    },
    HelpGroup {
        title: "Editing",
        bindings: &[
            fixed("Ctrl+G", "editor"),
            fixed("Ctrl+Z/Y", "undo/redo"),
            fixed("Ctrl+A/E", "line start/end"),
            fixed("Alt+Left/Right", "word move"),
            fixed("Ctrl+W", "delete prev word"),
            fixed("Alt+D", "delete next word"),
            fixed("Ctrl+U/K", "clear line/delete end"),
            fixed("Alt+U/L/C", "case change"),
        ],
    },
];

const KEY_COLUMN_WIDTH: usize = 17;
const BINDING_COLUMN_WIDTH: usize = 40;

fn column_count(width: u16) -> usize {
    (usize::from(width) / BINDING_COLUMN_WIDTH).max(1)
}

/// Rows the whole table needs at `width`, plus the hint row.
pub(super) fn help_rows(width: u16) -> usize {
    let columns = column_count(width);
    let bindings: usize = HELP_GROUPS.iter().map(|group| group.bindings.len().div_ceil(columns)).sum();
    // One title per group and one blank row between groups.
    bindings + HELP_GROUPS.len() * 2 - 1 + 1
}

/// A clickable cell of the table, before scrolling.
struct HelpTarget {
    line: usize,
    column: u16,
    width: u16,
    command: CtaCommand,
}

fn help_lines(session: &Session, width: u16, styles: &ModalRenderStyles) -> (Vec<Line<'static>>, Vec<HelpTarget>) {
    let columns = column_count(width);
    let mut lines = Vec::with_capacity(help_rows(width));
    let mut targets = Vec::new();
    for group in HELP_GROUPS {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line::styled(group.title, styles.header));
        for row in group.bindings.chunks(columns) {
            let mut line = Line::default();
            for (index, binding) in row.iter().enumerate() {
                let column = index * BINDING_COLUMN_WIDTH;
                let gap = column.saturating_sub(line.width()).max(usize::from(index > 0));
                line.push_span(Span::raw(" ".repeat(gap)));
                let start = line.width();
                let keys = match binding.keys {
                    HelpKeys::Fixed(keys) => keys,
                    HelpKeys::Bound(action) => session.primary_binding_label(action).unwrap_or("unbound"),
                };
                line.push_span(Span::styled(pad_to(keys, KEY_COLUMN_WIDTH), styles.selectable));
                line.push_span(Span::styled(binding.label, styles.detail));
                if let Some(command) = binding.command {
                    targets.push(HelpTarget {
                        line: lines.len(),
                        column: start as u16,
                        width: (line.width() - start) as u16,
                        command,
                    });
                }
            }
            lines.push(line);
        }
    }
    (lines, targets)
}

/// Pad to `width`, keeping one space after longer text.
fn pad_to(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(display_width(text)).max(1)))
}

/// Draw the table from row `scroll` and return the scroll offset actually
/// used, clamped so the last page stays full.
pub(super) fn render_help(
    session: &mut Session,
    frame: &mut Frame<'_>,
    area: Rect,
    scroll: usize,
    styles: &ModalRenderStyles,
) -> usize {
    let (lines, targets) = help_lines(session, area.width, styles);
    let visible = usize::from(area.height.saturating_sub(1)).max(1);
    let scroll = scroll.min(lines.len().saturating_sub(visible));
    let end = (scroll + visible).min(lines.len());
    let hint = if visible < lines.len() {
        format!("Up/Down scroll · Esc close · {}-{end} of {}", scroll + 1, lines.len())
    } else {
        "Esc close".to_owned()
    };

    let mut page = lines[scroll..end].to_vec();
    if area.height > 1 {
        page.resize_with(visible, Line::default);
        let hint_row = Rect::new(area.x, area.bottom() - 1, area.width, 1);
        session.cta.register_key_hints(hint_row, &hint);
        page.push(Line::styled(hint, styles.detail));
    }
    for target in targets.iter().filter(|target| (scroll..end).contains(&target.line)) {
        let row = Rect::new(area.x + target.column, area.y + (target.line - scroll) as u16, target.width, 1);
        session.cta.register(row.intersection(area), target.command);
    }
    frame.render_widget(Paragraph::new(page), area);
    scroll
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reachable, but not a key the help should spend a row on.
    const OMITTED: &[Action] = &[
        // Shown as the fixed Ctrl+P/N row.
        Action::HistoryPrevious,
        Action::HistoryNext,
        // No default key.
        Action::ToggleLogs,
    ];

    #[test]
    fn every_action_has_one_help_row_or_a_reason_not_to() {
        let shown: Vec<Action> = HELP_GROUPS
            .iter()
            .flat_map(|group| group.bindings)
            .filter_map(|binding| match binding.keys {
                HelpKeys::Bound(action) => Some(action),
                HelpKeys::Fixed(_) => None,
            })
            .collect();
        for &action in Action::all() {
            let rows = shown.iter().filter(|shown| **shown == action).count();
            assert_eq!(rows, usize::from(!OMITTED.contains(&action)), "{action:?}");
        }
    }

    #[test]
    fn no_two_help_rows_name_the_same_key() {
        let bindings = crate::tui::core_tui::session::action::BindingStore::default();
        let mut keys: Vec<&str> = HELP_GROUPS
            .iter()
            .flat_map(|group| group.bindings)
            .filter_map(|binding| match binding.keys {
                HelpKeys::Fixed(keys) => Some(keys),
                HelpKeys::Bound(action) => bindings.primary_key_label(action),
            })
            .collect();
        let rows = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), rows);
    }
}
