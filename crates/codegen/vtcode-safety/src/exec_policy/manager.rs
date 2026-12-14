//! Execution policy manager.
//!
//! Coordinates policy evaluation, approval requirements, and sandbox enforcement.
//! Inspired by Codex's ExecPolicyManager pattern.

#[cfg(test)]
use super::policy::Decision;
use super::policy::Policy;
use anyhow::{Context, Result};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::RwLock;
use vtcode_commons::VtCodePaths;

/// Manages execution policies and authorization decisions.
pub struct ExecPolicyManager {
    /// The current policy.
    policy: RwLock<Policy>,

    /// Workspace root for path validation.
    #[expect(
        dead_code,
        reason = "The workspace root is retained for the policy-manager constructor ABI and future path-aware policy checks."
    )]
    workspace_root: PathBuf,
}

impl ExecPolicyManager {
    /// Create a new policy manager.
    #[cfg(test)]
    fn new(workspace_root: PathBuf) -> Self {
        Self {
            policy: RwLock::new(Policy::empty()),
            workspace_root,
        }
    }

    /// Create with default configuration.
    #[cfg(test)]
    fn with_defaults(workspace_root: PathBuf) -> Self {
        Self::new(workspace_root)
    }

    /// Load policy from a file.
    pub async fn load_policy(&self, path: &Path) -> Result<()> {
        let parser = super::parser::PolicyParser::new();
        let loaded_policy = parser.load_file(path).await.context("Failed to load policy file")?;

        let mut policy = self.policy.write().await;
        *policy = loaded_policy;
        Ok(())
    }

    /// Load rule files as precedence layers, highest precedence first.
    /// For a shared pattern the first layer wins; distinct patterns keep layer
    /// order in the evaluation list, so a specific high-precedence rule outranks
    /// a broad low-precedence one. Missing files are skipped. Returns the
    /// number of files actually loaded.
    pub async fn load_policy_layers(&self, layers: &[PathBuf]) -> Result<usize> {
        let parser = super::parser::PolicyParser::new();
        let mut merged = Policy::empty();
        let mut seen_patterns: HashSet<Vec<String>> = HashSet::new();
        let mut loaded = 0usize;
        for layer in layers {
            if !layer.is_file() {
                continue;
            }
            let layer_policy = parser
                .load_file(layer)
                .await
                .with_context(|| format!("Failed to load policy layer {}", layer.display()))?;
            for rule in layer_policy.rules() {
                if seen_patterns.insert(rule.pattern.clone()) {
                    merged.add_prefix_rule(&rule.pattern, rule.decision)?;
                }
            }
            loaded += 1;
        }
        let mut policy = self.policy.write().await;
        *policy = merged;
        Ok(loaded)
    }
}

/// Shared reference to an ExecPolicyManager.
pub type SharedExecPolicyManager = Arc<ExecPolicyManager>;

/// Canonical rule-file layers for `workspace_root`, highest precedence first:
/// `<workspace>/.vtcode/rules/*.rules` (project rules), then user rules from
/// the canonical config directory's `rules/`, then legacy `~/.vtcode/rules/`.
/// Files within a directory load in sorted order; missing directories yield no
/// layers. Both user roots stay in the list so installations that have not
/// migrated to the native/XDG layout keep loading their personal rules.
pub fn rules_layers(workspace_root: &Path) -> Vec<PathBuf> {
    match VtCodePaths::resolve() {
        Ok(paths) => rules_layers_for_paths(workspace_root, &paths),
        Err(_) => {
            // Path resolution failure must not silently drop user rules.
            let mut user_roots = Vec::new();
            if let Some(home) = dirs::home_dir() {
                user_roots.push(home.join(".vtcode").join("rules"));
            }
            rules_layers_from(workspace_root, &user_roots)
        }
    }
}

/// Resolve the user rule roots from one path policy snapshot. Pure over the
/// snapshot so the canonical-config wiring is testable without process env.
fn rules_layers_for_paths(workspace_root: &Path, paths: &VtCodePaths) -> Vec<PathBuf> {
    let user_roots = [paths.config_dir().join("rules"), paths.legacy_dir().join("rules")];
    rules_layers_from(workspace_root, &user_roots)
}

/// Pure core of [`rules_layers`]: enumerate layers from explicit roots so the
/// precedence contract is testable without mutating process-global environment.
fn rules_layers_from(workspace_root: &Path, user_roots: &[PathBuf]) -> Vec<PathBuf> {
    fn dir_layers(dir: PathBuf) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("rules"))
            .collect();
        files.sort();
        files
    }

    let mut layers = dir_layers(workspace_root.join(".vtcode").join("rules"));
    let mut seen: HashSet<PathBuf> = layers.iter().cloned().collect();
    for root in user_roots {
        for path in dir_layers(root.clone()) {
            // An override can make the canonical root coincide with the
            // legacy root. Keep the first occurrence; `Vec::dedup` would miss
            // non-adjacent duplicates once a directory holds several files.
            if seen.insert(path.clone()) {
                layers.push(path);
            }
        }
    }
    layers
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn invalid_reload_preserves_active_policy() {
        let dir = tempdir().unwrap();
        let manager = ExecPolicyManager::with_defaults(dir.path().to_path_buf());
        let active = dir.path().join("active.rules");
        let valid = dir.path().join("valid.rules");
        let invalid = dir.path().join("invalid.rules");
        std::fs::write(&active, "forbidden: git\nallow: custom").unwrap();
        std::fs::write(&valid, "allow: git\nforbidden: custom").unwrap();
        std::fs::write(&invalid, "allow: echo\nallow: ").unwrap();
        manager.load_policy(&active).await.unwrap();
        let before = manager.policy.read().await.rules().to_vec();
        assert!(manager.load_policy(&invalid).await.is_err());
        assert_eq!(manager.policy.read().await.rules(), before);
        assert!(manager.load_policy_layers(&[valid, invalid]).await.is_err());
        assert_eq!(manager.policy.read().await.rules(), before);
        assert_eq!(manager.policy.read().await.check(&["git".into()]).decision(), Decision::Forbidden);
        assert_eq!(manager.policy.read().await.check(&["custom".into()]).decision(), Decision::Allow);
    }

    #[tokio::test]
    async fn load_policy_layers_first_layer_wins_on_duplicate_patterns() {
        let workspace = tempdir().unwrap();
        let ws_rules = workspace.path().join(".vtcode").join("rules");
        std::fs::create_dir_all(&ws_rules).unwrap();
        std::fs::write(ws_rules.join("project.rules"), "allow: git push\n").unwrap();

        let user = tempdir().unwrap();
        let user_rules = user.path().join("rules");
        std::fs::create_dir_all(&user_rules).unwrap();
        std::fs::write(user_rules.join("user.rules"), "prompt: git push\nforbidden: rm\n").unwrap();

        let manager = ExecPolicyManager::with_defaults(workspace.path().to_path_buf());
        let layers = vec![ws_rules.join("project.rules"), user_rules.join("user.rules")];
        let loaded = manager.load_policy_layers(&layers).await.unwrap();
        assert_eq!(loaded, 2);

        // The workspace layer's `allow` wins over the user layer's `prompt`
        // for the same pattern.
        let result = manager.policy.read().await.check(&["git".to_string(), "push".to_string()]);
        assert_eq!(result.decision(), Decision::Allow);

        // Patterns only present in the lower-precedence layer still apply.
        let result = manager
            .policy
            .read()
            .await
            .check(&["rm".to_string(), "-rf".to_string(), "/".to_string()]);
        assert_eq!(result.decision(), Decision::Forbidden);
    }

    #[tokio::test]
    async fn load_policy_layers_skips_missing_files() {
        let dir = tempdir().unwrap();
        let manager = ExecPolicyManager::with_defaults(dir.path().to_path_buf());
        let loaded = manager
            .load_policy_layers(&[dir.path().join("does-not-exist.rules")])
            .await
            .unwrap();
        assert_eq!(loaded, 0);
    }

    #[test]
    fn rules_layers_lists_workspace_files_sorted_before_user_layers() {
        let workspace = tempdir().unwrap();
        let ws_rules = workspace.path().join(".vtcode").join("rules");
        std::fs::create_dir_all(&ws_rules).unwrap();
        std::fs::write(ws_rules.join("b.rules"), "").unwrap();
        std::fs::write(ws_rules.join("a.rules"), "").unwrap();
        std::fs::write(ws_rules.join("ignored.txt"), "").unwrap();

        let layers = rules_layers(workspace.path());
        // Workspace rules come first (highest precedence), sorted; non-`.rules`
        // files are excluded. User layers (if any exist under $HOME) come after.
        let workspace_count = layers
            .iter()
            .take_while(|p| p.starts_with(ws_rules.join("a.rules").parent().unwrap()))
            .count();
        assert!(workspace_count >= 2, "expected workspace rules layers, got {layers:?}");
        assert_eq!(layers[0].file_name().unwrap(), "a.rules");
        assert_eq!(layers[1].file_name().unwrap(), "b.rules");
        assert!(layers.iter().all(|p| p.extension().and_then(|e| e.to_str()) == Some("rules")));
    }

    #[test]
    fn rules_layers_for_paths_wires_canonical_config_before_legacy() {
        // Build a path policy from explicit values so the production wrapper's
        // config-dir wiring is verified without mutating process-global env.
        let canonical = tempdir().unwrap();
        let legacy = tempdir().unwrap();
        let paths = VtCodePaths::from_environment(&[
            ("VTCODE_CONFIG", canonical.path().to_str().unwrap()),
            ("VTCODE_HOME", legacy.path().to_str().unwrap()),
        ])
        .expect("resolve explicit path policy");

        let canonical_rules = canonical.path().join("rules");
        let legacy_rules = legacy.path().join("rules");
        std::fs::create_dir_all(&canonical_rules).unwrap();
        std::fs::create_dir_all(&legacy_rules).unwrap();
        std::fs::write(canonical_rules.join("canonical.rules"), "").unwrap();
        std::fs::write(legacy_rules.join("legacy.rules"), "").unwrap();

        let workspace = tempdir().unwrap();
        let layers = rules_layers_for_paths(workspace.path(), &paths);
        let names: Vec<_> = layers
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["canonical.rules", "legacy.rules"]);
    }

    #[test]
    fn rules_layers_load_canonical_user_rules_and_keep_legacy_fallback() {
        let workspace = tempdir().unwrap();
        let ws_rules = workspace.path().join(".vtcode").join("rules");
        let canonical = tempdir().unwrap();
        let canonical_rules = canonical.path().join("rules");
        let legacy = tempdir().unwrap();
        let legacy_rules = legacy.path().join("rules");

        for (dir, file) in [
            (&ws_rules, "project.rules"),
            (&canonical_rules, "canonical.rules"),
            (&legacy_rules, "legacy.rules"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(file), "").unwrap();
        }

        let layers = rules_layers_from(workspace.path(), &[canonical_rules.clone(), legacy_rules.clone()]);
        let names: Vec<_> = layers
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["project.rules", "canonical.rules", "legacy.rules"]);

        // An override can make the canonical root coincide with the legacy
        // one. Two files per root produce a non-adjacent duplicate sequence
        // (a, b, a, b), which `Vec::dedup` would leave untouched.
        std::fs::write(canonical_rules.join("second.rules"), "").unwrap();
        let deduped = rules_layers_from(workspace.path(), &[canonical_rules.clone(), canonical_rules]);
        let deduped_names: Vec<_> = deduped
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(deduped_names, vec!["project.rules", "canonical.rules", "second.rules"]);
    }

    #[tokio::test]
    async fn load_policy_layers_higher_precedence_layer_outranks_broader_rule() {
        let dir = tempdir().unwrap();
        let manager = ExecPolicyManager::with_defaults(dir.path().to_path_buf());
        let project = dir.path().join("project.rules");
        let canonical = dir.path().join("canonical.rules");
        let legacy = dir.path().join("legacy.rules");
        std::fs::write(&project, "forbidden: git push\n").unwrap();
        std::fs::write(&canonical, "prompt: git fetch\n").unwrap();
        std::fs::write(&legacy, "allow: git\n").unwrap();

        // Documented precedence: project > canonical > legacy.
        let loaded = manager.load_policy_layers(&[project, canonical, legacy]).await.unwrap();
        assert_eq!(loaded, 3);

        // A lower-precedence broad `allow: git` must not shadow the project
        // rule that forbids `git push`.
        assert_eq!(manager.policy.read().await.check(&["git".into(), "push".into()]).decision(), Decision::Forbidden);
        // A canonical prompt outranks the legacy broad allow for `git fetch`.
        assert_eq!(manager.policy.read().await.check(&["git".into(), "fetch".into()]).decision(), Decision::Prompt);
        // Patterns only in the lowest layer still apply.
        assert_eq!(manager.policy.read().await.check(&["git".into(), "status".into()]).decision(), Decision::Allow);
    }
}
