use std::path::Path;

use super::{FilePalette, PickerMode, listing};

impl FilePalette {
    pub(super) fn should_exclude_file(path: &Path) -> bool {
        let listable = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_none_or(vtcode_commons::exclusions::is_listable_file_name);
        !listable || path.components().any(|c| c.as_os_str() == ".git")
    }

    #[cfg(test)]
    pub(crate) fn load_files(&mut self, files: Vec<String>) {
        self.populate_all_files(files);
        self.current_dir = self.workspace_root.clone();
        self.set_filter(String::new());
    }

    #[cfg(test)]
    fn populate_all_files(&mut self, files: Vec<String>) {
        listing::build_entries(self, files, true);
        listing::build_dir_index(self);
    }

    pub(crate) fn set_filter(&mut self, query: String) {
        self.filter_query = query;
        if self.filter_query.is_empty() {
            self.mode = PickerMode::Browse;
            listing::rebuild_dir_listing(self);
        } else {
            self.mode = PickerMode::Search;
            self.rebuild_search();
        }
    }

    pub(super) fn rebuild_search(&mut self) {
        self.filtered_files = vtcode_commons::path_search::rank_paths(&self.all_files, &self.filter_query, |entry| {
            (entry.relative_path.as_str(), entry.is_dir)
        })
        .into_iter()
        .cloned()
        .collect();
        self.select_first();
    }

    pub(super) fn select_first(&mut self) {
        if self.filtered_files.is_empty() {
            self.selected = None;
            return;
        }
        let start = if self.filtered_files.first().is_some_and(|e| e.is_parent) {
            1
        } else {
            0
        };
        self.selected = Some(start.min(self.filtered_files.len() - 1));
    }
}
