//! Workspace files state: the scanned file snapshot and its tree, the
//! filter input, background scan/preview/launch tasks, the file preview
//! overlay, and inline rename. Extracted from `DesktopView` as the third
//! sub-entity cluster.

use std::collections::HashSet;
#[cfg(test)]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui_kit::component::input::InputState;
use gpui_kit::component::tree::TreeState;
use gpui_kit::{Context, Entity, FocusHandle, Subscription, Task};

use super::file_rename::FileRenameState;
#[cfg(test)]
use super::view_extras::TestLaunchIntercept;
use crate::desktop::files::{FileEntry, FilePreview};
use crate::desktop::view::DesktopView;

/// Retained per-view workspace files state. Owned by `DesktopView` as
/// `workspace_files`; field doc comments carry the invariants.
pub(crate) struct WorkspaceFilesState {
    pub(super) files: Vec<FileEntry>,
    /// Whether the last scan hit a snapshot bound; renders the truncation
    /// notice under the file tree. Reset alongside `files` on every scan.
    pub(super) files_truncated: bool,
    pub(super) file_directory_paths: Arc<HashSet<String>>,
    pub(super) file_tree: Entity<TreeState>,
    pub(super) file_tree_requested: bool,
    /// One-shot selection for the next tree rebuild (rename repoints the
    /// selection at the new path, since the old one no longer exists).
    /// Consumed by `rebuild_file_tree`.
    pub(super) pending_tree_select: Option<String>,
    pub(super) expanded_file_directories: HashSet<String>,
    pub(super) _file_tree_subscription: Subscription,
    pub(super) file_filter_input: Entity<InputState>,
    pub(super) _file_filter_subscription: Subscription,
    /// Ranked hit count for the current filter query (`None` in browse mode).
    pub(super) file_search_hit_count: Option<usize>,
    pub(super) files_task: Option<Task<()>>,
    pub(super) files_scan_cancel: Option<Arc<AtomicBool>>,
    pub(super) preview_task: Option<Task<()>>,
    pub(super) external_launch_task: Option<Task<()>>,
    pub(super) file_preview: Option<FilePreview>,
    pub(super) preview_editor_error: Option<String>,
    #[cfg(test)]
    pub(super) test_launch_intercept: Option<TestLaunchIntercept>,
    /// Test-only substitution for the user's real `~/.Trash`: when set, the
    /// post-confirm delete moves the entry into this scratch directory
    /// instead of calling `NSFileManager`. Left `None` in production.
    #[cfg(test)]
    pub(super) test_trash_sink: Option<PathBuf>,
    pub(super) preview_focus: FocusHandle,
    pub(super) preview_return_focus: Option<FocusHandle>,
    pub(super) file_rename: Option<FileRenameState>,
    pub(super) rename_focus: FocusHandle,
    pub(super) rename_return_focus: Option<FocusHandle>,
}

impl WorkspaceFilesState {
    /// The tree and filter entities and their subscriptions are built by
    /// bootstrap, which holds the window the filter subscription needs.
    pub(super) fn new(
        cx: &mut Context<DesktopView>,
        file_tree: Entity<TreeState>,
        file_tree_subscription: Subscription,
        file_filter_input: Entity<InputState>,
        file_filter_subscription: Subscription,
    ) -> Self {
        Self {
            files: Vec::new(),
            files_truncated: false,
            file_directory_paths: Arc::new(HashSet::new()),
            file_tree,
            file_tree_requested: false,
            pending_tree_select: None,
            expanded_file_directories: HashSet::new(),
            _file_tree_subscription: file_tree_subscription,
            file_filter_input,
            _file_filter_subscription: file_filter_subscription,
            file_search_hit_count: None,
            files_task: None,
            files_scan_cancel: None,
            preview_task: None,
            external_launch_task: None,
            file_preview: None,
            preview_editor_error: None,
            #[cfg(test)]
            test_launch_intercept: None,
            #[cfg(test)]
            test_trash_sink: None,
            preview_focus: cx.focus_handle(),
            preview_return_focus: None,
            file_rename: None,
            rename_focus: cx.focus_handle(),
            rename_return_focus: None,
        }
    }
}
