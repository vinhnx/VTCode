use std::path::Path;

use anyhow::anyhow;

mod applicator;
mod semantic;
pub(crate) use applicator::inspect_and_render_patch_update;
mod error;
mod matcher;
mod parser;
mod path;

#[doc(hidden)]
pub use error::PatchError;

/// Represents a single diff line inside a patch hunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchLine {
    Context(String),
    Addition(String),
    Removal(String),
}

impl PatchLine {
    pub fn as_str(&self) -> &str {
        match self {
            PatchLine::Context(text) | PatchLine::Addition(text) | PatchLine::Removal(text) => text,
        }
    }
}

/// Represents a chunk of changes within an update operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchChunk {
    pub change_context: Option<String>,
    pub lines: Vec<PatchLine>,
    pub is_end_of_file: bool,
}

impl PatchChunk {
    pub fn lines(&self) -> &[PatchLine] {
        &self.lines
    }

    pub fn change_context(&self) -> Option<&str> {
        self.change_context.as_deref()
    }

    pub fn is_end_of_file(&self) -> bool {
        self.is_end_of_file
    }

    fn to_segments(&self) -> (Vec<String>, Vec<String>) {
        let cap = self.lines.len();
        let mut old_lines = Vec::with_capacity(cap);
        let mut new_lines = Vec::with_capacity(cap);

        for line in &self.lines {
            match line {
                PatchLine::Context(text) => {
                    old_lines.push(text.clone());
                    new_lines.push(text.clone());
                }
                PatchLine::Addition(text) => {
                    new_lines.push(text.clone());
                }
                PatchLine::Removal(text) => {
                    old_lines.push(text.clone());
                }
            }
        }

        (old_lines, new_lines)
    }

    fn has_old_lines(&self) -> bool {
        self.lines
            .iter()
            .any(|line| matches!(line, PatchLine::Context(_) | PatchLine::Removal(_)))
    }

    pub fn parse_line_number(&self) -> Option<usize> {
        let ctx = self.change_context()?;
        // Format is typically: -old_start,old_count +new_start,new_count @@
        let parts: Vec<&str> = ctx.split_whitespace().collect();
        let old_part = if !parts.is_empty() && parts[0].starts_with('-') {
            Some(parts[0])
        } else if parts.len() >= 2 && parts[1].starts_with('-') {
            Some(parts[1])
        } else {
            None
        }?;

        let range_str = old_part.strip_prefix('-')?;
        let range_parts: Vec<&str> = range_str.split(',').collect();
        let start_str = range_parts.first()?;
        start_str.parse::<usize>().ok()
    }
}

pub type PatchHunk = PatchChunk;

/// Represents a patch operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchOperation {
    AddFile {
        path: String,
        content: String,
    },
    DeleteFile {
        path: String,
    },
    UpdateFile {
        path: String,
        new_path: Option<String>,
        chunks: Vec<PatchChunk>,
    },
}

/// Represents a complete patch comprised of multiple operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Patch {
    operations: Vec<PatchOperation>,
}

impl Patch {
    pub fn parse(input: &str) -> anyhow::Result<Self> {
        let operations = parser::parse(input).map_err(|err| anyhow!(err))?;
        Ok(Self { operations })
    }

    pub fn operations(&self) -> &[PatchOperation] {
        &self.operations
    }

    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    pub fn into_operations(self) -> Vec<PatchOperation> {
        self.operations
    }

    pub async fn apply(&self, root: &Path) -> anyhow::Result<Vec<String>> {
        applicator::apply(root, &self.operations).await.map_err(|err| anyhow!(err))
    }
}

pub async fn render_patch_update_content(
    source_path: &Path,
    content: &str,
    chunks: &[PatchChunk],
    path: &str,
) -> anyhow::Result<String> {
    applicator::render_updated_content(source_path, content, chunks, path)
        .await
        .map_err(|err| anyhow!(err))
}

// ---------------------------------------------------------------------------
// Shape detection primitives — single source of truth for "is this a VTE
// patch?" / "is this a unified diff?" Used by tool routing, source-field
// selection, and parse-error guidance. Replaces the previously duplicated
// private `looks_like_patch_text` closures in `tool_intent` and `file_ops`.
// ---------------------------------------------------------------------------

/// Cheap shape check: does this text begin with the VT Code patch envelope
/// (`*** Begin Patch`) or a bare file-operation header (`*** Update File:`,
/// `*** Add File:`, `*** Delete File:`)? Used by tool routing and
/// source-field selection to distinguish a real patch from raw file contents
/// or a unified diff. Intentionally cheap (prefix-only) — it does **not**
/// validate the full patch.
#[must_use]
pub fn looks_like_vte_patch(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("*** Begin Patch")
        || trimmed.starts_with("*** Update File:")
        || trimmed.starts_with("*** Add File:")
        || trimmed.starts_with("*** Delete File:")
}

/// Cheap shape check: does this text look like a standard unified diff
/// (`diff --git` header, or a paired `--- `/`+++ ` file-header block)?
/// Used to produce actionable error guidance when a model submits a
/// git-style diff to `apply_patch` (which requires the `*** Begin Patch`
/// envelope). VT Code patch format never uses `--- `/`+++ ` markers, so
/// this will not false-positive on valid VTE patches.
#[must_use]
pub fn looks_like_unified_diff(text: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.starts_with("diff --git") {
        return true;
    }
    // Unified diffs always have a paired `--- ` / `+++ ` file-header block.
    // Scan the first dozen lines; the pair usually appears within the first 2-3.
    let mut saw_old = false;
    for line in trimmed.lines().take(12) {
        let lt = line.trim_start();
        if lt.starts_with("--- ") {
            saw_old = true;
        } else if saw_old && lt.starts_with("+++ ") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn parse_add_file() {
        let patch = Patch::parse("*** Begin Patch\n*** Add File: hello.txt\n+hello\n*** End Patch").unwrap();
        assert_eq!(patch.operations().len(), 1);
        matches!(patch.operations()[0], PatchOperation::AddFile { .. });
    }

    #[tokio::test]
    async fn apply_add_file() {
        let temp_dir = TempDir::new().unwrap();
        let patch = Patch::parse("*** Begin Patch\n*** Add File: file.txt\n+content\n*** End Patch").unwrap();

        let result = patch.apply(temp_dir.path()).await.unwrap();
        assert_eq!(result, vec!["[1/1] Added file: file.txt (8 bytes)".to_string()]);
        let written = tokio::fs::read_to_string(temp_dir.path().join("file.txt")).await.unwrap();
        assert_eq!(written, "content\n");
    }

    #[tokio::test]
    async fn blank_line_removal_without_a_blank_line_fails_loud() {
        let patch = Patch::parse("*** Begin Patch\n*** Update File: f.txt\n@@ a\n-\n+X\n*** End Patch\n")
            .expect("patch parses");
        let chunks = match &patch.operations()[0] {
            PatchOperation::UpdateFile { chunks, .. } => chunks.clone(),
            other => panic!("expected update, got {other:?}"),
        };
        // No blank line exists after the "a" anchor: this must fail with a
        // segment error, never silently insert "X" at the anchor.
        let error = render_patch_update_content(Path::new("f.txt"), "a\nb\n", &chunks, "f.txt")
            .await
            .expect_err("missing blank line must fail, not silently insert");
        assert!(error.to_string().contains("failed to locate expected lines"), "{error}");
    }

    #[tokio::test]
    async fn blank_line_removal_still_matches_a_real_blank_line() {
        let patch =
            Patch::parse("*** Begin Patch\n*** Update File: f.txt\n@@\n-\n+X\n*** End Patch\n").expect("patch parses");
        let chunks = match &patch.operations()[0] {
            PatchOperation::UpdateFile { chunks, .. } => chunks.clone(),
            other => panic!("expected update, got {other:?}"),
        };
        let rendered = render_patch_update_content(Path::new("f.txt"), "a\n\nb\n", &chunks, "f.txt")
            .await
            .expect("blank line exists and must match");
        assert_eq!(rendered, "a\nX\nb\n");
    }

    #[tokio::test]
    async fn blank_line_document_keeps_every_trailing_newline() {
        let patch =
            Patch::parse("*** Begin Patch\n*** Update File: f.txt\n@@\n-\n+X\n*** End Patch\n").expect("patch parses");
        let chunks = match &patch.operations()[0] {
            PatchOperation::UpdateFile { chunks, .. } => chunks.clone(),
            other => panic!("expected update, got {other:?}"),
        };
        // "\n\n" splits into two blank lines; changing the first must not make
        // the second one disappear with it.
        let rendered = render_patch_update_content(Path::new("f.txt"), "\n\n", &chunks, "f.txt")
            .await
            .expect("blank line exists and must match");
        assert_eq!(rendered, "X\n\n");
    }

    #[tokio::test]
    async fn adding_a_blank_line_at_eof_is_not_swallowed_by_the_trailing_newline() {
        let patch =
            Patch::parse("*** Begin Patch\n*** Update File: f.txt\n@@\n a\n+\n*** End Patch\n").expect("patch parses");
        let chunks = match &patch.operations()[0] {
            PatchOperation::UpdateFile { chunks, .. } => chunks.clone(),
            other => panic!("expected update, got {other:?}"),
        };
        let rendered = render_patch_update_content(Path::new("f.txt"), "a\n", &chunks, "f.txt")
            .await
            .expect("context line must match");
        assert_eq!(rendered, "a\n\n");
    }

    #[tokio::test]
    async fn overlapping_chunk_matches_are_rejected() {
        let patch = Patch::parse(
            "*** Begin Patch\n*** Update File: f.txt\n@@ -1,2\n-a\n-b\n+X\n@@ -1,2\n-a\n-b\n+Y\n*** End Patch\n",
        )
        .expect("patch parses");
        let chunks = match &patch.operations()[0] {
            PatchOperation::UpdateFile { chunks, .. } => chunks.clone(),
            other => panic!("expected update, got {other:?}"),
        };
        // Both chunks match lines 0..2: applying both would silently garble
        // the file, so the render must fail instead.
        let error = render_patch_update_content(Path::new("f.txt"), "a\nb\n", &chunks, "f.txt")
            .await
            .expect_err("overlapping replacements must fail, not double-apply");
        assert!(error.to_string().contains("overlapping"), "{error}");
    }

    #[tokio::test]
    async fn apply_update_rejects_bare_redaction_marker_and_leaves_file_unchanged() {
        // Session session-vtcode-20261202T131652Z_409402-22559: a marker copied
        // from redacted tool output reached tests.rs on disk and broke the
        // build. Added lines must never write the marker as source.
        let temp_dir = TempDir::new().unwrap();
        std::fs::write(temp_dir.path().join("f.rs"), "a\nb\n").unwrap();
        let patch = Patch::parse(
            "*** Begin Patch\n*** Update File: f.rs\n@@ a\n+token_budget: [REDACTED_SECRET]\n*** End Patch\n",
        )
        .expect("patch parses");
        let error = patch.apply(temp_dir.path()).await.expect_err("bare marker must be rejected");
        assert!(error.to_string().contains("bare [REDACTED_SECRET] marker"), "{error}");
        let written = tokio::fs::read_to_string(temp_dir.path().join("f.rs")).await.unwrap();
        assert_eq!(written, "a\nb\n", "rejected patch must not mutate the file");

        // A dereference assignment starts with `*` like a block-comment
        // continuation, but it is code position and must still be scanned.
        let patch =
            Patch::parse("*** Begin Patch\n*** Update File: f.rs\n@@ a\n+*value = [REDACTED_SECRET];\n*** End Patch\n")
                .expect("patch parses");
        let error = patch
            .apply(temp_dir.path())
            .await
            .expect_err("deref-line marker must be rejected");
        assert!(error.to_string().contains("bare [REDACTED_SECRET] marker"), "{error}");
    }

    #[tokio::test]
    async fn apply_update_allows_quoted_and_comment_marker_lines() {
        let temp_dir = TempDir::new().unwrap();
        std::fs::write(temp_dir.path().join("f.rs"), "a\nb\n").unwrap();
        let patch = Patch::parse(
            "*** Begin Patch\n*** Update File: f.rs\n@@ a\n+let s = \"[REDACTED_SECRET]\";\n+// [REDACTED_SECRET] discussed in a comment\n+/* [REDACTED_SECRET] block */\n+ * [REDACTED_SECRET] continuation\n*** End Patch\n",
        )
        .expect("patch parses");
        patch
            .apply(temp_dir.path())
            .await
            .expect("quoted/comment markers are intentional text");
        let written = tokio::fs::read_to_string(temp_dir.path().join("f.rs")).await.unwrap();
        assert!(written.contains("let s = \"[REDACTED_SECRET]\";"), "{written}");
    }

    #[tokio::test]
    async fn apply_update_allows_deleting_a_marker_line() {
        // Cleanup edits remove corrupted marker lines; deletion lines are not
        // additions and must stay allowed.
        let temp_dir = TempDir::new().unwrap();
        std::fs::write(temp_dir.path().join("f.rs"), "bad [REDACTED_SECRET] line\na\n").unwrap();
        let patch = Patch::parse(
            "*** Begin Patch\n*** Update File: f.rs\n@@\n-bad [REDACTED_SECRET] line\n+clean line\n*** End Patch\n",
        )
        .expect("patch parses");
        patch
            .apply(temp_dir.path())
            .await
            .expect("deleting a marker line is the cleanup path");
        let written = tokio::fs::read_to_string(temp_dir.path().join("f.rs")).await.unwrap();
        assert_eq!(written, "clean line\na\n");
    }

    #[tokio::test]
    async fn apply_add_file_rejects_bare_marker_but_markdown_is_exempt() {
        let temp_dir = TempDir::new().unwrap();
        let patch =
            Patch::parse("*** Begin Patch\n*** Add File: new.rs\n+token_budget: [REDACTED_SECRET]\n*** End Patch\n")
                .expect("patch parses");
        let error = patch
            .apply(temp_dir.path())
            .await
            .expect_err("bare marker in added file must be rejected");
        assert!(error.to_string().contains("bare [REDACTED_SECRET] marker"), "{error}");
        assert!(!temp_dir.path().join("new.rs").exists(), "rejected add must not create the file");

        let patch = Patch::parse(
            "*** Begin Patch\n*** Add File: notes.md\n+token_budget: [REDACTED_SECRET] explained\n*** End Patch\n",
        )
        .expect("patch parses");
        patch.apply(temp_dir.path()).await.expect("prose paths may discuss the marker");
        assert!(temp_dir.path().join("notes.md").exists());
    }

    #[tokio::test]
    async fn render_path_rejects_bare_redaction_marker() {
        // The compute/render path (previews, ledger) must refuse the marker
        // even when the planner never ran.
        let patch =
            Patch::parse("*** Begin Patch\n*** Update File: f.rs\n@@ a\n+x: [REDACTED_SECRET]\n*** End Patch\n")
                .expect("patch parses");
        let chunks = match &patch.operations()[0] {
            PatchOperation::UpdateFile { chunks, .. } => chunks.clone(),
            other => panic!("expected update, got {other:?}"),
        };
        let error = render_patch_update_content(Path::new("f.rs"), "a\nb\n", &chunks, "f.rs")
            .await
            .expect_err("render path must reject bare markers");
        assert!(error.to_string().contains("bare [REDACTED_SECRET] marker"), "{error}");
    }

    // -----------------------------------------------------------------------
    // Shape-detection primitives
    // -----------------------------------------------------------------------

    #[test]
    fn looks_like_vte_patch_detects_envelope_and_bare_headers() {
        assert!(looks_like_vte_patch("*** Begin Patch\n*** End Patch"));
        assert!(looks_like_vte_patch("*** Update File: src/main.rs\n@@\n+new\n"));
        assert!(looks_like_vte_patch("*** Add File: new.txt\n+content\n"));
        assert!(looks_like_vte_patch("*** Delete File: old.txt"));
        // Leading whitespace is tolerated.
        assert!(looks_like_vte_patch("  \n*** Begin Patch\n*** End Patch"));
    }

    #[test]
    fn looks_like_vte_patch_rejects_non_patch_shapes() {
        assert!(!looks_like_vte_patch("diff --git a/f b/f\n"));
        assert!(!looks_like_vte_patch("--- a/f\n+++ b/f\n"));
        assert!(!looks_like_vte_patch("fn main() { println!(\"hi\"); }"));
        assert!(!looks_like_vte_patch(""));
    }

    #[test]
    fn looks_like_unified_diff_detects_git_diff_header() {
        assert!(looks_like_unified_diff("diff --git a/src/main.rs b/src/main.rs\nindex abc..def 100644\n"));
    }

    #[test]
    fn looks_like_unified_diff_detects_paired_file_headers() {
        assert!(looks_like_unified_diff("--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1,3 +1,3 @@\n-old\n+new\n"));
    }

    #[test]
    fn looks_like_unified_diff_rejects_vte_patch() {
        // A valid VTE patch must never be mistaken for a unified diff.
        assert!(!looks_like_unified_diff("*** Begin Patch\n*** Update File: f.rs\n@@\n-old\n+new\n*** End Patch"));
        assert!(!looks_like_unified_diff(""));
        assert!(!looks_like_unified_diff("fn main() {}"));
    }
}
