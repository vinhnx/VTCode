//! Narrows the session's [`SandboxPolicy`] for one MCP stdio server.

use std::path::Path;

use anyhow::{Result, bail};

use crate::sandboxing::{ResourceLimits, SandboxPolicy, WritableRoot};

/// Derive the policy for a single MCP server from the session policy.
///
/// `limits` cap the parent's limits without relaxing tighter ones. Workspace
/// policies also grant the launch working directory, so the caller must use the
/// same working directory for the parent and the derived policy.
///
/// # Errors
///
/// Returns an error when an override could widen the parent or when the policy
/// cannot carry the requested limits.
pub fn derive_mcp_sandbox_policy(
    parent: &SandboxPolicy,
    writable_root: Option<&Path>,
    limits: Option<&ResourceLimits>,
) -> Result<SandboxPolicy> {
    let mut derived = parent.clone();
    if writable_root.is_none() && limits.is_none() {
        return Ok(derived);
    }
    match &mut derived {
        SandboxPolicy::ExternalSandbox { .. } => bail!("MCP overrides cannot be applied to an external sandbox"),
        SandboxPolicy::ReadOnly { .. } => {
            if limits.is_some() {
                bail!("read-only sandbox policy cannot carry MCP resource limits");
            }
        }
        SandboxPolicy::DangerFullAccess => {
            derived = SandboxPolicy::WorkspaceWrite {
                writable_roots: writable_root.into_iter().map(WritableRoot::new).collect(),
                network_access: false,
                network_allowlist: Vec::new(),
                sensitive_paths: None,
                sensitive_path_exceptions: Vec::new(),
                resource_limits: limits
                    .map_or_else(ResourceLimits::unlimited, |cap| intersect(&ResourceLimits::unlimited(), cap)),
                seccomp_profile: Default::default(),
                exclude_tmpdir_env_var: false,
                exclude_slash_tmp: false,
            };
        }
        SandboxPolicy::WorkspaceWrite { writable_roots, resource_limits, .. } => {
            if let Some(root) = writable_root
                && (writable_roots.is_empty() || writable_roots.iter().any(|parent_root| parent_root.root != root))
            {
                bail!("MCP writable root must match every parent writable root");
            }
            if let Some(cap) = limits {
                *resource_limits = intersect(resource_limits, cap);
            }
        }
    }
    Ok(derived)
}

/// The tighter of both limits. Zero means unlimited, except for the timeout,
/// where it selects the default.
fn intersect(parent: &ResourceLimits, cap: &ResourceLimits) -> ResourceLimits {
    let timeout = |limits: &ResourceLimits| match limits.timeout_secs {
        0 => 300,
        seconds => seconds,
    };
    fn tighter<T: Ord + Default + Copy>(a: T, b: T) -> T {
        if a == T::default() {
            b
        } else if b == T::default() {
            a
        } else {
            a.min(b)
        }
    }
    ResourceLimits {
        max_memory_mb: tighter(parent.max_memory_mb, cap.max_memory_mb),
        max_pids: tighter(parent.max_pids, cap.max_pids),
        max_disk_mb: tighter(parent.max_disk_mb, cap.max_disk_mb),
        cpu_time_secs: tighter(parent.cpu_time_secs, cap.cpu_time_secs),
        timeout_secs: timeout(parent).min(timeout(cap)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: ResourceLimits = ResourceLimits {
        max_memory_mb: 512,
        max_pids: 64,
        max_disk_mb: 1024,
        cpu_time_secs: 60,
        timeout_secs: 600,
    };

    fn workspace_parent(roots: &[&str], limits: ResourceLimits) -> SandboxPolicy {
        let mut policy = SandboxPolicy::workspace_write(roots.iter().map(Into::into).collect());
        if let SandboxPolicy::WorkspaceWrite { resource_limits, .. } = &mut policy {
            *resource_limits = limits;
        }
        policy
    }

    #[test]
    fn a_matching_root_keeps_the_parent_roots_and_others_are_rejected() {
        let derive = |roots: &[&str], root| {
            derive_mcp_sandbox_policy(&workspace_parent(roots, LIMITS), Some(Path::new(root)), None)
        };
        let Ok(SandboxPolicy::WorkspaceWrite { writable_roots, .. }) = derive(&["/workspace"], "/workspace") else {
            panic!("expected a workspace-write policy");
        };
        assert_eq!(writable_roots.len(), 1);
        for root in ["/other", "/workspace/../other", "/workspace/subdir"] {
            assert!(derive(&["/workspace"], root).is_err(), "{root}");
        }
        assert!(derive(&["/workspace", "/workspace/child"], "/workspace").is_err());
        assert!(derive(&[], "/workspace").is_err());
    }

    #[test]
    fn limits_never_relax_the_parent() {
        let parent = ResourceLimits {
            max_memory_mb: 128,
            max_pids: 0,
            max_disk_mb: 10,
            cpu_time_secs: 12,
            timeout_secs: 0,
        };
        let derived = derive_mcp_sandbox_policy(&workspace_parent(&["/w"], parent), None, Some(&LIMITS)).unwrap();
        assert_eq!(
            derived.resource_limits(),
            ResourceLimits {
                max_memory_mb: 128,
                max_pids: 64,
                max_disk_mb: 10,
                cpu_time_secs: 12,
                timeout_secs: 300,
            }
        );
    }

    #[test]
    fn full_access_is_downgraded_to_the_requested_root_without_network() {
        let derived =
            derive_mcp_sandbox_policy(&SandboxPolicy::DangerFullAccess, Some(Path::new("/tmp/mcp")), Some(&LIMITS))
                .unwrap();
        assert_eq!(derived.resource_limits().max_pids, 64);
        let SandboxPolicy::WorkspaceWrite { writable_roots, network_access, .. } = derived else {
            panic!("expected a workspace-write downgrade");
        };
        assert_eq!(writable_roots.len(), 1);
        assert!(!network_access);
    }

    #[test]
    fn unrepresentable_overrides_are_rejected() {
        assert!(derive_mcp_sandbox_policy(&SandboxPolicy::read_only(), None, Some(&LIMITS)).is_err());
        let external = SandboxPolicy::ExternalSandbox { description: "external".to_string() };
        assert!(derive_mcp_sandbox_policy(&external, None, Some(&LIMITS)).is_err());
        assert!(matches!(
            derive_mcp_sandbox_policy(&external, None, None),
            Ok(SandboxPolicy::ExternalSandbox { .. })
        ));
    }
}
