use super::FileOpsTool;
use super::path_policy::PathSuggestionKind;
use crate::config::constants::tools;
use crate::tools::builder::ToolResponseBuilder;
use crate::tools::traits::FileTool;
use crate::tools::types::ListInput;
use crate::types::CompactStr;
use anyhow::{Context, Result, anyhow};
use glob::Pattern;
use serde_json::{Value, json};
use std::future::Future;
use std::path::Path;
use tracing::{info, warn};

mod metrics;
mod search;
mod tree;
mod walk_entry;

/// One directory entry reduced to what a listing response needs.
///
/// A listing returns a page (20 items by default) out of a directory that may
/// hold thousands, so entries stay in this cheap form until the page is known.
/// Building a `serde_json` object per entry meant allocating and then dropping
/// thousands of maps to emit a handful.
struct ListEntry {
    name: String,
    relative_path: String,
    is_dir: bool,
}

impl ListEntry {
    /// Convert one entry into its response object.
    ///
    /// Fields stay identical to the previous eager form: basic listings never
    /// carried `modified`, so there is nothing to add back for `detailed`.
    fn to_json(&self) -> Value {
        json!({
            "name": self.name.as_str(),
            "path": self.relative_path.as_str(),
            "type": if self.is_dir { "directory" } else { "file" },
        })
    }
}

pub(super) fn compile_list_glob(input: &ListInput) -> Result<Option<Pattern>> {
    let Some(pattern) = input
        .glob_pattern
        .as_deref()
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
    else {
        return Ok(None);
    };

    Pattern::new(pattern)
        .with_context(|| format!("invalid list glob pattern '{pattern}'"))
        .map(Some)
}

/// Precomputed name-pattern matcher for one list/search call.
///
/// Matching runs once per directory entry, so lowercasing the pattern on
/// every call wastes an allocation per entry. Build this once per
/// `execute_*` call and reuse it for every entry instead.
pub(super) struct ListNameMatcher<'a> {
    pattern: &'a str,
    lowered_pattern: Option<CompactStr>,
    case_sensitive: bool,
}

impl<'a> ListNameMatcher<'a> {
    pub(super) fn new(input: &'a ListInput) -> Self {
        let pattern = input.name_pattern.as_deref().unwrap_or("*");
        let case_sensitive = input.case_sensitive.unwrap_or(true);
        let lowered_pattern = if !case_sensitive && pattern != "*" {
            Some(CompactStr::from(pattern.to_lowercase()))
        } else {
            None
        };
        debug_assert_eq!(
            lowered_pattern.is_some(),
            !case_sensitive && pattern != "*",
            "lowered pattern is precomputed exactly for case-insensitive non-wildcard matching"
        );
        Self { pattern, lowered_pattern, case_sensitive }
    }

    fn matches_name(&self, name: &str) -> bool {
        if self.case_sensitive {
            return self.pattern == "*" || name.contains(self.pattern);
        }
        match &self.lowered_pattern {
            Some(lowered) => name.to_lowercase().contains(lowered.as_str()),
            // Only the "*" wildcard reaches here without a lowered pattern.
            None => true,
        }
    }
}

pub(super) fn list_entry_matches(
    matcher: &ListNameMatcher,
    relative_path: &str,
    name: &str,
    glob_pattern: Option<&Pattern>,
) -> bool {
    if let Some(pattern) = glob_pattern {
        return pattern.matches_path(Path::new(relative_path))
            || pattern.matches(relative_path)
            || pattern.matches(name);
    }

    matcher.matches_name(name)
}

impl FileOpsTool {
    pub(super) async fn normalize_list_path(&self, input: &ListInput) -> Result<std::path::PathBuf> {
        self.normalize_and_validate_candidate(Path::new(&input.path), &input.path).await
    }

    fn directory_cache_key(&self, input: &ListInput, dir_mtime_nanos: u128) -> String {
        fn push_component(key: &mut String, value: &str) {
            key.push_str(&value.len().to_string());
            key.push(':');
            key.push_str(value);
            key.push('|');
        }

        // v3 keys the entry on the directory mtime so creates/deletes/renames
        // invalidate the cached listing; input-only v2 keys served stale
        // results for the full TTL after any mutation.
        let mut key = String::from("dir_list:v3:");
        push_component(&mut key, &dir_mtime_nanos.to_string());
        push_component(&mut key, &self.canonical_workspace_root().to_string_lossy());
        push_component(&mut key, &input.path);
        push_component(&mut key, if input.include_hidden { "hidden" } else { "visible" });
        push_component(
            &mut key,
            input
                .glob_pattern
                .as_deref()
                .map(str::trim)
                .filter(|pattern| !pattern.is_empty())
                .unwrap_or_default(),
        );
        push_component(&mut key, input.name_pattern.as_deref().unwrap_or("*"));
        push_component(
            &mut key,
            if input.case_sensitive.unwrap_or(true) {
                "case"
            } else {
                "nocase"
            },
        );
        push_component(&mut key, &input.max_items.to_string());
        push_component(&mut key, &input.page.unwrap_or(1).max(1).to_string());
        push_component(&mut key, &input.per_page.unwrap_or(20).max(1).to_string());

        let response_format = if input
            .response_format
            .as_deref()
            .is_none_or(|format| format.eq_ignore_ascii_case("concise"))
        {
            "concise"
        } else {
            "detailed"
        };
        push_component(&mut key, response_format);
        key
    }

    pub(super) async fn execute_basic_list(&self, input: &ListInput) -> Result<Value> {
        use crate::tools::cache::FILE_CACHE;

        let base = self.normalize_list_path(input).await?;
        let list_glob = compile_list_glob(input)?;

        if self.should_exclude(&base).await {
            return Err(anyhow!("Path '{}' is excluded by .vtcodegitignore", input.path));
        }

        let base_metadata = tokio::fs::metadata(&base).await.ok();
        let base_is_dir = base_metadata.as_ref().is_some_and(std::fs::Metadata::is_dir);
        let base_is_file = base_metadata.as_ref().is_some_and(std::fs::Metadata::is_file);

        // Try to get result from cache first for directories. The key carries
        // the directory mtime (already fetched above) so any mutation that
        // adds, removes, or renames a direct child invalidates the entry. A
        // directory that just changed is not cached: a further mutation could
        // carry the same mtime.
        let cache_key = base_metadata
            .as_ref()
            .filter(|_| base_is_dir)
            .and_then(|metadata| metadata.modified().ok())
            .filter(|modified| vtcode_commons::fs::mtime_is_settled(*modified, std::time::SystemTime::now()))
            .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| self.directory_cache_key(input, elapsed.as_nanos()));
        if let Some(cache_key) = &cache_key
            && let Some(cached_result) = FILE_CACHE.get_directory(cache_key).await
        {
            return Ok(cached_result);
        }

        // Built after the cache hit so cached listings skip even this one allocation.
        let name_matcher = ListNameMatcher::new(input);

        // Pre-allocate with reasonable estimate for directory entries
        let mut all_items: Vec<ListEntry> = Vec::with_capacity(32);
        if base_is_file {
            let file_name = base
                .file_name()
                .ok_or_else(|| anyhow!("Invalid file name for path: {}", input.path))?;
            let file_name = file_name.to_string_lossy().into_owned();
            let relative_path = self.relative_path_json(&base);
            if !list_entry_matches(&name_matcher, &relative_path, &file_name, list_glob.as_ref()) {
                return Ok(json!({
                    "success": true,
                    "items": [],
                    "count": 0,
                    "total": 0,
                    "page": input.page.unwrap_or(1).max(1),
                    "per_page": input.per_page.unwrap_or(20).max(1),
                    "has_more": false,
                    "mode": "list",
                    "response_format": input.response_format.as_deref().unwrap_or("concise"),
                    "pattern": input.glob_pattern.as_deref().unwrap_or("")
                }));
            }
            all_items.push(ListEntry { name: file_name, relative_path, is_dir: false });
        } else if base_is_dir {
            let mut entries = tokio::fs::read_dir(&base).await.with_context(|| {
                format!("Failed to read directory: {}. Workspace root: {}", input.path, self.workspace_root.display())
            })?;

            // Copy the ignore state up front so no async lock is held during directory IO.
            let gitignore = crate::utils::vtcodegitignore::snapshot_global_vtcode_gitignore().await;

            while let Some(entry) = entries
                .next_entry()
                .await
                .with_context(|| format!("Failed to read directory entry in: {}", input.path))?
            {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();

                if !input.include_hidden && name.starts_with('.') {
                    continue;
                }

                // Read the entry type once: it classifies the item, feeds the
                // ignore check (avoids a `stat` inside the matcher), and lets
                // path rendering skip a redundant `realpath`.
                let file_type = entry
                    .file_type()
                    .await
                    .with_context(|| format!("Failed to read file type for: {}", path.display()))?;
                let is_dir = file_type.is_dir();

                // Batch check using shared guard instead of repeated lock acquisition
                if gitignore.should_exclude_with_file_type(&path, Some(file_type)) {
                    continue;
                }

                let relative_path = self.relative_path_json_for_entry(&path, Some(file_type));
                if !list_entry_matches(&name_matcher, &relative_path, &name, list_glob.as_ref()) {
                    continue;
                }

                all_items.push(ListEntry { name, relative_path, is_dir });
            }
        } else {
            warn!(
                path = %input.path,
                exists = base_metadata.is_some(),
                is_file = base_is_file,
                is_dir = base_is_dir,
                "Path does not exist or is neither file nor directory"
            );
            let suggestion = self.missing_path_suggestion_suffix(&input.path, PathSuggestionKind::Any).await;
            return Err(anyhow!("Path '{}' does not exist{}", input.path, suggestion,));
        }

        // Apply max_items cap first for token efficiency - AGENTS.md requires max 5 items
        let capped_total = all_items.len().min(input.max_items);
        let (page, per_page) = (
            input.page.unwrap_or(1).max(1),
            input.per_page.unwrap_or(20).max(1), // Keep bounded but avoid overly sparse default pages
        );
        let start = (page - 1).saturating_mul(per_page);
        // `page`/`per_page` are user-supplied; a plain add overflows and release
        // keeps `overflow-checks = true`, so saturate instead of aborting.
        let end = start.saturating_add(per_page).min(capped_total);
        let has_more = end < capped_total;
        let has_overflow = all_items.len() > input.max_items;

        // Only this page is converted to JSON; the rest of the directory is
        // dropped as plain structs.
        let page_entries: &[ListEntry] = if start < end { &all_items[start..end] } else { &[] };
        let page_items: Vec<Value> = page_entries.iter().map(ListEntry::to_json).collect();

        // Respect response_format
        let concise = input
            .response_format
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("concise"))
            .unwrap_or(true);

        // Implement AGENTS.md pattern for context optimization: show summary with sample
        let guidance = if has_overflow {
            // Show overflow indication when we have more items than max_items
            Some(format!("[+{} more items]", all_items.len() - input.max_items))
        } else if all_items.len() > 50 && page == 1 {
            // For large directories on first page, show summary pattern
            let file_count = page_entries.iter().filter(|entry| !entry.is_dir).count();
            let dir_count = page_entries.iter().filter(|entry| entry.is_dir).count();

            let mut sample_names: Vec<&str> = page_entries.iter().take(5).map(|entry| entry.name.as_str()).collect();

            if sample_names.len() > 3 {
                sample_names.truncate(3);
                sample_names.push("...");
            }

            let summary = if file_count > 0 && dir_count > 0 {
                format!(
                    "{} files and {} directories (showing first {}: {})",
                    file_count,
                    dir_count,
                    sample_names.len(),
                    sample_names.join(", ")
                )
            } else if file_count > 0 {
                format!("{} files (showing first {}: {})", file_count, sample_names.len(), sample_names.join(", "))
            } else if dir_count > 0 {
                format!("{} directories (showing first {}: {})", dir_count, sample_names.len(), sample_names.join(", "))
            } else {
                "Empty directory".to_string()
            };

            Some(format!("{} [+{} more items]", summary, all_items.len() - sample_names.len()))
        } else if has_more || capped_total < all_items.len() || all_items.len() > 20 {
            Some(format!(
                "Showing {} of {} items (page {}, per_page {}). Use 'page' and 'per_page' to page through results. To search code, use code_search with query and optional path, file_types, or result_types filters.",
                page_items.len(),
                capped_total,
                page,
                per_page
            ))
        } else {
            None
        };

        let mut builder = ToolResponseBuilder::new(tools::LIST_FILES)
            .success()
            .field("items", json!(page_items))
            .field("count", json!(page_items.len()))
            .field("total", json!(capped_total))
            .field("page", json!(page))
            .field("per_page", json!(per_page))
            .field("has_more", json!(has_more))
            .field("mode", json!("list"))
            .field("response_format", json!(if concise { "concise" } else { "detailed" }));

        if let Some(msg) = guidance {
            builder = builder.message(msg);
        }
        if let Some(pattern) = input
            .glob_pattern
            .as_deref()
            .map(str::trim)
            .filter(|pattern| !pattern.is_empty())
        {
            builder = builder.field("pattern", json!(pattern));
        }

        let out = builder.build_json();

        // Cache the result for directories (TTL is 5 minutes in FILE_CACHE)
        if let Some(cache_key) = cache_key {
            FILE_CACHE.put_directory(cache_key, out.clone()).await;
        }

        Ok(out)
    }

    /// Execute tree view of directory structure
    pub(super) fn execute_tree_view<'a>(&'a self, input: &'a ListInput) -> impl Future<Output = Result<Value>> + 'a {
        tree::execute_tree_view(self, input)
    }

    fn paginate_and_format(
        &self,
        items: Vec<Value>,
        total_count: usize,
        input: &ListInput,
        mode: &str,
        pattern: Option<&str>,
    ) -> Value {
        let (page, per_page) = (input.page.unwrap_or(1).max(1), input.per_page.unwrap_or(50).max(1));
        let total_capped = total_count.min(input.max_items);
        let start = (page - 1).saturating_mul(per_page);
        // `page`/`per_page` are user-supplied; saturate so an extreme page cannot
        // abort the process through overflow checks.
        let end = start.saturating_add(per_page).min(total_capped);
        let has_more = end < total_capped;

        // Log pagination operation details
        info!(
            mode = %mode,
            pattern = ?pattern,
            total_items = total_count,
            capped_total = total_capped,
            page = page,
            per_page = per_page,
            start_index = start,
            end_index = end,
            has_more = has_more,
            "Executing paginated search results"
        );

        // Validate pagination parameters
        if page > 1 && start >= total_capped {
            warn!(
                mode = %mode,
                page = page,
                per_page = per_page,
                total_items = total_capped,
                "Requested page exceeds available search results"
            );
        }

        let mut page_items = if start < end {
            items[start..end].to_vec()
        } else {
            warn!(
                mode = %mode,
                page = page,
                per_page = per_page,
                start_index = start,
                end_index = end,
                "Empty page result - no search results in requested range"
            );
            vec![]
        };

        let concise = input
            .response_format
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("concise"))
            .unwrap_or(true);
        if concise {
            for obj in page_items.iter_mut() {
                if let Some(map) = obj.as_object_mut() {
                    map.remove("modified");
                }
            }
        }

        let mut out = json!({
            "success": true,
            "items": page_items,
            "count": page_items.len(),
            "total": total_capped,
            "page": page,
            "per_page": per_page,
            "has_more": has_more,
            "mode": mode,
            "response_format": if concise { "concise" } else { "detailed" }
        });
        if let Some(p) = pattern {
            out["pattern"] = json!(p);
        }
        if has_more || total_capped > 20 {
            out["message"] = json!(format!(
                "Showing {} of {} results. Use 'page' to continue.",
                out["count"].as_u64().unwrap_or(0),
                total_capped
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests;
