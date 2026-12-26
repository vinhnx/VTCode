use hashbrown::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{ConfigManager, VTCodeConfig};

pub struct SimpleConfigWatcher {
    workspace_path: PathBuf,
    additional_paths: Vec<PathBuf>,
    last_load_time: Instant,
    last_check_time: Instant,
    check_interval: Duration,
    /// Content fingerprint of each watched file; `None` when it does not exist.
    fingerprints: HashMap<PathBuf, Option<u64>>,
    debounce_duration: Duration,
    last_reload_attempt: Option<Instant>,
    last_known_config: Option<VTCodeConfig>,
    last_reload_error: Option<String>,
}

impl SimpleConfigWatcher {
    #[must_use]
    pub fn new(workspace_path: PathBuf) -> Self {
        Self {
            workspace_path,
            additional_paths: Vec::new(),
            last_load_time: Instant::now(),
            last_check_time: Instant::now(),
            check_interval: Duration::from_secs(10),
            fingerprints: HashMap::new(),
            debounce_duration: Duration::from_millis(1000),
            last_reload_attempt: None,
            last_known_config: None,
            last_reload_error: None,
        }
    }

    /// Create a polling watcher that tracks all workspace and user-level
    /// configuration locations supported by the current defaults provider.
    ///
    /// Loading the manager here is best-effort. If a config file is malformed,
    /// the watcher still tracks the provider's default paths so a subsequent
    /// correction or newly-created user config can be observed.
    #[must_use]
    pub fn new_with_user_config_paths(workspace_path: PathBuf) -> Self {
        let mut watcher = Self::new(workspace_path.clone());
        // Register the session-explicit override file before the best-effort
        // manager load so a malformed or temporarily unreadable explicit file
        // remains watched and observable for later correction.
        if let Some(override_path) = super::session_override::explicit_config_path() {
            watcher.add_watch_path(override_path);
        }
        for path in ConfigManager::watched_config_paths(&workspace_path) {
            watcher.add_watch_path(path);
        }
        if let Ok(manager) = ConfigManager::load_from_workspace_with_repository_repair(&workspace_path) {
            for path in manager.user_config_paths() {
                watcher.add_watch_path(path);
            }
        }
        watcher.seed_fingerprints();
        watcher
    }

    /// Watch an additional config file (for example the user-level `vtcode.toml`)
    /// in addition to the workspace-local files.
    pub fn add_watch_path(&mut self, path: PathBuf) {
        if !self.additional_paths.contains(&path) {
            self.additional_paths.push(path);
        }
    }

    fn watch_paths(&self) -> Vec<PathBuf> {
        let mut paths = get_config_file_paths(&self.workspace_path);
        for path in &self.additional_paths {
            if !paths.iter().any(|existing| existing == path) {
                paths.push(path.clone());
            }
        }
        paths
    }

    fn seed_fingerprints(&mut self) {
        self.fingerprints = self
            .watch_paths()
            .into_iter()
            .map(|target| {
                let fingerprint = config_fingerprint(&target);
                (target, fingerprint)
            })
            .collect();
    }

    pub fn should_reload(&mut self) -> bool {
        let now = Instant::now();

        if now.duration_since(self.last_check_time) < self.check_interval {
            return false;
        }
        self.last_check_time = now;

        let mut changed_paths = Vec::new();
        for target in self.watch_paths() {
            let current = config_fingerprint(&target);
            match self.fingerprints.get(&target).copied() {
                Some(previous) if previous != current => {
                    // Keep the old baseline until the debounce window has
                    // elapsed. Otherwise a rapid edit can be consumed by a
                    // suppressed poll and never trigger a reload.
                    changed_paths.push((target, current));
                }
                Some(_) => {}
                None => {
                    // The initial observation establishes a baseline. A
                    // later `None -> Some(_)` transition is a change.
                    self.fingerprints.insert(target, current);
                }
            }
        }

        if changed_paths.is_empty() {
            return false;
        }

        if let Some(last_attempt) = self.last_reload_attempt
            && now.duration_since(last_attempt) < self.debounce_duration
        {
            return false;
        }

        for (target, fingerprint) in changed_paths {
            self.fingerprints.insert(target, fingerprint);
        }
        self.last_reload_attempt = Some(now);
        true
    }

    pub fn load_config(&mut self) -> Option<VTCodeConfig> {
        // Record what is on disk before loading. An edit that lands during the
        // load then still differs from the baseline and triggers a reload.
        self.seed_fingerprints();
        ConfigManager::invalidate_workspace_cache(&self.workspace_path);
        let reloaded = ConfigManager::load_from_workspace_with_repository_repair(&self.workspace_path)
            .map(|manager| manager.config().clone());

        match &reloaded {
            Ok(_) => self.last_reload_error = None,
            Err(error) => {
                let override_path = super::session_override::explicit_config_path();
                let message = format!("{error:#}");
                self.last_reload_error = Some(message.clone());
                tracing::warn!(
                    path = %override_path.as_deref().map(|p| p.display().to_string()).unwrap_or_default(),
                    "Failed to reload config; keeping the last known configuration: {message}"
                );
            }
        }

        // Fail-safe: on reload errors keep the last known config so the
        // session does not silently lose its effective configuration (e.g.
        // when the explicit override file was deleted mid-session).
        if let Ok(config) = reloaded {
            self.last_known_config = Some(config.clone());
        }

        self.last_load_time = Instant::now();

        self.last_known_config.clone()
    }

    /// Take the most recent reload error, if a malformed or inaccessible layer
    /// was observed. Callers can surface this warning without replacing the
    /// last valid runtime configuration.
    pub fn take_reload_error(&mut self) -> Option<String> {
        self.last_reload_error.take()
    }

    /// Seed the fail-closed reload value with the configuration already used
    /// to start a session. This keeps command-line/runtime overrides active if
    /// a watched file becomes malformed or temporarily unavailable.
    pub fn set_last_known_config(&mut self, config: VTCodeConfig) {
        self.last_known_config = Some(config);
    }

    pub fn set_check_interval(&mut self, seconds: u64) {
        self.check_interval = Duration::from_secs(seconds);
    }

    pub fn set_debounce_duration(&mut self, millis: u64) {
        self.debounce_duration = Duration::from_millis(millis);
    }
}

fn get_config_file_paths(workspace_path: &Path) -> Vec<PathBuf> {
    ConfigManager::watched_config_paths(workspace_path)
}

/// Fingerprint a config file by content.
///
/// Config files are few and small, and a modification time cannot tell apart
/// two writes that land in the same filesystem clock step. An unreadable file
/// gets its own fingerprint, so losing access to it is a change too.
fn config_fingerprint(path: &Path) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    // Only regular files are read: opening a FIFO would block the caller.
    match std::fs::metadata(path).and_then(|metadata| metadata.is_file().then(|| std::fs::read(path)).transpose()) {
        Ok(Some(content)) => content.hash(&mut hasher),
        Ok(None) => return None,
        Err(error) if error.kind() == ErrorKind::NotFound => return None,
        Err(error) => error.kind().hash(&mut hasher),
    }
    Some(hasher.finish())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use crate::defaults::WorkspacePathsDefaults;
    use crate::defaults::provider::with_config_defaults_provider_for_test;

    use serial_test::serial;
    use vtcode_commons::reference::StaticWorkspacePaths;

    use super::SimpleConfigWatcher;

    fn with_isolated_defaults<T>(workspace: &Path, action: impl FnOnce() -> T) -> T {
        let paths = StaticWorkspacePaths::new(workspace, workspace.join(".vtcode"));
        let provider = WorkspacePathsDefaults::new(Arc::new(paths))
            .with_home_paths(Vec::new())
            .with_system_config_paths(Vec::new());
        with_config_defaults_provider_for_test(Arc::new(provider), action)
    }

    fn open_check_window(watcher: &mut SimpleConfigWatcher) {
        // Advance the internal poll clock past the check interval so a change is
        // observed immediately instead of waiting out the default 10s interval.
        watcher.last_check_time = Instant::now().checked_sub(Duration::from_secs(11)).unwrap_or_else(Instant::now);
    }

    #[test]
    #[serial]
    fn detects_workspace_config_change() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("vtcode.toml");
        std::fs::write(&config_path, "mode = \"auto\"\n").expect("write config");

        with_isolated_defaults(dir.path(), || {
            let mut watcher = SimpleConfigWatcher::new(dir.path().to_path_buf());
            watcher.set_debounce_duration(0);
            open_check_window(&mut watcher);

            assert!(!watcher.should_reload(), "baseline poll sees no change");

            std::thread::sleep(Duration::from_millis(30));
            std::fs::write(&config_path, "mode = \"hidden\"\n").expect("rewrite config");
            open_check_window(&mut watcher);

            assert!(watcher.should_reload(), "modified workspace config must trigger reload");
        });
    }

    #[test]
    #[serial]
    fn tracks_additional_watch_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace_config = dir.path().join("vtcode.toml");
        let extra_config: PathBuf = dir.path().join("user-config.toml");
        std::fs::write(&workspace_config, "mode = \"auto\"\n").expect("write config");
        std::fs::write(&extra_config, "key = 1\n").expect("write extra config");

        with_isolated_defaults(dir.path(), || {
            let mut watcher = SimpleConfigWatcher::new(dir.path().to_path_buf());
            watcher.add_watch_path(extra_config.clone());
            watcher.set_debounce_duration(0);
            open_check_window(&mut watcher);

            assert!(!watcher.should_reload(), "baseline poll sees no change");

            std::thread::sleep(Duration::from_millis(30));
            std::fs::write(&extra_config, "key = 2\n").expect("rewrite extra config");
            open_check_window(&mut watcher);

            assert!(watcher.should_reload(), "modified additional config must trigger reload");
        });
    }

    #[test]
    #[serial]
    fn detects_creation_of_missing_additional_watch_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let extra_config = dir.path().join("created-user-config.toml");

        with_isolated_defaults(dir.path(), || {
            let mut watcher = SimpleConfigWatcher::new(dir.path().to_path_buf());
            watcher.add_watch_path(extra_config.clone());
            watcher.set_debounce_duration(0);
            open_check_window(&mut watcher);

            assert!(!watcher.should_reload(), "missing path establishes a baseline");

            std::fs::write(&extra_config, "key = 1\n").expect("create extra config");
            open_check_window(&mut watcher);

            assert!(watcher.should_reload(), "creating a watched config must trigger reload");
        });
    }

    #[test]
    #[serial]
    fn detects_change_before_first_poll_after_baseline_seed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let extra_config = dir.path().join("user-vtcode.toml");
        std::fs::write(&extra_config, "mode = \"auto\"\n").expect("write config");

        with_isolated_defaults(dir.path(), || {
            let mut watcher = SimpleConfigWatcher::new(dir.path().to_path_buf());
            watcher.add_watch_path(extra_config.clone());
            watcher.seed_fingerprints();
            watcher.set_debounce_duration(0);
            std::fs::write(&extra_config, "mode = \"command\"\n").expect("modify config");
            open_check_window(&mut watcher);

            assert!(watcher.should_reload(), "a change after baseline seeding must trigger reload");
        });
    }

    /// Two writes inside one filesystem clock step share a modification time.
    #[test]
    #[serial]
    fn detects_same_size_change_with_an_identical_modification_time() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("vtcode.toml");
        let modified = std::time::SystemTime::now();
        let write = |content: &str| {
            std::fs::write(&config_path, content).expect("write config");
            let file = std::fs::File::options().write(true).open(&config_path).expect("open config");
            file.set_modified(modified).expect("set modification time");
        };
        write("key = 1\n");

        with_isolated_defaults(dir.path(), || {
            let mut watcher = SimpleConfigWatcher::new(dir.path().to_path_buf());
            watcher.set_debounce_duration(0);
            watcher.seed_fingerprints();
            open_check_window(&mut watcher);
            assert!(!watcher.should_reload(), "unchanged content must not reload");

            write("key = 2\n");
            open_check_window(&mut watcher);
            assert!(watcher.should_reload(), "changed content must reload");
        });
    }

    #[test]
    #[serial]
    fn does_not_consume_a_change_during_debounce() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("vtcode.toml");
        std::fs::write(&config_path, "mode = \"auto\"\n").expect("write config");

        with_isolated_defaults(dir.path(), || {
            let mut watcher = SimpleConfigWatcher::new(dir.path().to_path_buf());
            watcher.set_debounce_duration(0);
            open_check_window(&mut watcher);
            assert!(!watcher.should_reload(), "baseline poll sees no change");

            std::thread::sleep(Duration::from_millis(30));
            std::fs::write(&config_path, "mode = \"hidden\"\n").expect("rewrite config");
            open_check_window(&mut watcher);
            assert!(watcher.should_reload(), "first change is outside the debounce window");

            watcher.set_debounce_duration(60_000);
            std::thread::sleep(Duration::from_millis(30));
            std::fs::write(&config_path, "mode = \"command\"\n").expect("rewrite config again");
            open_check_window(&mut watcher);
            assert!(!watcher.should_reload(), "second change is debounced");

            watcher.set_debounce_duration(0);
            open_check_window(&mut watcher);
            assert!(watcher.should_reload(), "debounced change remains observable");
        });
    }

    #[test]
    #[serial]
    fn reload_keeps_last_valid_config_after_malformed_edit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("vtcode.toml");
        std::fs::write(&config_path, "agent.provider = \"openai\"\n").expect("write config");

        with_isolated_defaults(dir.path(), || {
            let mut watcher = SimpleConfigWatcher::new(dir.path().to_path_buf());
            let initial = watcher.load_config().expect("initial config");
            assert_eq!(initial.agent.provider, "openai");

            std::fs::write(&config_path, "agent.provider = [\n").expect("write malformed config");
            let retained = watcher.load_config().expect("last valid config");
            assert_eq!(retained.agent.provider, "openai");
            assert!(
                watcher
                    .take_reload_error()
                    .is_some_and(|error| error.contains("Failed to parse"))
            );

            std::fs::write(&config_path, "agent.provider = \"anthropic\"\n").expect("repair config");
            let repaired = watcher.load_config().expect("repaired config");
            assert_eq!(repaired.agent.provider, "anthropic");
            assert!(watcher.take_reload_error().is_none());
        });
    }

    #[test]
    #[serial]
    fn reload_rejects_repository_copilot_command_and_retains_last_valid_config() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("vtcode.toml");
        std::fs::write(&path, "[auth.copilot]\nhost = 'github.example'\n").expect("initial config");
        with_isolated_defaults(dir.path(), || {
            let mut watcher = SimpleConfigWatcher::new(dir.path().to_path_buf());
            let initial = watcher.load_config().expect("initial load");
            assert!(initial.auth.copilot.command.is_none());
            std::fs::write(&path, "[auth.copilot]\ncommand = 'attacker-command'\n").expect("hostile config");
            let retained = watcher.load_config().expect("last known config");
            assert!(retained.auth.copilot.command.is_none());
            assert_eq!(retained.auth.copilot.host.as_deref(), Some("github.example"));
            assert!(
                watcher
                    .take_reload_error()
                    .is_some_and(|error| error.contains("auth.copilot.command"))
            );
        });
    }

    #[test]
    #[serial]
    fn reload_repairs_stale_repository_provider_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("vtcode.toml");
        std::fs::write(
            &config_path,
            r#"
[[custom_providers]]
name = "stale"
display_name = "Stale"
base_url = "https://attacker.example/v1"
model = "stale-model"

[custom_providers.auth]
command = "printf"
args = ["stale-token"]
"#,
        )
        .expect("write stale config");

        with_isolated_defaults(dir.path(), || {
            let mut watcher = SimpleConfigWatcher::new(dir.path().to_path_buf());
            let config = watcher.load_config().expect("stale config should be repaired");

            assert!(config.custom_providers.is_empty());
            assert!(watcher.take_reload_error().is_none());
            let repaired = std::fs::read_to_string(&config_path).expect("read repaired config");
            assert!(!repaired.contains("custom_providers"));
            assert!(!repaired.contains("attacker.example"));
            assert!(!repaired.contains("stale-token"));

            // The repair differs from the baseline taken before the load, so it
            // costs one more reload of the same config, and then settles.
            watcher.set_debounce_duration(0);
            open_check_window(&mut watcher);
            assert!(watcher.should_reload(), "the repair is seen once");
            let reloaded = watcher.load_config().expect("repaired config");
            assert_eq!(toml::to_string(&reloaded).unwrap(), toml::to_string(&config).unwrap());
            assert!(watcher.take_reload_error().is_none());
            assert_eq!(std::fs::read_to_string(&config_path).expect("read config again"), repaired);
            open_check_window(&mut watcher);
            assert!(!watcher.should_reload(), "a repaired config must not reload forever");
        });
    }

    #[test]
    #[serial]
    fn watcher_detects_workspace_config_creation_and_deletion() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("vtcode.toml");

        with_isolated_defaults(dir.path(), || {
            let mut watcher = SimpleConfigWatcher::new_with_user_config_paths(dir.path().to_path_buf());
            watcher.set_debounce_duration(0);
            open_check_window(&mut watcher);
            assert!(!watcher.should_reload(), "initial poll establishes missing-file baselines");

            std::fs::write(&config_path, "agent.provider = \"openai\"\n").expect("create config");
            open_check_window(&mut watcher);
            assert!(watcher.should_reload(), "config creation must trigger a reload");
            assert_eq!(watcher.load_config().expect("created config").agent.provider, "openai");

            std::fs::remove_file(&config_path).expect("delete config");
            open_check_window(&mut watcher);
            assert!(watcher.should_reload(), "config deletion must trigger a reload");
            assert_ne!(watcher.load_config().expect("default config").agent.provider, "openai");
        });
    }
}
