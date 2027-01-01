use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
#[cfg(all(test, target_os = "linux"))]
use std::sync::{LazyLock, Mutex};

use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use tokio::sync::Mutex as AsyncMutex;
use vtcode_config::{ResourceLimitsPreset, SandboxPolicy as RuntimeSandboxPolicy, SeccompProfilePreset};

use crate::sandboxing::{
    AdditionalPermissions, CommandSpec as SandboxCommandSpec, DomainPolicy, LinuxSandboxLauncher,
    NetworkAllowlistEntry, NetworkProxy, ProxyEndpoints, ResourceLimits, SandboxManager, SandboxPermissions,
    SandboxPolicy, SandboxTransformError, SeccompProfile, SensitivePath, WritableRoot, default_sensitive_paths,
    proxy_enforcement_available, start_proxy, workspace_env_sensitive_paths,
};
use crate::tools::tool_intent;

mod preflight;

use preflight::command_likely_writes_workspace;
pub(super) use preflight::enforce_sandbox_preflight_guards;

#[derive(Debug, Clone)]
pub(super) struct ShellExecutionPlan {
    pub(super) approval_reason: Option<String>,
    pub(super) sandbox_policy: Option<SandboxPolicy>,
}

fn push_unique_reason(reasons: &mut Vec<String>, reason: impl Into<String>) {
    let reason = reason.into();
    if !reasons.iter().any(|existing| existing == &reason) {
        reasons.push(reason);
    }
}

fn join_shell_approval_reasons(reasons: Vec<String>) -> Option<String> {
    if reasons.is_empty() {
        None
    } else {
        Some(reasons.join(" "))
    }
}

fn shell_permission_approval_reason(permissions: SandboxPermissions) -> Option<&'static str> {
    match permissions {
        SandboxPermissions::UseDefault => None,
        SandboxPermissions::RequireEscalated | SandboxPermissions::BypassSandbox => {
            Some("Command requested execution without sandbox restrictions.")
        }
        SandboxPermissions::WithAdditionalPermissions => {
            Some("Command requested additional sandboxed filesystem access.")
        }
    }
}

pub(super) fn shell_run_payload<'a>(
    tool_name: &str,
    tool_args: Option<&'a Value>,
) -> Option<&'a serde_json::Map<String, Value>> {
    let args_value = tool_args?;
    let args = args_value.as_object()?;
    tool_intent::is_command_run_tool_call(tool_name, args_value).then_some(args)
}

pub(super) fn shell_working_dir_value(payload: &serde_json::Map<String, Value>) -> Option<&str> {
    crate::tools::command_args::working_dir_text_from_payload(payload)
}

pub(super) fn build_shell_execution_plan(
    sandbox_config: &vtcode_config::SandboxConfig,
    workspace_root: &Path,
    working_directory: &Path,
    requested_command: &[String],
    shell_script: Option<&str>,
    sandbox_permissions: SandboxPermissions,
    additional_permissions: Option<&AdditionalPermissions>,
) -> Result<ShellExecutionPlan> {
    let mut approval_reasons = Vec::new();
    let requires_code_boundary_approval = crate::command_safety::command_requires_approval(requested_command);
    if crate::command_safety::recursive_rm_targets_require_approval_in_directory(
        requested_command,
        shell_script,
        working_directory,
    ) {
        push_unique_reason(&mut approval_reasons, "Recursive rm targets a mounted filesystem and requires approval.");
    }
    if crate::command_safety::command_might_be_dangerous(requested_command) {
        push_unique_reason(&mut approval_reasons, "Command appears dangerous and requires approval.");
    }
    if let Some(reason) = shell_permission_approval_reason(sandbox_permissions) {
        push_unique_reason(&mut approval_reasons, reason);
    }

    if sandbox_permissions.requires_escalated_permissions()
        || (!sandbox_config.enabled && !sandbox_config.is_full_access())
    {
        if requires_code_boundary_approval {
            push_unique_reason(
                &mut approval_reasons,
                "Inline interpreter code requires an enforceable sandbox or explicit approval.",
            );
        }
        return Ok(ShellExecutionPlan {
            approval_reason: join_shell_approval_reasons(approval_reasons),
            sandbox_policy: None,
        });
    }

    let mut policy = if sandbox_config.is_full_access() {
        SandboxPolicy::full_access()
    } else {
        sandbox_policy_from_runtime_config(sandbox_config, workspace_root)?
    };
    if matches!(policy, SandboxPolicy::ReadOnly { .. }) && command_likely_writes_workspace(requested_command) {
        push_unique_reason(
            &mut approval_reasons,
            "Command appears to modify workspace files and needs workspace-write sandbox access.",
        );
        policy = workspace_write_policy_from_runtime_config(sandbox_config, workspace_root);
    }

    if sandbox_permissions.uses_additional_permissions() {
        let Some(additional_permissions) = additional_permissions else {
            return Err(anyhow!(SandboxPermissions::MISSING_ADDITIONAL_PERMISSIONS_MESSAGE));
        };
        policy = sandbox_policy_with_additional_permissions(policy, additional_permissions);
    }

    let sandbox_policy = if matches!(policy, SandboxPolicy::DangerFullAccess) {
        if requires_code_boundary_approval {
            push_unique_reason(
                &mut approval_reasons,
                "Inline interpreter code requires an enforceable sandbox or explicit approval.",
            );
        }
        None
    } else {
        Some(policy)
    };

    Ok(ShellExecutionPlan {
        approval_reason: join_shell_approval_reasons(approval_reasons),
        sandbox_policy,
    })
}

pub fn sandbox_policy_from_runtime_config(
    sandbox_config: &vtcode_config::SandboxConfig,
    workspace_root: &Path,
) -> Result<SandboxPolicy> {
    match sandbox_config.default_policy {
        RuntimeSandboxPolicy::ReadOnly => Ok(read_only_policy_from_runtime_config(sandbox_config)),
        RuntimeSandboxPolicy::DangerFullAccess => Ok(SandboxPolicy::full_access()),
        RuntimeSandboxPolicy::External => Ok(SandboxPolicy::ExternalSandbox {
            description: format!("external sandbox requested ({:?})", sandbox_config.external.sandbox_type),
        }),
        RuntimeSandboxPolicy::WorkspaceWrite => {
            Ok(workspace_write_policy_from_runtime_config(sandbox_config, workspace_root))
        }
    }
}

fn read_only_policy_from_runtime_config(sandbox_config: &vtcode_config::SandboxConfig) -> SandboxPolicy {
    let (network_allow_all, network_allowlist) = runtime_network_policy(sandbox_config);

    if network_allow_all {
        SandboxPolicy::read_only_with_full_network()
    } else if network_allowlist.is_empty() {
        SandboxPolicy::read_only()
    } else {
        SandboxPolicy::read_only_with_network(network_allowlist)
    }
}

fn workspace_write_policy_from_runtime_config(
    sandbox_config: &vtcode_config::SandboxConfig,
    workspace_root: &Path,
) -> SandboxPolicy {
    let (network_allow_all, network_allowlist) = runtime_network_policy(sandbox_config);
    let network_enabled = network_allow_all || !network_allowlist.is_empty();
    let (sensitive_paths, sensitive_path_exceptions) =
        sensitive_paths_from_runtime_config(&sandbox_config.sensitive_paths, workspace_root);
    let resource_limits = resource_limits_from_runtime_config(&sandbox_config.resource_limits);
    let seccomp_profile = seccomp_profile_from_runtime_config(sandbox_config, network_enabled);

    let mut policy = SandboxPolicy::workspace_write_full(
        vec![workspace_root.to_path_buf()],
        network_allowlist,
        Some(sensitive_paths),
        sensitive_path_exceptions,
        resource_limits,
        seccomp_profile,
    );
    if network_allow_all && let SandboxPolicy::WorkspaceWrite { network_access, network_allowlist, .. } = &mut policy {
        *network_access = true;
        network_allowlist.clear();
    }
    policy
}

fn runtime_network_policy(sandbox_config: &vtcode_config::SandboxConfig) -> (bool, Vec<NetworkAllowlistEntry>) {
    use vtcode_config::NetworkPolicy;

    let network_blocked = sandbox_config.network.policy == NetworkPolicy::BlockAll;
    let network_allow_all = !network_blocked && sandbox_config.network.policy == NetworkPolicy::AllowAll;
    let network_allowlist = if network_blocked || network_allow_all {
        Vec::new()
    } else {
        sandbox_config
            .network
            .allowlist
            .iter()
            .filter_map(|entry| {
                let domain = entry.domain.trim();
                (!domain.is_empty()).then(|| NetworkAllowlistEntry::with_port(domain.to_string(), entry.port))
            })
            .collect()
    };

    (network_allow_all, network_allowlist)
}

fn resource_limits_from_runtime_config(limits_config: &vtcode_config::ResourceLimitsConfig) -> ResourceLimits {
    let mut limits = match limits_config.preset {
        ResourceLimitsPreset::Unlimited => ResourceLimits::unlimited(),
        ResourceLimitsPreset::Conservative => ResourceLimits::conservative(),
        ResourceLimitsPreset::Moderate => ResourceLimits::moderate(),
        ResourceLimitsPreset::Generous => ResourceLimits::generous(),
        ResourceLimitsPreset::Custom => ResourceLimits::default(),
    };

    if limits_config.max_memory_mb > 0 {
        limits.max_memory_mb = limits_config.max_memory_mb;
    }
    if limits_config.max_pids > 0 {
        limits.max_pids = limits_config.max_pids;
    }
    if limits_config.max_disk_mb > 0 {
        limits.max_disk_mb = limits_config.max_disk_mb;
    }
    if limits_config.cpu_time_secs > 0 {
        limits.cpu_time_secs = limits_config.cpu_time_secs;
    }
    if limits_config.timeout_secs > 0 {
        limits.timeout_secs = limits_config.timeout_secs;
    }

    limits
}

fn seccomp_profile_from_runtime_config(
    sandbox_config: &vtcode_config::SandboxConfig,
    network_enabled: bool,
) -> SeccompProfile {
    let seccomp_cfg = &sandbox_config.seccomp;
    let mut seccomp_profile = if !seccomp_cfg.enabled || seccomp_cfg.profile == SeccompProfilePreset::Disabled {
        SeccompProfile::permissive()
    } else {
        match seccomp_cfg.profile {
            SeccompProfilePreset::Strict => SeccompProfile::strict(),
            SeccompProfilePreset::Permissive => SeccompProfile::permissive(),
            SeccompProfilePreset::Disabled => SeccompProfile::permissive(),
        }
    };

    if network_enabled {
        seccomp_profile = seccomp_profile.with_network();
    }
    if seccomp_cfg.log_only {
        seccomp_profile = seccomp_profile.with_logging();
    }
    for syscall in &seccomp_cfg.additional_blocked {
        let syscall = syscall.trim();
        if !syscall.is_empty() {
            seccomp_profile = seccomp_profile.block_syscall(syscall.to_string());
        }
    }

    seccomp_profile
}

fn sensitive_paths_from_runtime_config(
    sensitive_paths_config: &vtcode_config::SensitivePathsConfig,
    workspace_root: &Path,
) -> (Vec<SensitivePath>, Vec<PathBuf>) {
    let mut sensitive_paths = if sensitive_paths_config.use_defaults {
        default_sensitive_paths()
    } else {
        Vec::new()
    };

    // Seed workspace `.env` files so validation and execution agree;
    // exceptions below filter them like every other default.
    if sensitive_paths_config.use_defaults {
        sensitive_paths.extend(workspace_env_sensitive_paths(&[workspace_root.to_path_buf()]));
    }

    for path in &sensitive_paths_config.additional {
        let path = path.trim();
        if !path.is_empty() {
            sensitive_paths.push(SensitivePath::new(path.to_string()));
        }
    }

    // Exceptions also return: execution-time `.env` additions filter by them.
    let exception_paths = sensitive_paths_config
        .exceptions
        .iter()
        .filter_map(|path| {
            let path = path.trim();
            (!path.is_empty()).then(|| vtcode_commons::paths::expand_tilde(path))
        })
        .collect::<Vec<PathBuf>>();
    if !exception_paths.is_empty() {
        sensitive_paths.retain(|entry| {
            let expanded = entry.expand_path();
            !exception_paths.iter().any(|allowed| expanded.starts_with(allowed))
        });
    }

    (sensitive_paths, exception_paths)
}

pub(super) async fn parse_requested_sandbox_permissions(
    payload: &serde_json::Map<String, Value>,
    workspace_root: &Path,
    cwd: &Path,
    sandbox_config: &vtcode_config::SandboxConfig,
) -> Result<(SandboxPermissions, Option<AdditionalPermissions>)> {
    let sandbox_permissions = payload
        .get("sandbox_permissions")
        .cloned()
        .map(serde_json::from_value::<SandboxPermissions>)
        .transpose()
        .with_context(
            || {
                "Invalid sandbox_permissions. Use one of: use_default, with_additional_permissions, require_escalated, bypass_sandbox."
            },
        )?
        .unwrap_or_default();

    let parsed_additional_permissions = payload
        .get("additional_permissions")
        .cloned()
        .map(serde_json::from_value::<AdditionalPermissions>)
        .transpose()
        .with_context(|| "Invalid additional_permissions. Expected object with fs_read/fs_write string arrays.")?;

    // Modular proof: the permission impl validates the mode/additional/
    // justification combination once, so this caller trusts the returned
    // request instead of re-implementing the conflict rules (external proof).
    let justification = payload.get("justification").and_then(Value::as_str);
    let (sandbox_permissions, parsed_additional_permissions) = sandbox_permissions
        .resolve_request(parsed_additional_permissions, justification)?
        .into_parts();

    let additional_permissions = if sandbox_permissions.uses_additional_permissions() {
        // Defensive fail-closed net: `resolve_request` already proved
        // additional permissions are present for this mode.
        let Some(additional_permissions) = parsed_additional_permissions else {
            return Err(anyhow!(SandboxPermissions::MISSING_ADDITIONAL_PERMISSIONS_MESSAGE));
        };
        let normalized =
            normalize_additional_permissions(additional_permissions, workspace_root, cwd, sandbox_config).await?;
        if normalized.is_empty() {
            return Err(anyhow!("`additional_permissions` must include at least one path in `fs_read` or `fs_write`"));
        }
        Some(normalized)
    } else {
        // Defensive fail-closed net: `resolve_request` already rejected
        // stray additional permissions for non-additional modes.
        if parsed_additional_permissions.is_some() {
            return Err(anyhow!(SandboxPermissions::ADDITIONAL_PERMISSIONS_MODE_MESSAGE));
        }
        None
    };

    Ok((sandbox_permissions, additional_permissions))
}

fn build_additional_permission_allowed_roots(workspace_root: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen = BTreeSet::new();

    let mut raw_roots = vec![workspace_root.to_path_buf(), std::env::temp_dir()];
    if let Some(tmpdir_root) = std::env::var_os("TMPDIR").map(PathBuf::from) {
        raw_roots.push(tmpdir_root);
    }
    #[cfg(not(windows))]
    raw_roots.push(PathBuf::from("/tmp"));

    for raw_root in raw_roots {
        let absolute = if raw_root.is_absolute() {
            raw_root
        } else {
            std::env::current_dir().unwrap_or_default().join(raw_root)
        };
        let normalized = crate::utils::path::normalize_path(&absolute);
        if seen.insert(normalized.clone()) {
            roots.push(normalized);
        }
    }

    roots
}

async fn canonicalize_permission_roots(roots: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut canonical_roots = Vec::with_capacity(roots.len());

    for root in roots {
        let canonical = crate::utils::path::canonicalize_allow_missing(root)
            .await
            .with_context(|| format!("failed to resolve additional-permission root '{}'", root.display()))?;
        // Preserve positional correspondence with `allowed_roots`: permission
        // validation must compare a path against the canonical form of the
        // lexical root that admitted it, not some other broader allowed root.
        canonical_roots.push(canonical);
    }

    Ok(canonical_roots)
}

fn most_specific_containing_root_index(path: &Path, roots: &[PathBuf]) -> Option<usize> {
    roots
        .iter()
        .enumerate()
        .filter(|(_, root)| path.starts_with(root))
        .max_by_key(|(_, root)| root.components().count())
        .map(|(index, _)| index)
}

fn ensure_permission_path_no_traversal(path: &Path, permission_kind: &str) -> Result<()> {
    if path.components().any(|component| component == Component::ParentDir) {
        return Err(anyhow!("{permission_kind} path '{}' must not contain '..' traversal", path.display()));
    }
    Ok(())
}

fn permission_validation_policy(
    allowed_roots: &[PathBuf],
    sensitive_paths: Vec<SensitivePath>,
    sensitive_path_exceptions: Vec<PathBuf>,
) -> SandboxPolicy {
    SandboxPolicy::workspace_write_full(
        allowed_roots.to_vec(),
        Vec::new(),
        Some(sensitive_paths),
        sensitive_path_exceptions,
        ResourceLimits::conservative(),
        SeccompProfile::strict(),
    )
}

async fn normalize_permission_paths(
    paths: Vec<PathBuf>,
    workspace_root: &Path,
    command_cwd: &Path,
    permission_kind: &str,
    allowed_roots: &[PathBuf],
    canonical_allowed_roots: &[PathBuf],
    canonical_sensitive_roots: &[PathBuf],
    validation_policy: &SandboxPolicy,
) -> Result<Vec<PathBuf>> {
    let mut out = Vec::with_capacity(paths.len());
    let mut seen = BTreeSet::new();

    for path in paths {
        if path.as_os_str().is_empty() {
            return Err(anyhow!("{permission_kind} contains an empty path"));
        }
        ensure_permission_path_no_traversal(&path, permission_kind)?;

        let resolved = if path.is_absolute() {
            path
        } else {
            command_cwd.join(path)
        };
        let normalized = crate::utils::path::normalize_path(&resolved);
        let Some(lexical_root_index) = most_specific_containing_root_index(&normalized, allowed_roots) else {
            return Err(anyhow!(
                "{permission_kind} path '{}' is outside the allowed workspace and temp roots",
                normalized.display()
            ));
        };

        let canonical = crate::utils::path::canonicalize_allow_missing(&normalized)
            .await
            .with_context(|| format!("failed to canonicalize {permission_kind} path '{}'", normalized.display()))?;
        let canonical_admitting_root = &canonical_allowed_roots[lexical_root_index];
        if !canonical.starts_with(canonical_admitting_root) {
            return Err(anyhow!(
                "{permission_kind} path '{}' resolves outside the allowed roots after symlink resolution",
                normalized.display()
            ));
        }

        if let Some(sensitive_root) = canonical_sensitive_roots.iter().find(|root| canonical.starts_with(root)) {
            return Err(anyhow!(
                "{permission_kind} path '{}' targets sensitive or protected location '{}'",
                normalized.display(),
                sensitive_root.display()
            ));
        }

        let access_allowed = match permission_kind {
            "fs_read" => validation_policy.is_path_readable(&canonical),
            "fs_write" => validation_policy.is_path_writable(&canonical, workspace_root),
            _ => false,
        };
        if !access_allowed {
            return Err(anyhow!(
                "{permission_kind} path '{}' targets a sensitive or protected location",
                normalized.display()
            ));
        }

        if seen.insert(canonical.clone()) {
            out.push(canonical);
        }
    }

    Ok(out)
}

async fn normalize_additional_permissions(
    additional_permissions: AdditionalPermissions,
    workspace_root: &Path,
    command_cwd: &Path,
    sandbox_config: &vtcode_config::SandboxConfig,
) -> Result<AdditionalPermissions> {
    let allowed_roots = build_additional_permission_allowed_roots(workspace_root);
    let canonical_allowed_roots = canonicalize_permission_roots(&allowed_roots).await?;
    let (sensitive_paths, sensitive_path_exceptions) =
        sensitive_paths_from_runtime_config(&sandbox_config.sensitive_paths, workspace_root);
    let canonical_sensitive_roots =
        canonicalize_permission_roots(&sensitive_paths.iter().map(SensitivePath::expand_path).collect::<Vec<_>>())
            .await?;
    // Validation runs on canonical candidate paths, so its writable roots must
    // use the same representation (notably `/private/var` versus `/var` on
    // macOS) or valid temporary-directory grants are rejected.
    let validation_policy =
        permission_validation_policy(&canonical_allowed_roots, sensitive_paths, sensitive_path_exceptions);

    let fs_read = normalize_permission_paths(
        additional_permissions.fs_read,
        workspace_root,
        command_cwd,
        "fs_read",
        &allowed_roots,
        &canonical_allowed_roots,
        &canonical_sensitive_roots,
        &validation_policy,
    )
    .await?;
    let fs_write = normalize_permission_paths(
        additional_permissions.fs_write,
        workspace_root,
        command_cwd,
        "fs_write",
        &allowed_roots,
        &canonical_allowed_roots,
        &canonical_sensitive_roots,
        &validation_policy,
    )
    .await?;

    Ok(AdditionalPermissions { fs_read, fs_write })
}

fn dedupe_writable_roots(writable_roots: Vec<WritableRoot>) -> Vec<WritableRoot> {
    let mut deduped = Vec::with_capacity(writable_roots.len());
    let mut seen = BTreeSet::new();

    for root in writable_roots {
        let normalized = crate::utils::path::normalize_path(&root.root);
        if seen.insert(normalized.clone()) {
            deduped.push(WritableRoot::new(normalized));
        }
    }

    deduped
}

pub(super) fn sandbox_policy_with_additional_permissions(
    sandbox_policy: SandboxPolicy,
    additional_permissions: &AdditionalPermissions,
) -> SandboxPolicy {
    if additional_permissions.is_empty() {
        return sandbox_policy;
    }

    match sandbox_policy {
        SandboxPolicy::DangerFullAccess | SandboxPolicy::ExternalSandbox { .. } => sandbox_policy,
        SandboxPolicy::WorkspaceWrite {
            writable_roots,
            network_access,
            network_allowlist,
            sensitive_paths,
            sensitive_path_exceptions,
            resource_limits,
            seccomp_profile,
            exclude_tmpdir_env_var,
            exclude_slash_tmp,
        } => {
            let mut merged_writes = writable_roots;
            merged_writes.extend(additional_permissions.fs_write.iter().cloned().map(WritableRoot::new));
            SandboxPolicy::WorkspaceWrite {
                writable_roots: dedupe_writable_roots(merged_writes),
                network_access,
                network_allowlist,
                sensitive_paths,
                sensitive_path_exceptions,
                resource_limits,
                seccomp_profile,
                exclude_tmpdir_env_var,
                exclude_slash_tmp,
            }
        }
        SandboxPolicy::ReadOnly { network_access, network_allowlist } => {
            if additional_permissions.fs_write.is_empty() {
                SandboxPolicy::ReadOnly { network_access, network_allowlist }
            } else {
                let network_enabled = network_access || !network_allowlist.is_empty();
                SandboxPolicy::WorkspaceWrite {
                    writable_roots: dedupe_writable_roots(
                        additional_permissions.fs_write.iter().cloned().map(WritableRoot::new).collect(),
                    ),
                    network_access,
                    network_allowlist,
                    sensitive_paths: None,
                    sensitive_path_exceptions: Vec::new(),
                    resource_limits: ResourceLimits::conservative(),
                    seccomp_profile: if network_enabled {
                        SeccompProfile::strict().with_network()
                    } else {
                        SeccompProfile::strict()
                    },
                    exclude_tmpdir_env_var: false,
                    exclude_slash_tmp: false,
                }
            }
        }
    }
}

/// Apply the sandbox policy that `build_shell_execution_plan` already resolved.
///
/// The plan is computed once per command by the caller: rebuilding it here
/// repeated the safety classification (including the mount-table lookup) for
/// the same command.
pub(super) async fn apply_runtime_sandbox_to_command(
    command: Vec<String>,
    requested_command: &[String],
    shell_script: Option<&str>,
    working_dir: &Path,
    sandbox_policy: Option<SandboxPolicy>,
    manager: &SandboxManager,
) -> Result<Vec<String>> {
    let Some(policy) = sandbox_policy else {
        return Ok(command);
    };
    if matches!(policy, SandboxPolicy::ExternalSandbox { .. }) {
        return Err(anyhow!(
            "Sandbox policy 'external' is not supported by local command-session execution. \
             Use `read_only`/`workspace_write` or disable sandboxing for this run."
        ));
    }

    enforce_sandbox_preflight_guards(requested_command, shell_script, &policy, working_dir).await?;
    let proxy = proxy_for_policy(&policy).await?;
    let endpoints = proxy.as_ref().map(|proxy| proxy.endpoints());
    transform_command(command, policy, working_dir, endpoints, manager).await
}

pub(super) async fn transform_command(
    command: Vec<String>,
    policy: SandboxPolicy,
    sandbox_cwd: &Path,
    proxy: Option<ProxyEndpoints>,
    manager: &SandboxManager,
) -> Result<Vec<String>> {
    if !manager.uses_windows_mxc(&policy) {
        return transform_command_with_sandbox_policy(command, &policy, sandbox_cwd, proxy, manager);
    }
    // Checking that MXC works starts a process and can take up to 30 seconds.
    let (sandbox_cwd, manager) = (sandbox_cwd.to_path_buf(), manager.clone());
    tokio::task::spawn_blocking(move || {
        transform_command_with_sandbox_policy(command, &policy, &sandbox_cwd, proxy, &manager)
    })
    .await
    .context("set up the MXC sandbox")?
}

/// One proxy per distinct allowlist, kept alive for the process so descendants
/// outliving the command can still reach their permitted destinations.
type ProxyAllowlistKey = Vec<(String, u16)>;
type ProxyCache = AsyncMutex<HashMap<ProxyAllowlistKey, Arc<NetworkProxy>>>;

static NETWORK_PROXIES: OnceLock<ProxyCache> = OnceLock::new();

pub(super) async fn proxy_for_policy(policy: &SandboxPolicy) -> Result<Option<Arc<NetworkProxy>>> {
    if !policy.has_network_allowlist() || !proxy_enforcement_available() {
        // On platforms without exact enforcement the transform fails closed;
        // starting a proxy there would not make the policy enforceable.
        return Ok(None);
    }
    let key: ProxyAllowlistKey = policy
        .network_allowlist()
        .iter()
        .map(|entry| (entry.domain().to_string(), entry.port()))
        .collect();
    let cache = NETWORK_PROXIES.get_or_init(|| AsyncMutex::new(HashMap::new()));
    let guard = cache.lock().await;
    if let Some(existing) = guard.get(&key) {
        return Ok(Some(Arc::clone(existing)));
    }
    drop(guard);

    let proxy = Arc::new(
        start_proxy(DomainPolicy::from_allowlist(policy.network_allowlist()))
            .await
            .context("start hostname allowlist proxy")?,
    );
    let mut guard = cache.lock().await;
    Ok(Some(Arc::clone(guard.entry(key).or_insert(proxy))))
}

fn transform_command_with_sandbox_policy(
    command: Vec<String>,
    policy: &SandboxPolicy,
    sandbox_cwd: &Path,
    proxy: Option<ProxyEndpoints>,
    manager: &SandboxManager,
) -> Result<Vec<String>> {
    if command.is_empty() {
        return Err(anyhow!("Sandbox transform received an empty command"));
    }

    let spec = SandboxCommandSpec::new(command[0].clone())
        .with_args(command[1..].to_vec())
        .with_cwd(sandbox_cwd.to_path_buf());
    let linux_sandbox_launcher = resolve_linux_sandbox_launcher();
    let exec_env = manager
        .transform_with_proxy(spec, policy, sandbox_cwd, linux_sandbox_launcher.as_ref(), proxy.as_ref())
        .map_err(|err| map_sandbox_transform_error(err, policy))?;

    let executable = exec_env.program.to_string_lossy().to_string();
    if exec_env.sandbox_active && !Path::new(&executable).exists() {
        return Err(anyhow!("Sandbox is enabled but executable '{executable}' was not found on this system."));
    }

    let mut transformed = Vec::with_capacity(1 + exec_env.args.len());
    transformed.push(executable);
    transformed.extend(exec_env.args);
    Ok(transformed)
}

fn map_sandbox_transform_error(error: SandboxTransformError, policy: &SandboxPolicy) -> anyhow::Error {
    match error {
        SandboxTransformError::MissingSandboxExecutable => anyhow!(
            "Sandbox is enabled for '{}' but the VT Code sandbox launcher could not be resolved \
             (std::env::current_exe() failed). Set `VTCODE_LINUX_SANDBOX_EXECUTABLE` to a helper \
             that accepts `--sandbox-policy`, `--seccomp-profile`, and `--resource-limits`.",
            policy.description()
        ),
        SandboxTransformError::UnavailableSandboxType(sandbox_type) => anyhow!(
            "Sandbox policy '{}' requires {sandbox_type:?}, which is unavailable on this platform.{}",
            policy.description(),
            sandbox_type.unavailable_hint()
        ),
        SandboxTransformError::CreationFailed(msg) | SandboxTransformError::InvalidPolicy(msg) => {
            anyhow!("Failed to initialize sandbox for command execution: {msg}")
        }
    }
}

#[cfg(target_os = "linux")]
fn resolve_linux_sandbox_launcher() -> Option<LinuxSandboxLauncher> {
    #[cfg(test)]
    if let Some(launcher) = LINUX_SANDBOX_EXECUTABLE_OVERRIDE.lock().ok().and_then(|guard| guard.clone()) {
        return Some(launcher);
    }

    // Explicit env override keeps the external-helper protocol; otherwise the
    // vtcode binary itself is the helper via its hidden `sandbox-exec`
    // subcommand (busybox dispatch).
    LinuxSandboxLauncher::resolve()
}

#[cfg(not(target_os = "linux"))]
fn resolve_linux_sandbox_launcher() -> Option<LinuxSandboxLauncher> {
    None
}

#[cfg(all(test, target_os = "linux"))]
static LINUX_SANDBOX_EXECUTABLE_OVERRIDE: LazyLock<Mutex<Option<LinuxSandboxLauncher>>> =
    LazyLock::new(|| Mutex::new(None));

#[cfg(all(test, target_os = "linux"))]
pub(super) struct LinuxSandboxExecutableOverrideGuard;

#[cfg(all(test, target_os = "linux"))]
impl Drop for LinuxSandboxExecutableOverrideGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = LINUX_SANDBOX_EXECUTABLE_OVERRIDE.lock() {
            *guard = None;
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn set_linux_sandbox_executable_override_for_tests(path: PathBuf) -> LinuxSandboxExecutableOverrideGuard {
    if let Ok(mut guard) = LINUX_SANDBOX_EXECUTABLE_OVERRIDE.lock() {
        *guard = Some(LinuxSandboxLauncher::external(path));
    }
    LinuxSandboxExecutableOverrideGuard
}
