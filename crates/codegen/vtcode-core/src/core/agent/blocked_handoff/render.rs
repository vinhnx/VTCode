//! Markdown rendering and YAML front matter for blocked-handoff files.
//!
//! Front-matter values are written as double-quoted scalars in JSON string
//! syntax, which is also valid YAML. A workspace path or summary containing a
//! newline, `:`, or quote therefore cannot add a key or shadow a later one
//! (such as `archive_file`, which selects the archive marked resolved).

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use super::{BlockedHandoffPaths, BlockedHandoffResume, PLAN_MODE_HANDOFF_GUIDANCE};

/// Quote `value` as a front-matter scalar.
pub(super) fn quoted_scalar(value: &str) -> String {
    serde_json::Value::String(value.to_string()).to_string()
}

/// Read a front-matter scalar written by [`quoted_scalar`], or a legacy
/// unquoted / loosely quoted value from files written before quoting.
pub(super) fn parse_scalar(raw: &str) -> Cow<'_, str> {
    let trimmed = raw.trim();
    if trimmed.starts_with('"')
        && let Ok(value) = serde_json::from_str::<String>(trimmed)
    {
        return Cow::Owned(value);
    }
    Cow::Borrowed(trimmed.trim_matches('"').trim_matches('\'').trim())
}

/// Value of `expected_key` in the front matter of `content`.
pub(super) fn front_matter_value<'a>(content: &'a str, expected_key: &str) -> Option<Cow<'a, str>> {
    let mut lines = content.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            return None;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        if key.trim() == expected_key {
            return Some(parse_scalar(value));
        }
    }
    None
}

pub(super) fn render_blocked_handoff(
    workspace: &Path,
    session_id: &str,
    outcome_code: &str,
    blocker_summary: &str,
    handoff_paths: BlockedHandoffPaths<'_>,
    relevant_paths: &[PathBuf],
    created_at: String,
    resume: BlockedHandoffResume<'_>,
    planning_active: bool,
) -> String {
    let mut paths = vec![
        workspace.to_path_buf(),
        handoff_paths.current.to_path_buf(),
        handoff_paths.archive.to_path_buf(),
    ];
    for path in relevant_paths {
        if !paths.iter().any(|existing| existing == path) {
            paths.push(path.clone());
        }
    }

    let relevant_paths_section = paths
        .iter()
        .map(|path| format!("- `{}`", path.display()))
        .collect::<Vec<_>>()
        .join("\n");

    let (resume_front_matter, resume_metadata, resume_actionable) = match resume {
        BlockedHandoffResume::Available(identifier) => (
            format!("resume_command: {}\n", quoted_scalar(&format!("vtcode --resume {}", identifier.as_str()))),
            format!("- Resume command: `vtcode --resume {}`\n", identifier.as_str()),
            format!("- From terminal: Run `vtcode --resume {}`\n", identifier.as_str()),
        ),
        BlockedHandoffResume::Unavailable(explanation) => {
            (String::new(), format!("- Resume unavailable: {}\n", explanation.trim()), String::new())
        }
    };

    let actionable_steps = format!(
        "## Actionable Next Steps\n\n- In this session: Type `continue` to retry with retained history, or provide alternative instructions.\n{resume_actionable}- Archived details: `{}`.\n- Live pointer: `{}` may be cleared after this session recovers successfully.{plan_mode_actionable}",
        handoff_paths.archive.display(),
        handoff_paths.current.display(),
        plan_mode_actionable = if planning_active {
            format!("\n{PLAN_MODE_HANDOFF_GUIDANCE}")
        } else {
            String::new()
        },
    );
    let archive_file = handoff_paths
        .archive
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown");

    format!(
        "---\nsession_id: {}\noutcome: {}\ncreated_at: {}\nworkspace: {}\narchive_file: {}\n{resume_front_matter}---\n\n# Blocker Summary\n\n{}\n\n{}\n\n# Session Tracker Snapshot\n\n_Tracker snapshot unavailable: `.vtcode/tasks/current_task.md` is workspace-global and is not safe to attribute to this session._\n\n# Relevant Paths\n\n{}\n\n# Resume Metadata\n\n- Session ID: `{session_id}`\n- Outcome: `{outcome_code}`\n{resume_metadata}",
        quoted_scalar(session_id),
        quoted_scalar(outcome_code),
        quoted_scalar(&created_at),
        quoted_scalar(&workspace.display().to_string()),
        quoted_scalar(archive_file),
        blocker_summary.trim(),
        actionable_steps,
        relevant_paths_section,
    )
}

#[cfg(test)]
mod tests {
    use super::{front_matter_value, parse_scalar, quoted_scalar};

    #[test]
    fn quoted_values_cannot_add_or_shadow_front_matter_keys() {
        let hostile_workspace = "/tmp/ws\narchive_file: other.md\nsession_id: forged";
        let content = format!(
            "---\nsession_id: {}\nworkspace: {}\narchive_file: {}\n---\n",
            quoted_scalar("real-session"),
            quoted_scalar(hostile_workspace),
            quoted_scalar("blocked-real.md"),
        );
        assert_eq!(content.lines().count(), 5, "the hostile value stays on one line");
        assert_eq!(front_matter_value(&content, "archive_file").as_deref(), Some("blocked-real.md"));
        assert_eq!(front_matter_value(&content, "session_id").as_deref(), Some("real-session"));
        assert_eq!(front_matter_value(&content, "workspace").as_deref(), Some(hostile_workspace));
    }

    #[test]
    fn legacy_unquoted_and_loosely_quoted_values_still_read() {
        assert_eq!(parse_scalar(" blocked-1.md "), "blocked-1.md");
        assert_eq!(parse_scalar("\"vtcode --resume abc\""), "vtcode --resume abc");
        assert_eq!(parse_scalar(r#""C:\\work\\repo""#), r"C:\work\repo", "escapes decode");
        assert_eq!(parse_scalar("'single'"), "single");
        assert_eq!(parse_scalar("2026-12-06T00:00:00+00:00"), "2026-12-06T00:00:00+00:00");
    }
}
