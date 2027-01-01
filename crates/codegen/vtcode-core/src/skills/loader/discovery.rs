use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tracing::warn;

use super::{SkillLoaderConfig, SkillRoot, SkillRootKind};
use crate::skills::cli_bridge::{CliToolBridge, CliToolConfig};
use crate::skills::locations::{MAX_DISCOVERY_DEPTH, MAX_DISCOVERY_DIRS, discovery_dir_skipped};
use crate::skills::model::{SkillErrorInfo, SkillLoadOutcome, SkillMetadata, SkillScope};
use crate::skills::system::system_cache_root_dir;
use vtcode_agent_plugins::LoadedPlugin;
use vtcode_commons::VtCodePaths;

pub(crate) fn skill_roots_with_home_dir(config: &SkillLoaderConfig, home_dir: Option<&Path>) -> Vec<SkillRoot> {
    use SkillRootKind::{Plugins, Skills, Tools};

    let mut roots = Vec::new();
    let mut add = |path: PathBuf, scope: SkillScope, kind: SkillRootKind| roots.push(SkillRoot { path, scope, kind });

    for repo_dir in repo_skill_search_dirs(config) {
        add(repo_dir.join(".agents/skills"), SkillScope::Repo, Skills);
        // Claude Code interop: a repo that only ships `.claude/skills`
        // (no `.agents/skills` bridge) still contributes its skills.
        // Canonical `.agents/skills` roots are discovered first, and
        // `dedup_and_sort` drops same-path/same-name duplicates, so a
        // symlinked bridge never double-loads.
        add(repo_dir.join(".claude/skills"), SkillScope::Repo, Skills);
    }

    if let Some(project_root) = &config.project_root {
        add(project_root.join(".agents/plugins"), SkillScope::Repo, Plugins);
        add(project_root.join("tools"), SkillScope::Repo, Tools);
        add(project_root.join("vendor/tools"), SkillScope::Repo, Tools);
    }

    if let Some(home) = home_dir {
        add(home.join(".agents/plugins"), SkillScope::User, Plugins);
        add(home.join(".agents/skills"), SkillScope::User, Skills);
        // Claude Code interop, mirroring `.claude/agents` subagent discovery.
        add(home.join(".claude/skills"), SkillScope::User, Skills);

        if let Ok(paths) = VtCodePaths::resolve()
            && dirs::home_dir().as_deref() == Some(home)
        {
            add(paths.data_dir().join("skills"), SkillScope::User, Skills);
            add(paths.legacy_dir().join("skills"), SkillScope::User, Skills);
            add(paths.plugins_dir(), SkillScope::User, Plugins);
            add(paths.legacy_dir().join("plugins"), SkillScope::User, Plugins);
        }
    }

    #[cfg(unix)]
    add(PathBuf::from("/etc/codex/skills"), SkillScope::Admin, Skills);

    if config.include_bundled_system_skills {
        add(system_cache_root_dir(&config.codex_home), SkillScope::System, Skills);
    }

    roots
}

fn repo_skill_search_dirs(config: &SkillLoaderConfig) -> Vec<PathBuf> {
    let stop = config.project_root.clone().unwrap_or_else(|| config.cwd.clone());
    let mut dirs = Vec::new();
    let mut current = config.cwd.clone();

    loop {
        dirs.push(current.clone());
        if current == stop {
            break;
        }
        let Some(parent) = current.parent() else {
            break;
        };
        current = parent.to_path_buf();
    }

    dirs
}

pub(crate) fn find_git_root(path: &Path) -> Option<PathBuf> {
    let mut current = Some(path);
    while let Some(dir) = current {
        if dir.join(".git").exists() {
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
    }
    None
}

pub(crate) fn discover_metadata_under_root(root: &SkillRoot, outcome: &mut SkillLoadOutcome) {
    let Ok(root_path) = dunce::canonicalize(&root.path) else {
        return;
    };

    if !root_path.is_dir() {
        return;
    }

    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::from([(root_path, 0)]);
    let mut dirs_visited: usize = 0;
    while let Some((dir, depth)) = queue.pop_front() {
        dirs_visited += 1;
        if dirs_visited > MAX_DISCOVERY_DIRS {
            warn!(
                "skill discovery dir budget ({MAX_DISCOVERY_DIRS}) exhausted under {}; some skills may be missing",
                root.path.display()
            );
            return;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                tracing::debug!("failed to read skills dir {}: {e:#}", dir.display());
                continue;
            }
        };

        for entry in entries.flatten() {
            let path = entry.path();
            let Some(file_name) = path.file_name().and_then(|f| f.to_str()) else {
                continue;
            };
            if file_name.starts_with('.') || discovery_dir_skipped(file_name) {
                continue;
            }

            if path.is_dir() {
                match root.kind {
                    SkillRootKind::Skills => {}
                    SkillRootKind::Tools => {
                        if let Ok(Some(tool)) = try_load_tool_from_dir(&path, root.scope) {
                            outcome.skills.push(tool);
                        }
                    }
                    // A plugin directory is a unit: once it loads, the walk never
                    // descends into it looking for more skills.
                    SkillRootKind::Plugins => {
                        if ingest_plugin_skills(&path, root.scope, outcome) {
                            continue;
                        }
                    }
                }
                if depth < MAX_DISCOVERY_DEPTH {
                    queue.push_back((path, depth + 1));
                }
            } else if file_name == "SKILL.md" {
                match read_skill_metadata(&path, root.scope) {
                    Ok(skill) => outcome.skills.push(skill),
                    Err(_) if root.scope == SkillScope::System => {}
                    Err(err) => outcome.errors.push(SkillErrorInfo { path, message: err.to_string() }),
                }
            }
        }
    }
}

fn read_skill_metadata(path: &Path, scope: SkillScope) -> Result<SkillMetadata> {
    let contents = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let (manifest, _) = crate::skills::manifest::parse_skill_content(&contents)?;
    Ok(SkillMetadata {
        name: manifest.name.clone(),
        description: manifest.description.clone(),
        short_description: None,
        path: path.to_path_buf(),
        scope,
        manifest: Some(manifest.into()),
    })
}

/// Load a CLI tool directory; a directory that is not a tool yields `None`
/// unless it declares itself one with `tool.json`.
fn try_load_tool_from_dir(path: &Path, scope: SkillScope) -> Result<Option<SkillMetadata>> {
    match CliToolBridge::from_directory(path) {
        Ok(tool) => tool_config_to_metadata(&tool.config, scope).map(Some),
        Err(err) if path.join("tool.json").exists() => Err(err),
        Err(_) => Ok(None),
    }
}

/// Load a portable Agent Plugin from `path` and add its skills to `outcome`.
/// Returns `false` when `path` is not a valid plugin.
fn ingest_plugin_skills(path: &Path, scope: SkillScope, outcome: &mut SkillLoadOutcome) -> bool {
    let Ok(loaded) = LoadedPlugin::load_from_dir(path) else {
        return false;
    };
    outcome.skills.extend(loaded.skills.iter().map(|skill| SkillMetadata {
        name: skill.name.clone(),
        description: skill.manifest.description.clone(),
        short_description: None,
        path: skill.skill_md_path.clone(),
        scope,
        manifest: Some(Box::new(skill.manifest.clone())),
    }));
    true
}

pub(crate) fn tool_config_to_metadata(config: &CliToolConfig, scope: SkillScope) -> Result<SkillMetadata> {
    Ok(SkillMetadata {
        name: config.name.clone(),
        description: config.description.clone(),
        short_description: None,
        path: config.executable_path.clone(), // Path to executable is the "path" of the skill?
        // Or path to directory? Reference uses SKILL.md path.
        // Here we use executable path or tool directory.
        scope,
        manifest: None, // CLI tools don't have a manifest in the same sense, or we could synthesize one
    })
}
