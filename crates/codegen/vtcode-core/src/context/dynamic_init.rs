//! Dynamic Context Discovery Initialization
//!
//! This module handles initialization of dynamic context discovery directories
//! and index files at agent startup.

use anyhow::Result;
use std::path::Path;
use tokio::fs;
use tracing::{debug, trace, warn};
use vtcode_commons::fs::bound_file;

use crate::exec::skills_index::SKILLS_INDEX_READ_DIRECTIVE;

/// Directory structure for dynamic context discovery
pub struct DynamicContextDirs {
    /// Root .vtcode directory
    pub(crate) vtcode_dir: std::path::PathBuf,
    /// Tool output spool directory
    pub(crate) tool_outputs: std::path::PathBuf,
    /// Conversation history directory
    pub(crate) history: std::path::PathBuf,
    /// MCP tools directory
    pub(crate) mcp_tools: std::path::PathBuf,
    /// Terminal sessions directory
    pub(crate) terminals: std::path::PathBuf,
    /// Skills directory
    pub(crate) skills: std::path::PathBuf,
}

impl DynamicContextDirs {
    /// Create directory structure from workspace root
    pub(crate) fn from_workspace(workspace: &Path) -> Self {
        let vtcode_dir = workspace.join(".vtcode");
        Self {
            tool_outputs: vtcode_dir.join("context").join("tool_outputs"),
            history: vtcode_dir.join("history"),
            mcp_tools: vtcode_dir.join("mcp").join("tools"),
            terminals: vtcode_dir.join("terminals"),
            skills: vtcode_dir.join("skills"),
            vtcode_dir,
        }
    }

    /// Get directories that should exist at startup.
    pub(crate) fn startup_dirs(&self) -> Vec<&std::path::PathBuf> {
        vec![&self.tool_outputs, &self.history, &self.terminals]
    }
}

/// Ignore rules for the state VT Code writes into a workspace. Files people
/// write and share, such as rules, skills, and agents, stay visible to git. The
/// file ignores itself, so it adds nothing to `git status`.
const STATE_GITIGNORE: &str = "\
# Written by VT Code. Session state can hold private conversation text.
# Edit this file freely: VT Code never overwrites it.
/.gitignore
/README.md
/checkpoints/
/code_temp/
/context/
/eval/traces/
/history/
/index/
/ipc/
/logs/
/mcp/
/session-guards/
/sessions/
/skills/index.md
/state/
/tasks/
/terminals/
/tmp/
/tool-output/
/tool-policy.json
/worktrees/
/worktrees.lock
";

/// Keep session state out of commits: agents and people run `git add -A`.
/// An existing file, or a symlink on the way to it, is left alone.
fn ensure_state_is_git_ignored(workspace: &Path) {
    let relative = Path::new(".vtcode").join(".gitignore");
    let result = vtcode_commons::canonicalize(workspace).and_then(|root| {
        bound_file::ensure_directory_beneath(&root, Path::new(".vtcode"))?;
        bound_file::write_file_beneath(&root, &relative, STATE_GITIGNORE.as_bytes())
    });
    match result {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => debug!(%error, "Failed to create .vtcode/.gitignore"),
    }
}

/// Initialize dynamic context discovery directories and index files
///
/// This should be called at agent startup when dynamic context is enabled.
pub async fn initialize_dynamic_context(
    workspace: &Path,
    config: &vtcode_config::DynamicContextConfig,
) -> Result<DynamicContextDirs> {
    // Sessions and logs are written even when dynamic context is off.
    ensure_state_is_git_ignored(workspace);

    if !config.enabled {
        debug!("Dynamic context discovery is disabled, skipping initialization");
        return Ok(DynamicContextDirs::from_workspace(workspace));
    }

    let dirs = DynamicContextDirs::from_workspace(workspace);

    // Create startup directories only; MCP/skills directories are created on demand.
    for dir in dirs.startup_dirs() {
        if let Err(e) = fs::create_dir_all(dir).await {
            warn!(
                path = %dir.display(),
                error = %e,
                "Failed to create dynamic context directory"
            );
        } else {
            trace!(path = %dir.display(), "Created dynamic context directory");
        }
    }

    // Create README in .vtcode explaining the directory structure
    let readme_path = dirs.vtcode_dir.join("README.md");
    if !fs::try_exists(&readme_path).await.unwrap_or(false) {
        let readme_content = generate_vtcode_readme();
        if let Err(e) = fs::write(&readme_path, &readme_content).await {
            warn!(error = %e, "Failed to create .vtcode/README.md");
        }
    }

    if config.sync_terminals {
        create_initial_terminals_index(&dirs.terminals).await;
    }

    debug!(
        workspace = %workspace.display(),
        "Initialized dynamic context discovery directories"
    );

    Ok(dirs)
}

/// Ensure MCP dynamic-context directories exist once MCP is activated.
pub async fn ensure_mcp_dynamic_context(workspace: &Path, config: &vtcode_config::DynamicContextConfig) -> Result<()> {
    if !config.enabled || !config.sync_mcp_tools {
        return Ok(());
    }

    let dirs = DynamicContextDirs::from_workspace(workspace);
    if let Err(e) = fs::create_dir_all(&dirs.mcp_tools).await {
        warn!(
            path = %dirs.mcp_tools.display(),
            error = %e,
            "Failed to create MCP dynamic context directory"
        );
        return Ok(());
    }
    create_initial_mcp_index(&dirs.mcp_tools).await;
    Ok(())
}

/// Ensure skills dynamic-context directories exist once skills are activated.
pub async fn ensure_skills_dynamic_context(
    workspace: &Path,
    config: &vtcode_config::DynamicContextConfig,
) -> Result<()> {
    if !config.enabled || !config.sync_skills {
        return Ok(());
    }

    let dirs = DynamicContextDirs::from_workspace(workspace);
    if let Err(e) = fs::create_dir_all(&dirs.skills).await {
        warn!(
            path = %dirs.skills.display(),
            error = %e,
            "Failed to create skills dynamic context directory"
        );
        return Ok(());
    }
    create_initial_skills_index(&dirs.skills).await;
    Ok(())
}

/// Generate README content for .vtcode directory
fn generate_vtcode_readme() -> String {
    r#"# VT Code Dynamic Context Directory

This directory contains dynamic context files for VT Code agent operations.

## Directory Structure

```
.vtcode/
  context/
    tool_outputs/     # Large tool outputs spooled to files
  history/            # Conversation history during summarization
  mcp/
    tools/            # MCP tool descriptions and schemas
    status.json       # MCP provider status
  skills/
    index.md          # Available skills index
    {skill_name}/     # Individual skill directories
  terminals/
    index.md          # Terminal sessions index
    {session_id}.txt  # Terminal session output
```

## Purpose

These files implement **dynamic context discovery** - a pattern where large outputs
are written to files instead of being truncated. This allows the agent to:

1. Inspect full tool-output files on demand with `exec_command.cmd` using `sed`, `cat`, or `rg`
2. Search code with advanced `code_search`, and search spooled text with `exec_command.cmd` plus `rg`
3. Recover conversation details lost during summarization
4. Discover available skills and MCP tools efficiently

## Configuration

Configure in `vtcode.toml`:

```toml
[context.dynamic]
enabled = true
tool_output_threshold = 8192  # Bytes before spooling
sync_terminals = true
persist_history = true
sync_mcp_tools = true
sync_skills = true
```

---
*This directory is managed by VT Code. Files may be automatically created, updated, or cleaned up.*
"#
    .to_string()
}

/// Create initial skills index.md
async fn create_initial_skills_index(skills_dir: &Path) {
    let index_path = skills_dir.join("index.md");
    if fs::try_exists(&index_path).await.unwrap_or(false) {
        return;
    }

    let content = format!(
        "# Skills Index\n\nThis file lists all available skills for dynamic discovery.\n{SKILLS_INDEX_READ_DIRECTIVE}*No skills available yet.*\n\nCreate skills using the `save_skill` tool.\n\n---\n*Generated automatically. Do not edit manually.*\n"
    );

    if let Err(e) = fs::write(&index_path, content).await {
        warn!(error = %e, "Failed to create initial skills index");
    }
}

/// Create initial terminals index.md
async fn create_initial_terminals_index(terminals_dir: &Path) {
    let index_path = terminals_dir.join("index.md");
    if fs::try_exists(&index_path).await.unwrap_or(false) {
        return;
    }

    let content = r#"# Terminal Sessions Index

This file lists all active terminal sessions for dynamic discovery.
Use `exec_command.cmd` with `sed`, `cat`, or `rg` on individual session files for full output.

*No active terminal sessions.*

---
*Generated automatically. Do not edit manually.*
"#;

    if let Err(e) = fs::write(&index_path, content).await {
        warn!(error = %e, "Failed to create initial terminals index");
    }
}

/// Create initial MCP tools index.md
async fn create_initial_mcp_index(mcp_tools_dir: &Path) {
    let index_path = mcp_tools_dir.join("index.md");
    if fs::try_exists(&index_path).await.unwrap_or(false) {
        return;
    }

    let content = r#"# MCP Tools Index

This file lists all available MCP tools for dynamic discovery.
Use `exec_command.cmd` with `sed`, `cat`, or `rg` on individual tool files for full schema details.

*No MCP tools available.*

Configure MCP servers in `vtcode.toml` or `.mcp.json`.

---
*Generated automatically. Do not edit manually.*
"#;

    if let Err(e) = fs::write(&index_path, content).await {
        warn!(error = %e, "Failed to create initial MCP tools index");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn git(workspace: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(["-c", "core.excludesFile=/dev/null"])
            .args(args)
            .current_dir(workspace)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }

    #[tokio::test]
    async fn staging_everything_leaves_session_state_out_and_keeps_shared_files() {
        for enabled in [true, false] {
            let temp = tempdir().unwrap();
            let workspace = temp.path();
            git(workspace, &["init", "-q"]);
            let config = vtcode_config::DynamicContextConfig { enabled, ..Default::default() };
            initialize_dynamic_context(workspace, &config).await.unwrap();

            let state = [
                "sessions/s1/events.jsonl",
                "logs/trajectory.jsonl",
                "context/x.txt",
                "tool-policy.json",
                "eval/traces/task-attempt-1.jsonl",
                "code_temp/exec_1.py",
                "ipc/request.json",
                "tool-output/run.txt",
                "skills/index.md",
                "tmp/before-task-x/file.py",
            ];
            let shared = ["rules/style.md", "skills/deploy/SKILL.md"];
            for file in state.iter().chain(&shared) {
                let path = workspace.join(".vtcode").join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, "x").unwrap();
            }
            git(workspace, &["add", "-A"]);
            let staged = git(workspace, &["diff", "--cached", "--name-only"]);
            assert_eq!(staged, ".vtcode/rules/style.md\n.vtcode/skills/deploy/SKILL.md\n", "enabled: {enabled}");
        }
    }

    #[tokio::test]
    async fn an_existing_state_gitignore_is_kept() {
        let temp = tempdir().unwrap();
        let ignore = temp.path().join(".vtcode").join(".gitignore");
        std::fs::create_dir_all(ignore.parent().unwrap()).unwrap();
        std::fs::write(&ignore, "mine\n").unwrap();
        initialize_dynamic_context(temp.path(), &Default::default()).await.unwrap();
        assert_eq!(std::fs::read_to_string(&ignore).unwrap(), "mine\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_state_gitignore_is_not_written_through_a_symlink() {
        let temp = tempdir().unwrap();
        let outside = tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), temp.path().join(".vtcode")).unwrap();
        initialize_dynamic_context(
            temp.path(),
            &vtcode_config::DynamicContextConfig { enabled: false, ..Default::default() },
        )
        .await
        .unwrap();
        assert!(!outside.path().join(".gitignore").exists());
    }

    #[tokio::test]
    async fn test_initialize_dynamic_context() {
        let temp = tempdir().unwrap();
        let config = vtcode_config::DynamicContextConfig::default();

        let dirs = initialize_dynamic_context(temp.path(), &config).await.unwrap();

        assert!(dirs.vtcode_dir.exists());
        assert!(dirs.tool_outputs.exists());
        assert!(dirs.history.exists());
        assert!(dirs.terminals.exists());
        assert!(!dirs.skills.exists());
        assert!(!dirs.mcp_tools.exists());

        // Check README was created
        assert!(dirs.vtcode_dir.join("README.md").exists());
        let readme = fs::read_to_string(dirs.vtcode_dir.join("README.md")).await.unwrap();
        assert!(readme.contains("`exec_command.cmd`"));
        assert!(readme.contains("`code_search`"));

        // Check startup index files were created
        assert!(dirs.terminals.join("index.md").exists());
        let terminals_index = fs::read_to_string(dirs.terminals.join("index.md")).await.unwrap();
        assert!(terminals_index.contains("`exec_command.cmd` with `sed`, `cat`, or `rg`"));
        assert!(!dirs.skills.join("index.md").exists());
        assert!(!dirs.mcp_tools.join("index.md").exists());
    }

    #[tokio::test]
    async fn test_disabled_skips_creation() {
        let temp = tempdir().unwrap();
        let config = vtcode_config::DynamicContextConfig { enabled: false, ..Default::default() };

        let dirs = initialize_dynamic_context(temp.path(), &config).await.unwrap();

        // Directories should not be created when disabled
        assert!(!dirs.tool_outputs.exists() && !dirs.history.exists() && !dirs.terminals.exists());
        assert!(!dirs.vtcode_dir.join("README.md").exists());
    }

    #[tokio::test]
    async fn test_ensure_mcp_dynamic_context() {
        let temp = tempdir().unwrap();
        let config = vtcode_config::DynamicContextConfig::default();

        ensure_mcp_dynamic_context(temp.path(), &config).await.unwrap();

        let dirs = DynamicContextDirs::from_workspace(temp.path());
        assert!(dirs.mcp_tools.exists());
        assert!(dirs.mcp_tools.join("index.md").exists());
        let index = fs::read_to_string(dirs.mcp_tools.join("index.md")).await.unwrap();
        assert!(index.contains("`exec_command.cmd` with `sed`, `cat`, or `rg`"));
    }

    #[tokio::test]
    async fn test_ensure_skills_dynamic_context() {
        let temp = tempdir().unwrap();
        let config = vtcode_config::DynamicContextConfig::default();

        ensure_skills_dynamic_context(temp.path(), &config).await.unwrap();

        let dirs = DynamicContextDirs::from_workspace(temp.path());
        assert!(dirs.skills.exists());
        assert!(dirs.skills.join("index.md").exists());
        let index = fs::read_to_string(dirs.skills.join("index.md")).await.unwrap();
        assert!(index.contains("`exec_command.cmd` with `find`, `sed`, or `cat`"));
    }
}
