//! Sandboxing module for VT Code
//!
//! This module provides sandbox policies and execution environment transformations
//! inspired by the OpenAI Codex execution model and the AI sandbox field guide.
//! It enables safe command execution with configurable isolation levels.
//!
//! ## Architecture
//!
//! The sandboxing system implements the field guide's three-question model:
//! - **Boundary**: What is shared (kernel-enforced via Seatbelt/Landlock)
//! - **Policy**: What can code touch (SandboxPolicy enum)
//! - **Lifecycle**: What survives between runs (session-scoped approvals)
//!
//! Compartment topology (sandboxing-basics actor model): the broker
//! (`SandboxManager` + `vtcode sandbox-exec` launcher) owns every grant; each
//! sandboxed child is a leaf worker. Workers never forward capabilities to
//! each other — there is no `SCM_RIGHTS` passing between sandboxed processes,
//! only parent↔child pipes the broker created. File descriptors behave as
//! capabilities except for `ioctl`s, so terminal injection (`TIOCSTI`,
//! `TIOCSCTTY`) is denied in seccomp while general TTY ioctls stay available
//! for PTY sessions. Privileges only ever decrease (`PR_SET_NO_NEW_PRIVS` +
//! Landlock `restrict_self` + seccomp); namespaces are never used as the
//! sandbox mechanism.
//!
//! Key components:
//! - **SandboxPolicy**: Configurable isolation levels (ReadOnly, WorkspaceWrite, DangerFullAccess)
//! - **SandboxManager**: Transforms command specifications into sandboxed execution environments
//! - **SandboxPermissions**: Fine-grained permission control for individual operations
//! - **NetworkAllowlistEntry**: Domain-based network egress control
//! - **SensitivePath**: Credential location blocking
//! - **ResourceLimits**: Memory, PID, disk, and CPU limits
//!
//! ## Usage
//!
//! ```rust,ignore
//! use vtcode_core::sandboxing::{SandboxPolicy, SandboxManager, CommandSpec, ResourceLimits};
//!
//! let policy = SandboxPolicy::read_only();
//! let manager = SandboxManager::new();
//! let spec = CommandSpec {
//!     program: "cat".to_string(),
//!     args: vec!["file.txt".to_string()],
//!     ..Default::default()
//! };
//!
//! // Transform to sandboxed environment
//! let exec_env = manager.transform(spec, &policy, std::path::Path::new("/tmp"), None)?;
//! # Ok::<(), anyhow::Error>(())
//! ```

mod child_spawn;
mod debug;
mod exec_env;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_seccomp;
mod manager;
#[cfg(any(windows, test))]
mod mxc;
pub mod network_proxy;
mod permissions;
mod policy;

pub use child_spawn::{
    BARE_REPOSITORY_GUARD_ENV, FILTERED_ENV_VARS, PRESERVED_ENV_VARS, VTCODE_SANDBOX_ACTIVE,
    VTCODE_SANDBOX_NETWORK_DISABLED, VTCODE_SANDBOX_TYPE, VTCODE_SANDBOX_WRITABLE_ROOTS, build_sanitized_env,
    filter_sensitive_env, should_filter_env_var,
};
pub use debug::{DebugSubcommand, SandboxDebugResult, debug_sandbox, sandbox_capabilities_summary};
pub use exec_env::{CommandSpec, ExecEnv, ExecExpiration, LinuxSandboxLauncher, SandboxType};
#[cfg(target_os = "linux")]
pub use linux::{apply_sandbox_restrictions, landlock_supported};
pub use manager::{SandboxManager, SandboxTransformError};
#[cfg(windows)]
pub use mxc::{MXC_LAUNCH_FLAG, MxcLaunch, run_in_mxc};
pub use network_proxy::{
    DomainPolicy, DomainRule, DomainRuleAction, NetworkProxy, ProxyDecision, ProxyEndpoints,
    proxy_enforcement_available, start_proxy,
};
pub use permissions::{AdditionalPermissions, SandboxPermissions, ValidatedSandboxRequest};
pub use policy::{
    BLOCKED_SYSCALLS, DEFAULT_SENSITIVE_PATHS, NetworkAllowlistEntry, PROTECTED_WRITABLE_ROOT_DIR_NAMES,
    ResourceLimits, SandboxPolicy, SeccompProfile, SensitivePath, WritableRoot, default_sensitive_paths,
    workspace_env_sensitive_paths,
};
