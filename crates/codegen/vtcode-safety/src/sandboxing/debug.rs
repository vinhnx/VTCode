//! Debug utilities for testing sandbox configurations.
//!
//! Following the Codex pattern: "codex debug seatbelt and codex debug landlock
//! let you test arbitrary commands through the sandbox."

use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, Result};
use tokio::process::Command;

use super::{CommandSpec, LinuxSandboxLauncher, SandboxManager, SandboxPolicy, SandboxType, build_sanitized_env};

/// Result of a sandbox debug test.
#[derive(Debug)]
pub struct SandboxDebugResult {
    /// Whether the command succeeded.
    success: bool,
    /// Standard output from the wrapped command.
    stdout: String,
    /// Standard error.
    stderr: String,
    /// Whether the sandbox was actually applied.
    sandbox_active: bool,
}

impl SandboxDebugResult {
    /// Whether the wrapped command exited successfully.
    #[must_use]
    pub fn success(&self) -> bool {
        self.success
    }

    /// Whether the sandbox restrictions were actually applied.
    ///
    /// Callers must check this before treating `success` as evidence that the
    /// sandbox allowed an operation: an unavailable sandbox runs no command.
    #[must_use]
    pub fn sandbox_active(&self) -> bool {
        self.sandbox_active
    }

    /// Captured standard output from the wrapped command.
    #[must_use]
    pub fn stdout(&self) -> &str {
        &self.stdout
    }

    /// Captured standard error from the wrapped command (or availability error).
    #[must_use]
    pub fn stderr(&self) -> &str {
        &self.stderr
    }

    /// Create a result indicating sandbox is not available.
    fn unavailable(sandbox_type: SandboxType) -> Self {
        Self {
            success: false,
            stdout: String::new(),
            stderr: format!(
                "Sandbox type {sandbox_type:?} is not available on this platform.{}",
                sandbox_type.unavailable_hint()
            ),
            sandbox_active: false,
        }
    }
}

/// Debug sandbox configuration by running a test command.
///
/// This allows testing sandbox restrictions without affecting production execution.
///
/// # Errors
///
/// Returns an error, without running the command, when `policy` applies no sandbox.
#[expect(
    unused_results,
    reason = "Command builder methods configure the owned process command and return a fluent mutable reference."
)]
pub async fn debug_sandbox(
    sandbox_type: SandboxType,
    policy: &SandboxPolicy,
    command: &[String],
    cwd: &Path,
    linux_launcher: Option<&LinuxSandboxLauncher>,
    proxy: Option<&super::network_proxy::ProxyEndpoints>,
) -> Result<SandboxDebugResult> {
    if !sandbox_type.is_available() {
        return Ok(SandboxDebugResult::unavailable(sandbox_type));
    }

    if command.is_empty() {
        anyhow::bail!("Command cannot be empty");
    }

    let program = command.first().context("Command cannot be empty")?;
    let args = command.get(1..).unwrap_or_default().to_vec();
    let mut spec = CommandSpec::new(program).with_args(args).with_cwd(cwd);
    if sandbox_type == SandboxType::WindowsMxc {
        // Windows programs need more than the empty environment used elsewhere.
        let env = std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .collect();
        spec = spec.with_env(build_sanitized_env(&env, false, false, "", &[]));
    }

    let manager = SandboxManager::new().with_windows_mxc(sandbox_type == SandboxType::WindowsMxc);
    let exec_env = manager
        .transform_with_proxy(spec, policy, cwd, linux_launcher, proxy)
        .context("Failed to transform command for sandbox")?;
    if !exec_env.sandbox_active {
        anyhow::bail!("The command was not run: the '{}' policy applies no sandbox", policy.description());
    }

    let mut cmd = Command::from(exec_env.to_command());
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let output = cmd.output().await.context("Failed to execute sandboxed command")?;

    Ok(SandboxDebugResult {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        sandbox_active: exec_env.sandbox_active,
    })
}

/// Get a human-readable summary of sandbox capabilities for the current platform.
pub fn sandbox_capabilities_summary() -> String {
    let mut summary = String::new();

    summary.push_str("VT Code Sandbox Capabilities\n");
    summary.push_str("=============================\n\n");

    summary.push_str(&format!("Platform default: {:?}\n\n", SandboxType::platform_default()));

    summary.push_str("Available sandbox types:\n");
    for sandbox_type in [
        SandboxType::MacosSeatbelt,
        SandboxType::LinuxLandlock,
        SandboxType::WindowsRestrictedToken,
    ] {
        let available = if sandbox_type.is_available() { "✓" } else { "✗" };
        summary.push_str(&format!("  {available} {sandbox_type:?}\n"));
    }
    if cfg!(windows) {
        summary.push_str("  - WindowsMxc: opt-in, see \"Windows sandbox (MXC)\" in docs/guides/security.md\n");
    }

    summary.push_str("\nSandbox policies:\n");
    summary.push_str("  - ReadOnly: Read files, no writes except /dev/null, optional network policy\n");
    summary.push_str("  - WorkspaceWrite: Read all, write to workspace, optional network allowlist\n");
    summary.push_str("  - DangerFullAccess: No restrictions (use with caution)\n");

    summary.push_str("\nSecurity features:\n");
    summary.push_str("  - Sensitive path blocking (~/.ssh, ~/.aws, etc.)\n");
    summary.push_str("  - read-only git/agent/editor config dirs (.git, .codex, .claude, .cursor, .vscode, …)\n");
    summary.push_str("  - Environment variable sanitization\n");
    summary.push_str("  - Seccomp syscall filtering (Linux)\n");
    summary.push_str("  - Resource limits (memory, PIDs, disk, CPU)\n");

    summary
}

/// Debug subcommand types for CLI integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugSubcommand {
    /// Test macOS Seatbelt sandbox.
    Seatbelt,
    /// Test Linux Landlock sandbox.
    Landlock,
    /// Show sandbox capabilities.
    Capabilities,
}

impl DebugSubcommand {
    /// Get the sandbox type for this debug subcommand.
    #[cfg(test)]
    fn sandbox_type(&self) -> SandboxType {
        match self {
            Self::Seatbelt => SandboxType::MacosSeatbelt,
            Self::Landlock => SandboxType::LinuxLandlock,
            Self::Capabilities => SandboxType::platform_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_capabilities_summary() {
        let summary = sandbox_capabilities_summary();
        assert!(summary.contains("VT Code Sandbox Capabilities"));
        assert!(summary.contains("Platform default"));
        assert!(summary.contains("ReadOnly"));
        assert!(summary.contains("WorkspaceWrite"));
    }

    #[test]
    fn test_debug_subcommand() {
        assert_eq!(DebugSubcommand::Seatbelt.sandbox_type(), SandboxType::MacosSeatbelt);
        assert_eq!(DebugSubcommand::Landlock.sandbox_type(), SandboxType::LinuxLandlock);
    }

    #[tokio::test]
    async fn a_policy_without_a_sandbox_does_not_run_the_command() {
        let folder = tempfile::tempdir().expect("folder");
        let command: &[&str] = if cfg!(windows) {
            &["cmd", "/d", "/c", "echo ran> ran.txt"]
        } else {
            &["/bin/sh", "-c", "echo ran > ran.txt"]
        };
        let command: Vec<String> = command.iter().map(ToString::to_string).collect();
        let policies = [
            SandboxPolicy::full_access(),
            SandboxPolicy::ExternalSandbox { description: "test".to_string() },
        ];
        let sandbox_types = [
            SandboxType::None,
            SandboxType::MacosSeatbelt,
            SandboxType::LinuxLandlock,
            SandboxType::WindowsMxc,
        ];
        for sandbox_type in sandbox_types.into_iter().filter(SandboxType::is_available) {
            for policy in &policies {
                let result = debug_sandbox(sandbox_type, policy, &command, folder.path(), None, None).await;
                assert!(!folder.path().join("ran.txt").exists(), "{sandbox_type:?} ran the command under {policy:?}");
                let error = result.expect_err("no sandbox").to_string();
                assert!(error.contains("not run"), "{error}");
            }
        }
    }

    #[tokio::test]
    async fn test_debug_sandbox_unavailable() {
        let result = SandboxDebugResult::unavailable(SandboxType::LinuxLandlock);
        assert!(!result.success);
        assert!(!result.sandbox_active);
        assert!(result.stderr.contains("not available"));
    }
}
