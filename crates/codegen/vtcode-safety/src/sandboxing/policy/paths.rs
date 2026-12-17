//! Sensitive-path protection data: defaults, environment-specific paths,
//! and writable-root protections.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::WritableRoot;
use vtcode_commons::VtCodePaths;

/// Default sensitive paths that should be blocked from sandboxed processes.
///
/// Following the field guide's warning about "policy leakage":
/// "If your sandbox can read ~/.ssh or mount host volumes, it can leak credentials."
pub const DEFAULT_SENSITIVE_PATHS: &[&str] = &[
    // SSH keys and configuration
    "~/.ssh",
    // AWS credentials
    "~/.aws",
    // Google Cloud credentials
    "~/.config/gcloud",
    // Azure credentials
    "~/.azure",
    // Kubernetes config (contains cluster credentials)
    "~/.kube",
    // Docker config (may contain registry auth)
    "~/.docker",
    // NPM tokens
    "~/.npmrc",
    // PyPI tokens
    "~/.pypirc",
    // GitHub CLI tokens
    "~/.config/gh",
    // Generic secrets directory
    "~/.secrets",
    // Gnupg keys
    "~/.gnupg",
    // 1Password CLI
    "~/.config/op",
    // Vault tokens
    "~/.vault-token",
    // Terraform credentials
    "~/.terraform.d/credentials.tfrc.json",
    // Cargo registry tokens
    "~/.cargo/credentials.toml",
    // Git credentials
    "~/.git-credentials",
    // Netrc (may contain passwords)
    "~/.netrc",
];

#[cfg(windows)]
pub(super) const USERPROFILE_READ_ROOT_EXCLUSIONS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".config",
    ".npm",
    ".pki",
    ".terraform.d",
];

/// Sensitive path entry for blocking access to credential locations.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SensitivePath {
    /// Path pattern (supports ~ for home directory)
    pub(super) path: String,
    /// Whether to block read access (true by default)
    #[serde(default = "default_true")]
    pub(crate) block_read: bool,
    /// Whether to block write access (true by default)
    #[serde(default = "default_true")]
    pub(crate) block_write: bool,
}

fn default_true() -> bool {
    true
}

impl SensitivePath {
    /// Create a new sensitive path entry that blocks both read and write.
    #[must_use]
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            block_read: true,
            block_write: true,
        }
    }

    /// Create a sensitive path entry that only blocks write access.
    #[must_use]
    fn write_only(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            block_read: false,
            block_write: true,
        }
    }

    /// Expand ~ to the user's home directory.
    pub fn expand_path(&self) -> PathBuf {
        if self.path.starts_with("~/")
            && let Some(home) = dirs::home_dir()
        {
            return home.join(self.path.get(2..).unwrap_or_default());
        } else if self.path == "~"
            && let Some(home) = dirs::home_dir()
        {
            return home;
        }
        PathBuf::from(&self.path)
    }

    /// Check if a given path matches this sensitive path pattern.
    pub(crate) fn matches(&self, path: &Path) -> bool {
        let expanded = self.expand_path();
        #[cfg(windows)]
        {
            let path_norm = normalize_windows_path(path);
            let expanded_norm = normalize_windows_path(&expanded);
            let mut expanded_prefix = expanded_norm.clone();
            if !expanded_prefix.ends_with('/') {
                expanded_prefix.push('/');
            }
            path_norm == expanded_norm || path_norm.starts_with(&expanded_prefix)
        }
        #[cfg(not(windows))]
        path_starts_with_case_insensitive(path, &expanded)
    }
}

#[cfg(not(windows))]
pub(crate) fn path_starts_with_case_insensitive(path: &Path, prefix: &Path) -> bool {
    let mut path_components = path.components();
    prefix.components().all(|prefix_component| {
        path_components.next().is_some_and(|path_component| {
            path_component
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(prefix_component.as_os_str().to_string_lossy().as_ref())
        })
    })
}

#[cfg(windows)]
fn normalize_windows_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_ascii_lowercase()
}

/// Get the default sensitive paths as SensitivePath entries.
pub fn default_sensitive_paths() -> Vec<SensitivePath> {
    match vtcode_sensitive_paths(&[]) {
        Ok(paths) => paths,
        Err(error) => {
            tracing::warn!(%error, "VT Code path resolution failed; blocking absolute paths fail-closed");
            let mut paths: Vec<SensitivePath> =
                DEFAULT_SENSITIVE_PATHS.iter().map(|p| SensitivePath::new(*p)).collect();
            paths.push(SensitivePath::new("/"));
            paths
        }
    }
}

pub(super) fn vtcode_sensitive_paths(environment: &[(&str, &str)]) -> anyhow::Result<Vec<SensitivePath>> {
    let resolved = if environment.is_empty() {
        VtCodePaths::resolve()?
    } else {
        VtCodePaths::from_environment(environment)?
    };
    let mut paths: Vec<SensitivePath> = DEFAULT_SENSITIVE_PATHS.iter().map(|p| SensitivePath::new(*p)).collect();
    let resolved_roots = [
        resolved.config_dir().to_path_buf(),
        resolved.auth_dir(),
        resolved.data_dir().to_path_buf(),
        resolved.state_dir().to_path_buf(),
        resolved.cache_dir().to_path_buf(),
        resolved.runtime_dir().to_path_buf(),
        resolved.executable_dir().to_path_buf(),
        resolved.legacy_dir().to_path_buf(),
    ];
    for root in resolved_roots {
        let path = root.display().to_string();
        if !paths.iter().any(|existing| existing.path == path) {
            paths.push(SensitivePath::new(path));
        }
    }

    #[cfg(windows)]
    {
        for entry in USERPROFILE_READ_ROOT_EXCLUSIONS {
            let path = format!("~/{}", entry);
            if !paths.iter().any(|existing| existing.path == path) {
                paths.push(SensitivePath::new(path));
            }
        }
        Ok(paths)
    }

    #[cfg(not(windows))]
    Ok(paths)
}

/// Workspace-local directories that tools outside the sandbox execute or read
/// as configuration. Every writable root keeps these read-only: `.git` hooks,
/// agent configuration (`.codex`, `.vtcode`, `.agents`, `.claude`, `.cursor`,
/// `.gemini`, `.windsurf`, `.opencode`, `.devin`) and editor settings
/// (`.vscode`, `.idea`). Hooks, plugins, and workflows in these directories —
/// and an editor's format-on-save formatter — run with the user's privileges
/// *outside* the sandbox, so a sandboxed write there is still a host escape.
///
/// This list is the single source of truth: the tool-level protection in
/// `vtcode_core::permissions` matches the same names, with no subtree
/// exceptions, so agent definitions and skills (`.vtcode/agents`,
/// `.agents/skills`, ...) need confirmation in both layers.
pub const PROTECTED_WRITABLE_ROOT_DIR_NAMES: &[&str] = &[
    ".git",
    ".vtcode",
    ".codex",
    ".agents",
    ".claude",
    ".cursor",
    ".gemini",
    ".windsurf",
    ".opencode",
    ".devin",
    ".vscode",
    ".idea",
];

/// Workspace env files that ship with placeholder values; never sensitive.
const WORKSPACE_ENV_EXEMPT_NAMES: &[&str] = &[".env.example", ".env.sample", ".env.template"];

/// Existing top-level `.env*` files in each root (minus the placeholder templates above)
/// as sensitive paths, so sandboxed descendants — a test runner's
/// dependencies included — cannot read the workspace's own secrets even
/// though the root itself is readable. Existence-based: roots are scanned
/// (non-recursively) at profile-build time, so any `.env.<suffix>` at a root
/// or the working directory is covered without a deny list of suffixes.
pub fn workspace_env_sensitive_paths(roots: &[PathBuf]) -> Vec<SensitivePath> {
    let mut paths = Vec::new();
    let mut scanned: Vec<PathBuf> = Vec::new();
    for root in roots {
        // Callers pass writable roots plus cwd, which usually coincide;
        // scanning the same directory twice per execution wastes syscalls.
        if scanned.contains(root) {
            continue;
        }
        scanned.push(root.clone());
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            // Case-insensitive: `.ENV` is the same file on the default
            // macOS/Windows filesystems, and SensitivePath matching is too.
            let lowered = name.to_ascii_lowercase();
            let is_env_file = lowered == ".env" || lowered.starts_with(".env.");
            let is_exempt = WORKSPACE_ENV_EXEMPT_NAMES.contains(&lowered.as_str());
            if !is_env_file || is_exempt || !entry.path().is_file() {
                continue;
            }
            let path = entry.path().display().to_string();
            if !paths.iter().any(|existing: &SensitivePath| existing.path == path) {
                paths.push(SensitivePath::new(path));
            }
        }
    }
    paths
}

pub(super) fn protected_writable_root_sensitive_paths(writable_roots: &[WritableRoot]) -> Vec<SensitivePath> {
    let mut paths = Vec::new();

    for root in writable_roots {
        for dir_name in PROTECTED_WRITABLE_ROOT_DIR_NAMES {
            let protected_path = root.root.join(dir_name).display().to_string();
            if !paths.iter().any(|existing: &SensitivePath| {
                existing.path == protected_path && !existing.block_read && existing.block_write
            }) {
                paths.push(SensitivePath::write_only(protected_path));
            }
        }
    }

    paths
}
