use super::super::read_byte_range;
use super::FileOpsTool;
use crate::tools::types::Input;
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::path::Path;
use tokio::io::BufReader;

impl FileOpsTool {
    pub(super) async fn read_file_paged(&self, file_path: &Path, input: &Input) -> Result<(String, Value, bool, bool)> {
        // Get file metadata to verify file exists and get size
        let file_metadata = tokio::fs::metadata(file_path)
            .await
            .with_context(|| format!("Failed to read metadata for file: {}", file_path.display()))?;

        if !file_metadata.is_file() {
            return Err(anyhow!("Path is not a file: {}", file_path.display()));
        }

        let file_size = file_metadata.len();

        // Calculate the final content based on whether we're using byte or line-based paging
        let (final_content, is_truncated, line_truncated) =
            if input.offset_lines.is_some() || input.page_size_lines.is_some() {
                // Line-based paging
                self.read_file_by_lines(file_path, input).await?
            } else {
                // Byte-based paging (default)
                self.read_file_by_bytes(file_path, input).await?
            };

        let mut metadata = json!({
            "size_bytes": file_size,
            "size_lines": final_content.lines().count(),
            "is_truncated": is_truncated,
            "line_truncated": line_truncated,
            "content_kind": "text",
            "encoding": "utf8",
        });
        for (key, value) in [
            ("offset_bytes", input.offset_bytes.map(|value| json!(value))),
            ("page_size_bytes", input.page_size_bytes.map(|value| json!(value))),
            ("offset_lines", input.offset_lines.map(|value| json!(value))),
            ("page_size_lines", input.page_size_lines.map(|value| json!(value))),
        ] {
            if let Some(value) = value {
                metadata[key] = value;
            }
        }

        Ok((final_content, metadata, is_truncated, line_truncated))
    }

    /// Read file content by lines with offset and page size
    async fn read_file_by_lines(&self, file_path: &Path, input: &Input) -> Result<(String, bool, bool)> {
        // Validate and extract parameters
        let offset_lines = input.offset_lines.unwrap_or(0);
        let page_size_lines = input.page_size_lines.unwrap_or(1000); // Reasonable default: 1000 lines

        // Validate offset and page size
        if offset_lines > usize::MAX / 2 {
            return Err(anyhow!("Offset too large: {offset_lines}"));
        }
        if page_size_lines == 0 {
            return Err(anyhow!("Page size must be greater than 0"));
        }

        // Check for overflow before adding
        if offset_lines > usize::MAX - page_size_lines {
            return Err(anyhow!("Offset_lines + page_size_lines would overflow: {offset_lines} + {page_size_lines}"));
        }

        let page_size_lines = page_size_lines.min(crate::tools::read_limits::read_limit_lines());
        let file = tokio::fs::File::open(file_path)
            .await
            .with_context(|| format!("Failed to read file content: {}", file_path.display()))?;
        let mut reader = BufReader::new(file);
        let mut buffer = Vec::new();
        let mut line_was_truncated = false;

        for _ in 0..offset_lines {
            let Some(truncated) = super::super::read_bounded_line(&mut reader, &mut buffer).await? else {
                return Ok((String::new(), line_was_truncated, line_was_truncated));
            };
            line_was_truncated |= truncated;
        }

        let mut final_content = String::new();
        for line_index in 0..page_size_lines {
            let Some(truncated) = super::super::read_bounded_line(&mut reader, &mut buffer).await? else {
                return Ok((final_content, line_was_truncated, line_was_truncated));
            };
            line_was_truncated |= truncated;

            let line = String::from_utf8_lossy(&buffer);
            let line = line.trim_suffix('\n');
            let line = line.trim_suffix('\r');
            if line_index > 0 {
                final_content.push('\n');
            }
            final_content.push_str(line);
        }

        let has_following_line = super::super::read_bounded_line(&mut reader, &mut buffer).await?;
        let is_truncated = line_was_truncated || has_following_line.is_some();

        Ok((final_content, is_truncated, line_was_truncated))
    }

    /// Read file content by bytes with offset and page size
    async fn read_file_by_bytes(&self, file_path: &Path, input: &Input) -> Result<(String, bool, bool)> {
        let offset_bytes = input.offset_bytes.unwrap_or(0);
        let page_size_bytes = input.page_size_bytes.unwrap_or(8192);

        if page_size_bytes == 0 {
            return Err(anyhow!("Page size must be greater than 0"));
        }

        // Legacy path: raw bytes without line numbers
        let result = read_byte_range(file_path, offset_bytes, page_size_bytes, false).await?;
        Ok((result.content, result.has_more, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::grep_file::GrepSearchManager;
    use serde_json::json;
    use std::sync::Arc;
    use tempfile::TempDir;

    #[tokio::test]
    async fn read_file_paged_metadata_preserves_legacy_shape_without_response_round_trip() {
        let workspace = TempDir::new().expect("temp dir");
        let file_path = workspace.path().join("page.txt");
        std::fs::write(&file_path, "zero\none\ntwo\n").expect("write page");
        let file_ops = FileOpsTool::new(workspace.path().to_path_buf(), Arc::new(GrepSearchManager::default()));
        let input: Input = serde_json::from_value(json!({
            "path": file_path,
            "offset_lines": 1,
            "page_size_lines": 1
        }))
        .expect("input");

        let (content, metadata, truncated, line_truncated) =
            file_ops.read_file_paged(&file_path, &input).await.expect("paged read");

        assert_eq!(content, "one");
        assert!(truncated);
        assert!(!line_truncated);
        assert_eq!(
            metadata,
            json!({
                "size_bytes": 13,
                "size_lines": 1,
                "is_truncated": true,
                "line_truncated": false,
                "content_kind": "text",
                "encoding": "utf8",
                "offset_lines": 1,
                "page_size_lines": 1
            })
        );
    }
}
