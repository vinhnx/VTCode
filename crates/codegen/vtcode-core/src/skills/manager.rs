//! Skill discovery for one VT Code home, gated on bundled-skills consent.

use std::path::{Path, PathBuf};

#[cfg(test)]
use crate::skills::loader::discover_skill_metadata_lightweight_hermetic;
use crate::skills::loader::{SkillLoaderConfig, discover_skill_metadata_lightweight, find_git_root};
use crate::skills::model::SkillLoadOutcome;
use crate::skills::system::{install_system_skills, uninstall_system_skills};

pub(crate) struct SkillsManager {
    codex_home: PathBuf,
    bundled_skills_enabled: bool,
}

impl SkillsManager {
    /// Create a manager with an explicit bundled-skills permission.
    ///
    /// The flag is the consent-gated permission (see
    /// [`crate::skills::bundled_skills_install_permitted_for_workspace`]),
    /// not the raw config value: `false` skips the install, excludes the
    /// system discovery root, and removes our own cache directory.
    pub(crate) fn new_with_bundled_skills_enabled(codex_home: PathBuf, bundled_skills_enabled: bool) -> Self {
        if !bundled_skills_enabled {
            uninstall_system_skills(&codex_home);
        }
        Self { codex_home, bundled_skills_enabled }
    }

    /// Install the bundled system skills when consent permits.
    pub(crate) fn ensure_system_skills_installed(&self) {
        if self.bundled_skills_enabled
            && let Err(err) = install_system_skills(&self.codex_home)
        {
            tracing::warn!("lazy system skills installation failed: {err}");
        }
    }

    /// Skill metadata visible from `cwd`.
    pub(crate) fn skills_metadata_lightweight(&self, cwd: &Path) -> SkillLoadOutcome {
        self.ensure_system_skills_installed();
        discover_skill_metadata_lightweight(&self.loader_config(cwd))
    }

    #[cfg(test)]
    fn skills_metadata_lightweight_hermetic(&self, cwd: &Path) -> SkillLoadOutcome {
        discover_skill_metadata_lightweight_hermetic(&self.loader_config(cwd))
    }

    fn loader_config(&self, cwd: &Path) -> SkillLoaderConfig {
        SkillLoaderConfig {
            codex_home: self.codex_home.clone(),
            cwd: cwd.to_path_buf(),
            project_root: find_git_root(cwd),
            include_bundled_system_skills: self.bundled_skills_enabled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::loader::cache::clear_lightweight_skill_metadata_cache;
    use serial_test::serial;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    #[serial]
    fn clearing_the_cache_rediscovers_removed_skills() {
        clear_lightweight_skill_metadata_cache();

        let temp_home = TempDir::new().unwrap();
        let workspace = TempDir::new().unwrap();
        let manager = SkillsManager::new_with_bundled_skills_enabled(temp_home.path().to_path_buf(), true);
        let skill_dir = workspace.path().join(".agents/skills/clear-cache-skill");

        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: clear-cache-skill\ndescription: clear cache test\n---\n# Body\n",
        )
        .unwrap();

        let first = manager.skills_metadata_lightweight_hermetic(workspace.path());
        assert!(
            first.skills.iter().any(|skill| skill.name == "clear-cache-skill"),
            "expected first discovery to find test skill",
        );

        fs::remove_dir_all(&skill_dir).unwrap();

        let second = manager.skills_metadata_lightweight_hermetic(workspace.path());
        assert!(
            second.skills.iter().any(|skill| skill.name == "clear-cache-skill"),
            "expected cached discovery to preserve removed skill before the cache is cleared",
        );

        clear_lightweight_skill_metadata_cache();

        let third = manager.skills_metadata_lightweight_hermetic(workspace.path());
        assert!(
            !third.skills.iter().any(|skill| skill.name == "clear-cache-skill"),
            "expected clearing to flush lightweight discovery cache",
        );
    }

    #[test]
    fn test_skills_metadata_lightweight() {
        let temp_home = TempDir::new().unwrap();
        let manager = SkillsManager::new_with_bundled_skills_enabled(temp_home.path().to_path_buf(), true);

        let cwd = temp_home.path();

        // Lightweight discovery should work without errors
        let outcome = manager.skills_metadata_lightweight_hermetic(cwd);

        // Should return empty outcome (no skills in temp dir)
        // but should not crash or error
        assert_eq!(outcome.errors.len(), 0);
    }

    #[test]
    fn test_disabled_bundled_skills_remove_stale_system_cache() {
        let temp_home = TempDir::new().unwrap();
        let stale_skill_dir = temp_home.path().join("skills/.system/stale-skill");
        fs::create_dir_all(&stale_skill_dir).unwrap();
        fs::write(stale_skill_dir.join("SKILL.md"), "# stale\n").unwrap();

        let _manager = SkillsManager::new_with_bundled_skills_enabled(temp_home.path().to_path_buf(), false);

        assert!(!temp_home.path().join("skills/.system").exists());
    }

    #[test]
    fn test_disabled_bundled_skills_exclude_system_root_even_if_recreated() {
        let temp_home = TempDir::new().unwrap();
        let workspace = TempDir::new().unwrap();
        let bundled_skill_dir = temp_home.path().join("skills/.system/bundled-skill");
        fs::create_dir_all(&bundled_skill_dir).unwrap();
        fs::write(
            bundled_skill_dir.join("SKILL.md"),
            "---\nname: bundled-skill\ndescription: bundled\n---\n\n# Body\n",
        )
        .unwrap();

        let manager = SkillsManager::new_with_bundled_skills_enabled(temp_home.path().to_path_buf(), false);

        fs::create_dir_all(&bundled_skill_dir).unwrap();
        fs::write(
            bundled_skill_dir.join("SKILL.md"),
            "---\nname: bundled-skill\ndescription: bundled\n---\n\n# Body\n",
        )
        .unwrap();

        let outcome = manager.skills_metadata_lightweight_hermetic(workspace.path());
        assert!(outcome.skills.iter().all(|skill| skill.name != "bundled-skill"));
    }
}
