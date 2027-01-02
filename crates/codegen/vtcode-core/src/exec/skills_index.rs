//! Layout helpers for the generated skills index (`.agents/skills/index.md`).

use std::path::{Path, PathBuf};

/// Path of the generated skills index of a workspace.
pub fn skills_index_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join(".agents").join("skills").join("index.md")
}

/// Markdownlint rules disabled in generated skill indexes. Skill descriptions
/// are user-authored prose (long lines, `<placeholder>` text) that the
/// generator must not rewrite; every other rule stays enforced.
pub const SKILLS_INDEX_LINT_DIRECTIVE: &str = "<!-- markdownlint-disable MD013 MD033 -->\n\n";

/// How a generated skills index tells the model to read a full skill doc.
/// Names only the universal shell-read surface: `read_file` is a removed
/// public tool name, so indexes must never advise it.
pub const SKILLS_INDEX_READ_DIRECTIVE: &str =
    "Use `exec_command.cmd` with `find`, `sed`, or `cat` on individual skill directories for full documentation.\n\n";

/// Append a table header whose delimiter row uses the same spaced `| x |`
/// style as the generated body rows, as markdownlint MD060 requires.
pub fn push_index_table_header(content: &mut String, columns: &[&str]) {
    content.push_str("| ");
    content.push_str(&columns.join(" | "));
    content.push_str(" |\n|");
    for _ in columns {
        content.push_str(" --- |");
    }
    content.push('\n');
}

/// End a generated skills index with exactly one blank line before the
/// footer rule, so the rule never turns a preceding line into a setext heading
/// and never leaves consecutive blank lines (MD012).
pub fn finish_skills_index(content: &mut String) {
    content.truncate(content.trim_end().len());
    content.push_str("\n\n---\n\n*Generated automatically. Do not edit manually.*\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_table_header_delimiter_matches_body_row_style() {
        let mut content = String::new();
        push_index_table_header(&mut content, &["Name", "Description", "Type"]);
        assert_eq!(content, "| Name | Description | Type |\n| --- | --- | --- |\n");
    }

    #[test]
    fn finish_skills_index_leaves_exactly_one_blank_line_before_the_rule() {
        for body in ["Create skills.\n", "- **Path**: `x`\n\n", "- **Path**: `x`\n\n\n"] {
            let mut content = body.to_string();
            finish_skills_index(&mut content);
            let footer = "\n\n---\n\n*Generated automatically. Do not edit manually.*\n";
            assert!(content.ends_with(footer), "{content:?}");
            assert!(!content.contains("\n\n\n"), "{content:?}");
        }
    }
}
