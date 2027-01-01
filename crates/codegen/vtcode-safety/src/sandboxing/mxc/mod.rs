//! Microsoft MXC sandbox for Windows (<https://github.com/microsoft/mxc>).
//!
//! Used only when `sandbox.windows_backend = "mxc"`. It is a separate opt-in
//! because official MXC builds send telemetry that cannot be turned off.
//!
//! The main binary doubles as the launcher, as on Linux: [`super::SandboxManager`]
//! resolves an [`MxcLaunch`] from the policy and wraps commands as
//! `vtcode sandbox-exec --mxc-launch <json> -- <command>`. The launcher
//! ([`run_in_mxc`]) hands the request to `wxc-exec.exe`, passes the standard
//! streams and the exit code through, and keeps [`MxcLaunch::held_folders`]
//! open while the command runs.
//!
//! MXC applies the rule nearest to a path, in any order, so the drives are
//! readable, the writable roots override them, and protected or hidden paths
//! override the roots.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vtcode_commons::paths::canonicalize;

use super::manager::SandboxTransformError;
use super::policy::{SandboxPolicy, SensitivePath};

#[cfg(windows)]
mod launcher;
#[cfg(windows)]
pub(super) use launcher::resolve;
#[cfg(windows)]
pub use launcher::run_in_mxc;

/// Launcher flag that carries the serialized [`MxcLaunch`].
#[cfg(windows)]
pub const MXC_LAUNCH_FLAG: &str = "--mxc-launch";

const SCHEMA_VERSION: &str = "1.0.0";
const BIN_DIR_ENV: &str = "MXC_BIN_DIR";
const EXECUTABLE_NAME: &str = "wxc-exec.exe";
const EXECUTABLE_ARCH: &str = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
/// The only tier that enforces read-only and hidden paths; others may ignore them.
const REQUIRED_TIER: &str = "base-container";

/// Everything the launcher needs besides the command and its environment.
///
/// VT Code resolves it, so the command's environment cannot influence it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MxcLaunch {
    executable: PathBuf,
    writable: Vec<PathBuf>,
    read_only: Vec<PathBuf>,
    denied: Vec<PathBuf>,
    /// Folders in a writable root that hold a protected or hidden path. That
    /// includes each root, because of its protected `.git` and similar folders.
    /// Rules follow the path name, so a command must not rename these or put a
    /// link in their place.
    held_folders: Vec<PathBuf>,
    network_access: bool,
}

impl MxcLaunch {
    fn new(executable: PathBuf, policy: &SandboxPolicy, cwd: &Path) -> Result<Self, SandboxTransformError> {
        if policy.has_network_allowlist() {
            return Err(SandboxTransformError::InvalidPolicy(
                "the MXC sandbox cannot enforce hostname network allowlists; refusing to run with unrestricted network"
                    .to_string(),
            ));
        }

        let mut writable = writable_roots(policy, cwd);
        let blocked = policy.sensitive_paths_for_execution(cwd);
        let denied = rule_paths(blocked.iter().filter(|path| path.block_read), cwd, &writable)?;
        let mut read_only = rule_paths(blocked.iter().filter(|path| !path.block_read), cwd, &writable)?;
        read_only.retain(|path| !is_within(path, &denied));
        writable.retain(|root| !is_within(root, &denied) && !is_within(root, &read_only));

        if canonicalize(cwd).is_ok_and(|cwd| is_within(&cwd, &denied)) {
            return Err(SandboxTransformError::InvalidPolicy(format!(
                "the working directory {} is inside a path that the sandbox hides",
                cwd.display()
            )));
        }

        let mut held_folders = Vec::new();
        for path in denied.iter().chain(&read_only).filter(|path| is_within(path, &writable)) {
            if let Some(folder) = path.parent() {
                push_unique(&mut held_folders, folder.to_path_buf());
            }
        }

        Ok(Self {
            executable,
            writable,
            read_only,
            denied,
            held_folders,
            network_access: policy.has_full_network_access(),
        })
    }

    /// The MXC request that runs `command_line` with exactly `env`.
    fn request(&self, command_line: &str, cwd: &Path, env: &[String]) -> Value {
        let drives = ('A'..='Z').map(|letter| PathBuf::from(format!("{letter}:\\")));
        let readable: Vec<PathBuf> = drives
            .filter(|drive| !self.denied.contains(drive))
            .chain(self.read_only.iter().cloned())
            .collect();
        let network = if self.network_access { "allow" } else { "deny" };
        json!({
            "version": SCHEMA_VERSION,
            "containment": "processcontainer",
            "process": { "commandLine": command_line, "cwd": cwd, "env": env },
            "filesystem": {
                "readwritePaths": self.writable,
                "readonlyPaths": readable,
                "deniedPaths": self.denied,
            },
            "network": {
                "egress": { "default": network },
                "ingress": { "default": network, "hostLoopback": network },
            },
            // PowerShell and Python do not start with the UI subsystem disabled.
            "ui": { "disable": false, "clipboard": "none", "injection": false },
        })
    }
}

fn is_within(path: &Path, parents: &[PathBuf]) -> bool {
    parents.iter().any(|parent| path.starts_with(parent))
}

fn push_unique(paths: &mut Vec<PathBuf>, path: PathBuf) {
    if !paths.contains(&path) {
        paths.push(path);
    }
}

/// The policy's writable roots that exist, in canonical form.
fn writable_roots(policy: &SandboxPolicy, cwd: &Path) -> Vec<PathBuf> {
    policy
        .get_writable_roots_with_cwd(cwd)
        .iter()
        .filter_map(|root| canonicalize(&root.root).ok())
        .collect()
}

/// Whether `path` goes through a link that lies in one of `folders`, which are
/// canonical. With Developer Mode on, commands can create symbolic links there.
fn goes_through_link_in(path: &Path, folders: &[PathBuf]) -> bool {
    // Links can form a loop.
    const MAX_LINKS: usize = 40;

    let Ok(mut path) = std::path::absolute(path) else {
        return true;
    };
    for _ in 0..MAX_LINKS {
        let ancestors: Vec<&Path> = path.ancestors().collect();
        let link = ancestors
            .into_iter()
            .rev()
            .find_map(|entry| Some((entry, std::fs::read_link(entry).ok()?)));
        let Some((entry, target)) = link else {
            return false;
        };
        let Some(folder) = entry.parent().and_then(|folder| canonicalize(folder).ok()) else {
            return true;
        };
        if is_within(&folder, folders) {
            return true;
        }
        let rest = path.strip_prefix(entry).unwrap_or(Path::new(""));
        path = folder.join(target).join(rest);
    }
    true
}

fn rule_paths<'a>(
    paths: impl Iterator<Item = &'a SensitivePath>,
    cwd: &Path,
    writable: &[PathBuf],
) -> Result<Vec<PathBuf>, SandboxTransformError> {
    let mut rules = Vec::new();
    for path in paths {
        let path = cwd.join(path.expand_path());
        let invalid = |reason: String| {
            SandboxTransformError::InvalidPolicy(format!("the MXC sandbox cannot protect {}: {reason}", path.display()))
        };
        // A rule covers the target of a link, not the link itself. As each root
        // has protected folders, this also refuses a root behind such a link,
        // which an earlier command could have made to write to its target.
        if goes_through_link_in(&path, writable) {
            return Err(invalid("it goes through a link in a writable folder".to_string()));
        }
        if let Some(rule) = rule_path(&path).map_err(|error| invalid(error.to_string()))? {
            push_unique(&mut rules, rule);
        }
    }
    Ok(rules)
}

/// The canonical path to put in a rule, or `None` when its drive is missing.
///
/// MXC rejects a rule whose parent folder is missing, so the rule then covers
/// the first missing folder, which also stops a command creating it.
fn rule_path(path: &Path) -> io::Result<Option<PathBuf>> {
    let mut path = path;
    while let Some(parent) = path.parent()
        && !parent.exists()
    {
        path = parent;
    }
    match canonicalize(path) {
        Ok(path) => Ok(Some(path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => Ok(Some(canonicalize(parent)?.join(name))),
            _ => Ok(None),
        },
        Err(error) => Err(error),
    }
}

/// Find `wxc-exec.exe` in `MXC_BIN_DIR`, laid out as in the MXC release.
///
/// `PATH` is not searched, because it often has folders that commands can write
/// to, such as `node_modules\.bin`.
fn find_executable(bin_dir: Option<&OsStr>, exposed: &[PathBuf]) -> Result<PathBuf, SandboxTransformError> {
    let executable = bin_dir
        .map(|folder| Path::new(folder).join(EXECUTABLE_ARCH).join(EXECUTABLE_NAME))
        .filter(|executable| executable.is_absolute() && executable.is_file())
        .ok_or_else(|| {
            SandboxTransformError::CreationFailed(format!(
                "MXC was not found. Install it from https://github.com/microsoft/mxc/releases, then set {BIN_DIR_ENV} \
                 to the full path of the folder that holds {EXECUTABLE_ARCH}\\{EXECUTABLE_NAME}"
            ))
        })?;
    unexposed_program(&executable, exposed)
}

/// The canonical path of a program that runs outside the sandbox. Refused when
/// a command could have replaced it, because it is in or behind an `exposed` folder.
fn unexposed_program(program: &Path, exposed: &[PathBuf]) -> Result<PathBuf, SandboxTransformError> {
    canonicalize(program)
        .ok()
        .filter(|resolved| !is_within(resolved, exposed) && !goes_through_link_in(program, exposed))
        .ok_or_else(|| {
            SandboxTransformError::InvalidPolicy(format!(
                "{} is in a folder that sandboxed commands can write to, so it is not safe to start. Move it to \
                 another folder",
                program.display()
            ))
        })
}

/// Check the output of `wxc-exec.exe --probe`.
fn require_supported_tier(probe_output: &[u8]) -> Result<(), SandboxTransformError> {
    let probe: Value = serde_json::from_slice(probe_output)
        .map_err(|error| SandboxTransformError::CreationFailed(format!("the MXC probe failed: {error}")))?;
    if probe.get("tier").and_then(Value::as_str) == Some(REQUIRED_TIER) {
        return Ok(());
    }
    Err(SandboxTransformError::CreationFailed(
        "this version of Windows cannot enforce the MXC sandbox. Install the latest Windows 11 updates: build \
         26100.9278 (24H2), 26200.9278 (25H2), 26300.9550 (26H2) or 28000.2804 (26H1), or later"
            .to_string(),
    ))
}

#[cfg(test)]
mod tests;
