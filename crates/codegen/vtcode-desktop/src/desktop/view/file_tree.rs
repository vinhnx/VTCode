//! File-tree projection: the workspace tree rows built from a flat entry list.
//!
//! Free of view state, so ordering and nesting are testable on plain data.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::tree::TreeItem;

use crate::desktop::files::FileEntry;

/// Tree rows for the entries under `parent`, with expanded directories
/// expanded. Entries keep their scan order at every level.
pub(super) fn file_tree_items(
    entries: &[FileEntry],
    parent: Option<&str>,
    expanded: &HashSet<String>,
) -> Vec<TreeItem> {
    // Group once by parent directory so each level below walks only its own
    // children instead of re-scanning every entry; pushes preserve entry
    // order within each level, and output order never depends on map order.
    let mut by_parent: HashMap<Option<&str>, Vec<&FileEntry>> = HashMap::new();
    for entry in entries {
        by_parent
            .entry(entry.rel_path.rsplit_once('/').map(|(dir, _)| dir))
            .or_default()
            .push(entry);
    }
    file_tree_items_grouped(&by_parent, parent, expanded)
}

fn file_tree_items_grouped(
    by_parent: &HashMap<Option<&str>, Vec<&FileEntry>>,
    parent: Option<&str>,
    expanded: &HashSet<String>,
) -> Vec<TreeItem> {
    by_parent.get(&parent).map_or_else(Vec::new, |children| {
        children
            .iter()
            .map(|entry| {
                let nested = if entry.is_dir {
                    file_tree_items_grouped(by_parent, Some(&entry.rel_path), expanded)
                } else {
                    Vec::new()
                };
                TreeItem::new(entry.rel_path.clone(), entry.rel_path.clone())
                    .children(nested)
                    .expanded(expanded.contains(&entry.rel_path))
            })
            .collect()
    })
}

/// Icon for a file, by what the viewer makes of it.
pub(super) fn file_icon(path: &str) -> IconName {
    if vtcode_commons::image::has_supported_image_extension(Path::new(path)) {
        IconName::FileImage
    } else if crate::desktop::markdown::code_fence_language(path).is_some() {
        IconName::FileCode
    } else {
        IconName::FileText
    }
}

/// The tree row for `path`, searched depth-first through the nested rows.
pub(super) fn find_file_tree_item<'a>(items: &'a [TreeItem], path: &str) -> Option<&'a TreeItem> {
    items.iter().find_map(|item| {
        if item.id.as_ref() == path {
            Some(item)
        } else {
            find_file_tree_item(&item.children, path)
        }
    })
}

/// `path` after `old` was renamed to `new`: the entry itself and everything
/// under it. `None` when the rename does not affect `path`.
pub(super) fn rebased_path(old: &str, new: &str, path: &str) -> Option<String> {
    let rest = path.strip_prefix(old)?;
    // `src2/x` is not inside `src`.
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{new}{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_moves_the_entry_and_its_descendants_only() {
        for (path, expected) in [
            ("src", Some("lib")),
            ("src/a/b.rs", Some("lib/a/b.rs")),
            ("src2/b.rs", None),
            ("app/src", None),
        ] {
            assert_eq!(rebased_path("src", "lib", path).as_deref(), expected, "{path}");
        }
    }
}
