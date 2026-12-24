//! Files state: the workspace listing and its tree, the filter, the files open
//! in tabs, and a rename in progress.

use super::file_tree::{file_tree_items, find_file_tree_item};
use super::*;
use crate::desktop::files::{self, FileEntry, WorkspaceSnapshot};
use gpui_kit::SharedString;
use gpui_kit::component::diff::{DiffLinePosition, DiffLineRange, DiffSide};
use gpui_kit::component::tree::{TreeEvent, TreeItem, TreeState};
use std::sync::atomic::{AtomicBool, Ordering};

/// Stops a background walk when its owner goes away.
pub(super) struct ScanGuard(pub(super) Arc<AtomicBool>);

impl Drop for ScanGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// What one file tab holds.
pub(super) struct OpenFile {
    pub(super) content: OpenFileContent,
    /// Show the source of a file that also has a rendered preview.
    pub(super) view_source: bool,
    /// A line to bring on screen once the text is there.
    pub(super) reveal: Option<usize>,
    pub(super) _task: Task<()>,
}

impl OpenFile {
    /// Mark the requested line and scroll to it. A line the file does not
    /// have leaves the view alone.
    pub(super) fn reveal_line(&mut self, cx: &mut App) {
        if let OpenFileContent::Text { viewer, .. } = &self.content
            && let Some(line) = self.reveal.take()
        {
            viewer.update(cx, |viewer, cx| {
                let Some(path) = viewer.files().first().map(|file| file.path().clone()) else {
                    return;
                };
                let position = DiffLinePosition::new(path.clone(), DiffSide::Modified, line);
                if viewer.has_line(&position) {
                    viewer.set_selected_lines(Some(DiffLineRange::new(path, DiffSide::Modified, line, line)), cx);
                    viewer.scroll_to_line(position, cx);
                }
            });
        }
    }
}

pub(super) enum OpenFileContent {
    Loading,
    Text {
        viewer: Entity<DiffState>,
        text: SharedString,
        truncated: bool,
    },
    Image(Arc<gpui_kit::Image>),
    Unavailable,
}

/// A rename the user is typing.
pub(super) struct FileRename {
    pub(super) rel_path: String,
    pub(super) input: Entity<InputState>,
    pub(super) error: Option<String>,
    pub(super) pending: bool,
    pub(super) _subscription: Subscription,
}

/// Retained per-view state owned by `DesktopView` as `files_pane`.
pub(super) struct FilesPaneState {
    pub(super) entries: Vec<FileEntry>,
    pub(super) directories: Rc<HashSet<String>>,
    pub(super) truncated: bool,
    /// The listing no longer matches the disk; the next visible frame rescans.
    pub(super) stale: bool,
    /// A listing has arrived for this workspace, so empty means empty.
    pub(super) scanned: bool,
    pub(super) scan: Option<(Task<()>, ScanGuard)>,
    pub(super) expanded: HashSet<String>,
    pub(super) tree: Entity<TreeState>,
    pub(super) filter: Entity<InputState>,
    /// Ranked hits for the filter; `None` while browsing.
    pub(super) hits: Option<usize>,
    /// Contents of the open file tabs. A restored tab has no entry until it
    /// is first shown.
    pub(super) open_files: HashMap<Rc<str>, OpenFile>,
    /// The tab the next opened file reuses, until the user keeps it.
    pub(super) preview: Option<Rc<str>>,
    /// Show the tree beside an open file when there is room.
    pub(super) tree_docked: bool,
    pub(super) show_hidden: bool,
    /// Supported apps found on this Mac.
    pub(super) installed_apps: Vec<preferences::ExternalEditor>,
    pub(super) preview_focus: FocusHandle,
    pub(super) rename: Option<FileRename>,
    /// Failure of the last action on a file.
    pub(super) error: Option<String>,
    /// Newest external launch; replacing it drops an older one's result.
    pub(super) launch: Option<Task<()>>,
    #[cfg(test)]
    pub(super) test_trash: Option<PathBuf>,
    _subscriptions: [Subscription; 2],
}

impl FilesPaneState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DesktopView>) -> Self {
        let tree = cx.new(|cx| TreeState::new(cx));
        let filter = cx
            .new(|cx| InputState::new(window, cx).placeholder(rust_i18n::t!("app.side_pane.filter_files").to_string()));
        let subscriptions = [
            cx.subscribe(&tree, |view, _, event, _| {
                let expanded = &mut view.files_pane.expanded;
                let _changed = match event {
                    TreeEvent::Expanded(path) => expanded.insert(path.to_string()),
                    TreeEvent::Collapsed(path) => expanded.remove(path.as_ref()),
                };
            }),
            cx.subscribe(&filter, |view, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    view.files_pane.rebuild_tree(None, cx);
                    cx.notify();
                }
            }),
        ];
        Self {
            entries: Vec::new(),
            directories: Rc::default(),
            truncated: false,
            stale: true,
            scanned: false,
            scan: None,
            expanded: HashSet::new(),
            tree,
            filter,
            hits: None,
            open_files: HashMap::new(),
            preview: None,
            tree_docked: true,
            show_hidden: false,
            installed_apps: Vec::new(),
            preview_focus: cx.focus_handle().tab_stop(true),
            rename: None,
            error: None,
            launch: None,
            #[cfg(test)]
            test_trash: None,
            _subscriptions: subscriptions,
        }
    }

    /// Forget the previous workspace. The filter text stays: it is the user's.
    pub(super) fn clear_workspace(&mut self, cx: &mut Context<DesktopView>) {
        self.entries.clear();
        self.directories = Rc::default();
        self.truncated = false;
        self.stale = true;
        self.scanned = false;
        self.scan = None;
        self.expanded.clear();
        self.open_files.clear();
        self.preview = None;
        self.rename = None;
        self.error = None;
        self.launch = None;
        self.rebuild_tree(None, cx);
    }

    /// Publish a finished scan. `select` names the row to select, for an entry
    /// whose path just changed.
    pub(super) fn apply(&mut self, snapshot: WorkspaceSnapshot, select: Option<String>, cx: &mut Context<DesktopView>) {
        let directories: HashSet<String> = snapshot
            .entries
            .iter()
            .filter(|entry| entry.is_dir)
            .map(|entry| entry.rel_path.clone())
            .collect();
        self.expanded.retain(|path| directories.contains(path));
        self.scanned = true;
        self.truncated = snapshot.truncated;
        // Most rescans after a turn find the same files; keep the tree then.
        if select.is_none() && self.entries == snapshot.entries {
            return;
        }
        self.entries = snapshot.entries;
        self.directories = Rc::new(directories);
        self.rebuild_tree(select, cx);
    }

    /// The hierarchy while browsing, or flat ranked hits under a filter. The
    /// selection follows its path while that row still exists.
    pub(super) fn rebuild_tree(&mut self, select: Option<String>, cx: &mut Context<DesktopView>) {
        let selected = select.or_else(|| self.selected_path(cx));
        let query = self.filter.read(cx).value().trim().to_string();
        let items = if query.is_empty() {
            self.hits = None;
            file_tree_items(&self.entries, None, &self.expanded)
        } else {
            let hits = files::fuzzy_search(&self.entries, &query, files::SEARCH_MAX_HITS);
            self.hits = Some(hits.len());
            hits.into_iter()
                .map(|hit| TreeItem::new(hit.rel_path.clone(), hit.rel_path.clone()))
                .collect()
        };
        let selected = selected.and_then(|path| find_file_tree_item(&items, &path)).cloned();
        self.tree.update(cx, |tree, cx| {
            tree.set_items(items, cx);
            tree.set_selected_item(selected.as_ref(), cx);
            // Enter, F2, and Delete act on the selection, so there is one
            // whenever there are rows.
            if tree.selected_index().is_none() && tree.entry(0).is_some() {
                tree.set_selected_index(Some(0), cx);
            }
        });
    }

    /// Select `path` in the tree, opening the folders above it. A filter keeps
    /// its own list.
    pub(super) fn reveal_in_tree(&mut self, path: &str, cx: &mut Context<DesktopView>) {
        if self.hits.is_some() || self.selected_path(cx).as_deref() == Some(path) {
            return;
        }
        self.expanded.extend(
            path.match_indices('/')
                .filter_map(|(end, _)| path.get(..end))
                .map(str::to_owned),
        );
        self.rebuild_tree(Some(path.to_owned()), cx);
    }

    pub(super) fn tree_has_rows(&self) -> bool {
        !self.entries.is_empty() && self.hits != Some(0)
    }

    pub(super) fn selected_path(&self, cx: &App) -> Option<String> {
        self.tree.read(cx).selected_item().map(|item| item.id.to_string())
    }

    /// Select the first or last visible row. Kit's tree has arrows but no edge
    /// jumps, and exposes no row count.
    pub(super) fn select_edge(&self, first: bool, cx: &mut App) {
        self.tree.update(cx, |tree, cx| {
            let last = (0..).take_while(|index| tree.entry(*index).is_some()).last();
            let (target, strategy) = if first {
                (last.map(|_| 0), gpui_kit::ScrollStrategy::Top)
            } else {
                (last, gpui_kit::ScrollStrategy::Bottom)
            };
            if let Some(index) = target {
                tree.set_selected_index(Some(index), cx);
                tree.scroll_to_item(index, strategy);
            }
        });
    }
}
