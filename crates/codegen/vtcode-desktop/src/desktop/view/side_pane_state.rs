//! Side pane state: which tabs are open, which one shows, and how much of the
//! window the pane takes. View-free, so placement and tab rules stay testable
//! without a window.

use super::*;
use std::borrow::Cow;

/// Prefix of a file tab's persisted id; the rest is its workspace path.
const FILE_TAB_PREFIX: &str = "file:";

/// Narrowest docked pane that still fits a diff line or a task row.
pub(super) const SIDE_PANE_MIN_WIDTH: f32 = preferences::SIDE_PANE_MIN_WIDTH;
pub(super) const SIDE_PANE_MAX_WIDTH: f32 = preferences::SIDE_PANE_MAX_WIDTH;
/// Narrowest conversation worth keeping beside the pane. Below it the composer
/// controls start to clip, so the pane takes the whole slot instead.
pub(super) const CONVERSATION_MIN_WIDTH: f32 = 380.;

/// One destination in the side pane. Each opens at most once.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::desktop) enum SidePaneTab {
    Overview,
    Plan,
    Goal,
    Tasks,
    Activity,
    Changes,
    Files,
    Terminal,
    Browser,
    /// One workspace file, by its path relative to the workspace.
    File(Rc<str>),
}

impl SidePaneTab {
    /// The fixed destinations. File tabs are opened by path instead.
    pub(in crate::desktop) const ALL: [Self; 9] = [
        Self::Overview,
        Self::Plan,
        Self::Goal,
        Self::Tasks,
        Self::Activity,
        Self::Changes,
        Self::Files,
        Self::Terminal,
        Self::Browser,
    ];

    /// Stable id: persisted in preferences and used in element ids.
    pub(in crate::desktop) fn id(&self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Self::Overview => "overview",
            Self::Plan => "plan",
            Self::Goal => "goal",
            Self::Tasks => "tasks",
            Self::Activity => "activity",
            Self::Changes => "changes",
            Self::Files => "files",
            Self::Terminal => "terminal",
            Self::Browser => "browser",
            Self::File(path) => return Cow::Owned(format!("{FILE_TAB_PREFIX}{path}")),
        })
    }

    /// Unknown ids come from a newer build's preferences file and are dropped.
    pub(in crate::desktop) fn from_id(id: &str) -> Option<Self> {
        if let Some(path) = id.strip_prefix(FILE_TAB_PREFIX) {
            // Reading confines the path too; this keeps a damaged file from
            // naming anything but a workspace path.
            let relative = !path.is_empty() && !path.starts_with('/') && path.split('/').all(|part| part != "..");
            return relative.then(|| Self::File(path.into()));
        }
        Self::ALL.into_iter().find(|tab| tab.id() == id)
    }

    pub(super) fn label(&self) -> String {
        match self {
            Self::Overview => rust_i18n::t!("app.side_pane.tab_overview").to_string(),
            Self::Plan => rust_i18n::t!(i18n::TRANSCRIPT_PLAN_TITLE).to_string(),
            Self::Goal => rust_i18n::t!("app.side_pane.tab_goal").to_string(),
            Self::Tasks => rust_i18n::t!("app.side_pane.tab_tasks").to_string(),
            Self::Activity => rust_i18n::t!("app.side_pane.tab_activity").to_string(),
            Self::Changes => rust_i18n::t!("app.side_pane.tab_changes").to_string(),
            Self::Files => rust_i18n::t!("app.side_pane.tab_files").to_string(),
            Self::Terminal => rust_i18n::t!("app.side_pane.tab_terminal").to_string(),
            Self::Browser => rust_i18n::t!("app.web_pane.tab").to_string(),
            Self::File(path) => crate::desktop::files::file_name(path).to_owned(),
        }
    }

    /// The configurable command that opens this tab, when it has one.
    pub(super) const fn command(&self) -> Option<shortcuts::CommandId> {
        match self {
            Self::Terminal => Some(shortcuts::CommandId::Terminal),
            Self::Overview
            | Self::Plan
            | Self::Goal
            | Self::Tasks
            | Self::Activity
            | Self::Files
            | Self::Browser
            | Self::File(_) => None,
            Self::Changes => Some(shortcuts::CommandId::WorkspaceReview),
        }
    }

    pub(super) fn icon(&self) -> IconName {
        match self {
            Self::Overview => IconName::ListTree,
            Self::Plan => IconName::NotebookText,
            Self::Goal => IconName::Target,
            Self::Tasks => IconName::ListChecks,
            Self::Activity => IconName::Activity,
            Self::Changes => IconName::GitCompare,
            Self::Files => IconName::Folder,
            Self::Terminal => IconName::SquareTerminal,
            Self::Browser => IconName::Globe,
            Self::File(path) => file_tree::file_icon(path),
        }
    }
}

/// Which tabs a tab's menu entry closes, relative to that tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CloseTabs {
    This,
    Others,
    ToTheRight,
    All,
}

/// Where the pane goes for the current window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum SidePanePlacement {
    Hidden,
    /// Docked beside the conversation at this width in pixels.
    Beside(f32),
    /// Fills the content slot; the conversation is not shown.
    Full,
}

/// Retained per-view state owned by `DesktopView` as `side_pane`.
pub(super) struct SidePaneState {
    pub(super) open: bool,
    /// The app opened the pane for an empty session; the user did not ask. Such
    /// a pane docks or stays hidden, is not saved as the user's choice, and
    /// closes when a thread with messages loads.
    pub(super) auto_opened: bool,
    /// Zen hides the pane until it is opened from Zen itself, so a pane left
    /// open in normal mode never follows the user into focus mode.
    pub(super) zen_revealed: bool,
    /// Covers the conversation with an open tab. The launcher has nothing to
    /// maximize, so it stays docked even after the last tab closes.
    pub(super) maximized: bool,
    /// Preferred docked width; the window may allow less.
    pub(super) width: f32,
    /// Width last drawn. Resizing starts from here, or the first steps would
    /// change nothing visible when the window allows less than `width`.
    pub(super) docked_width: Option<f32>,
    /// Open tabs in first-open order.
    pub(super) tabs: Vec<SidePaneTab>,
    /// Always one of `tabs`, or `None` when the launcher shows.
    pub(super) active: Option<SidePaneTab>,
    /// Keyboard position in the strip; Enter turns it into the active tab.
    pub(super) highlighted: Option<SidePaneTab>,
    /// Focus target for the active tab's content and the launcher.
    pub(super) content_focus: FocusHandle,
    /// The strip is a single tab stop.
    pub(super) strip_focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    pub(super) strip_scroll: ScrollHandle,
    pub(super) overview_scroll: ScrollHandle,
    pub(super) goal_scroll: ScrollHandle,
    pub(super) tasks_scroll: ScrollHandle,
}

impl SidePaneState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            open: false,
            auto_opened: false,
            zen_revealed: false,
            maximized: false,
            width: preferences::DEFAULT_SIDE_PANE_WIDTH,
            docked_width: None,
            tabs: Vec::new(),
            active: None,
            highlighted: None,
            content_focus: cx.focus_handle().tab_stop(true),
            strip_focus: cx.focus_handle().tab_stop(true),
            resize_focus: cx.focus_handle().tab_stop(true),
            strip_scroll: ScrollHandle::default(),
            overview_scroll: ScrollHandle::default(),
            goal_scroll: ScrollHandle::default(),
            tasks_scroll: ScrollHandle::default(),
        }
    }

    pub(super) fn visible(&self, zen_mode: bool) -> bool {
        self.open && (!zen_mode || self.zen_revealed)
    }

    pub(super) fn reveal(&mut self) {
        self.open = true;
        self.auto_opened = false;
        self.zen_revealed = true;
    }

    pub(super) fn hide(&mut self) {
        self.open = false;
        self.auto_opened = false;
        self.zen_revealed = false;
        self.maximized = false;
    }

    /// Open for an empty session, keeping a pane the user already opened theirs.
    pub(super) fn open_automatically(&mut self) {
        self.auto_opened |= !self.open;
        self.open = true;
        self.maximized = false;
    }

    pub(super) fn select(&mut self, tab: SidePaneTab) {
        let position = self.tabs.iter().position(|open| *open == tab).unwrap_or_else(|| {
            self.tabs.push(tab.clone());
            self.tabs.len() - 1
        });
        self.strip_scroll.scroll_to_item(position);
        self.highlighted = Some(tab.clone());
        self.active = Some(tab);
    }

    /// Show the welcome destinations without discarding tabs the user opened.
    pub(super) fn show_launcher(&mut self) {
        self.active = None;
        self.highlighted = None;
        self.maximized = false;
    }

    /// Put `new` where `old` is, keeping its place in the strip.
    pub(super) fn replace(&mut self, old: &SidePaneTab, new: &SidePaneTab) {
        if let Some(open) = self.tabs.iter_mut().find(|open| *open == old) {
            open.clone_from(new);
        }
        for current in [&mut self.active, &mut self.highlighted] {
            if current.as_ref() == Some(old) {
                *current = Some(new.clone());
            }
        }
    }

    /// The paths of the open file tabs, in strip order.
    pub(super) fn file_paths(&self) -> impl Iterator<Item = &Rc<str>> {
        self.tabs.iter().filter_map(|tab| match tab {
            SidePaneTab::File(path) => Some(path),
            _ => None,
        })
    }

    /// Close one tab. The next neighbour takes over, else the previous one,
    /// else the launcher. Returns whether the tab was open.
    pub(super) fn close(&mut self, tab: &SidePaneTab) -> bool {
        let Some(position) = self.tabs.iter().position(|open| open == tab) else {
            return false;
        };
        self.tabs.retain(|open| open != tab);
        let neighbour = self
            .tabs
            .get(position)
            .or_else(|| position.checked_sub(1).and_then(|previous| self.tabs.get(previous)))
            .cloned();
        if self.active.as_ref() == Some(tab) {
            self.active = neighbour;
        }
        if self.highlighted.as_ref() == Some(tab) {
            self.highlighted.clone_from(&self.active);
        }
        if self.active.is_none() {
            self.maximized = false;
        }
        true
    }

    /// The open tabs a tab menu entry closes, in strip order.
    pub(super) fn tabs_to_close(&self, tab: &SidePaneTab, which: CloseTabs) -> Vec<SidePaneTab> {
        let Some(position) = self.tabs.iter().position(|open| open == tab) else {
            return Vec::new();
        };
        self.tabs
            .iter()
            .enumerate()
            .filter(|(index, _)| match which {
                CloseTabs::This => *index == position,
                CloseTabs::Others => *index != position,
                CloseTabs::ToTheRight => *index > position,
                CloseTabs::All => true,
            })
            .map(|(_, tab)| tab.clone())
            .collect()
    }

    /// Whether `tab` has a neighbour to trade places with on that side.
    pub(super) fn can_reorder(&self, tab: &SidePaneTab, right: bool) -> bool {
        self.reorder_target(tab, right).is_some()
    }

    /// Trade places with the neighbour on one side. Returns whether it moved.
    pub(super) fn reorder(&mut self, tab: &SidePaneTab, right: bool) -> bool {
        let Some((from, to)) = self.reorder_target(tab, right) else {
            return false;
        };
        self.tabs.swap(from, to);
        self.strip_scroll.scroll_to_item(to);
        true
    }

    fn reorder_target(&self, tab: &SidePaneTab, right: bool) -> Option<(usize, usize)> {
        let from = self.tabs.iter().position(|open| open == tab)?;
        let to = if right {
            from.checked_add(1)?
        } else {
            from.checked_sub(1)?
        };
        (to < self.tabs.len()).then_some((from, to))
    }

    /// Step the strip highlight, clamping at both ends.
    pub(super) fn move_highlight(&mut self, next: bool) {
        let current = self
            .highlighted
            .as_ref()
            .or(self.active.as_ref())
            .and_then(|tab| self.tabs.iter().position(|open| open == tab))
            .unwrap_or(0);
        let last = self.tabs.len().saturating_sub(1);
        self.highlight_at(if next {
            (current + 1).min(last)
        } else {
            current.saturating_sub(1)
        });
    }

    pub(super) fn move_highlight_edge(&mut self, first: bool) {
        self.highlight_at(if first { 0 } else { self.tabs.len().saturating_sub(1) });
    }

    fn highlight_at(&mut self, position: usize) {
        if let Some(tab) = self.tabs.get(position) {
            self.highlighted = Some(tab.clone());
            self.strip_scroll.scroll_to_item(position);
        }
    }

    /// Resolve the pane against the main column's width.
    pub(super) fn placement(&self, visible: bool, main_width: f32, compact: bool) -> SidePanePlacement {
        if !visible {
            return SidePanePlacement::Hidden;
        }
        let available = main_width - CONVERSATION_MIN_WIDTH;
        if (self.active.is_none() || self.auto_opened) && (compact || available < SIDE_PANE_MIN_WIDTH) {
            return SidePanePlacement::Hidden;
        }
        if (self.maximized && self.active.is_some()) || compact || available < SIDE_PANE_MIN_WIDTH {
            return SidePanePlacement::Full;
        }
        SidePanePlacement::Beside(self.width.clamp(SIDE_PANE_MIN_WIDTH, SIDE_PANE_MAX_WIDTH).min(available))
    }

    /// Restore a saved layout, dropping ids this build does not know.
    pub(super) fn restore(&mut self, preferences: &preferences::Preferences) {
        self.width = preferences.side_pane_width();
        self.open = preferences.side_pane_open.unwrap_or(false);
        self.auto_opened = false;
        self.maximized = false;
        self.tabs.clear();
        for tab in preferences
            .side_pane_tabs
            .iter()
            .flatten()
            .filter_map(|id| SidePaneTab::from_id(id))
        {
            if !self.tabs.contains(&tab) {
                self.tabs.push(tab);
            }
        }
        self.active = preferences
            .side_pane_active
            .as_deref()
            .and_then(SidePaneTab::from_id)
            .filter(|tab| self.tabs.contains(tab))
            .or_else(|| self.tabs.first().cloned());
        self.highlighted.clone_from(&self.active);
        if let Some(position) = self.tabs.iter().position(|tab| Some(tab) == self.active.as_ref()) {
            self.strip_scroll.scroll_to_item(position);
        }
    }

    pub(super) fn save_to(&self, preferences: &mut preferences::Preferences) {
        preferences.side_pane_width = Some(self.width);
        preferences.side_pane_open = Some(self.open && !self.auto_opened);
        preferences.side_pane_tabs = Some(self.tabs.iter().map(|tab| tab.id().into_owned()).collect());
        preferences.side_pane_active = self.active.as_ref().map(|tab| tab.id().into_owned());
    }
}
