use std::path::{Path, PathBuf};

use serde_json::json;

#[cfg(target_os = "macos")]
use super::proxy_for_policy;
use super::{
    apply_runtime_sandbox_to_command, build_shell_execution_plan, enforce_sandbox_preflight_guards,
    exec_run_output_config, parse_command_parts, parse_requested_sandbox_permissions, prepare_exec_command,
    sandbox_policy_from_runtime_config, sandbox_policy_with_additional_permissions,
};
use crate::sandboxing::{
    AdditionalPermissions, NetworkAllowlistEntry, SandboxManager, SandboxPermissions, SandboxPolicy, SensitivePath,
};

async fn parse_permissions(
    payload: &serde_json::Value,
    workspace_root: &Path,
    cwd: &Path,
    config: &vtcode_config::SandboxConfig,
) -> anyhow::Result<(SandboxPermissions, Option<AdditionalPermissions>)> {
    let obj = payload.as_object().expect("payload object");
    parse_requested_sandbox_permissions(obj, workspace_root, cwd, config).await
}

mod escalation;
#[cfg(windows)]
mod mxc;
#[test]
fn runtime_sandbox_config_maps_workspace_policy_overrides() {
    let mut config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::WorkspaceWrite,
        ..Default::default()
    };
    config.network.policy = vtcode_config::NetworkPolicy::AllowlistOnly;
    config.network.allowlist =
        vec![vtcode_config::NetworkAllowlistEntryConfig { domain: "api.github.com".to_string(), port: 443 }];
    config.sensitive_paths.use_defaults = false;
    config.sensitive_paths.additional = vec!["/tmp/secret".to_string()];
    config.resource_limits.preset = vtcode_config::ResourceLimitsPreset::Conservative;
    config.resource_limits.max_memory_mb = 2048;
    config.seccomp.profile = vtcode_config::SeccompProfilePreset::Strict;

    let policy = sandbox_policy_from_runtime_config(&config, PathBuf::from("/tmp/ws").as_path()).unwrap();
    assert!(policy.has_network_allowlist());
    assert!(policy.is_network_allowed("api.github.com", 443));
    assert!(!policy.is_network_allowed("example.com", 443));
    assert!(!policy.is_path_readable(&PathBuf::from("/tmp/secret/token")));
    assert_eq!(policy.resource_limits().max_memory_mb, 2048);
}

#[test]
fn read_only_mutating_command_requires_approval_and_workspace_write() {
    let config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::ReadOnly,
        ..Default::default()
    };

    let command = vec!["cargo".to_string(), "fmt".to_string()];
    let plan = build_shell_execution_plan(
        &config,
        PathBuf::from("/tmp/ws").as_path(),
        PathBuf::from("/tmp/ws").as_path(),
        &command,
        None,
        SandboxPermissions::UseDefault,
        None,
    )
    .unwrap();
    assert!(plan.approval_reason.is_some());
    assert!(matches!(plan.sandbox_policy, Some(SandboxPolicy::WorkspaceWrite { .. })));
}

#[test]
fn explicit_full_access_uses_unsandboxed_shell_without_changing_configured_policy() {
    let mut config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::ReadOnly,
        ..Default::default()
    };
    let command = vec!["ls".to_owned()];
    let plan = |config: &vtcode_config::SandboxConfig| {
        build_shell_execution_plan(
            config,
            Path::new("/tmp/ws"),
            Path::new("/tmp/ws"),
            &command,
            None,
            SandboxPermissions::UseDefault,
            None,
        )
        .expect("shell plan")
    };
    assert!(matches!(plan(&config).sandbox_policy, Some(SandboxPolicy::ReadOnly { .. })));
    config.enable_full_access();
    assert!(plan(&config).sandbox_policy.is_none());
    config.session_permission_mode = vtcode_config::core::sandbox::SessionPermissionMode::Configured;
    assert!(matches!(plan(&config).sandbox_policy, Some(SandboxPolicy::ReadOnly { .. })));
}

#[test]
fn read_only_non_mutating_command_stays_read_only_without_prompt() {
    let config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::ReadOnly,
        ..Default::default()
    };

    let command = vec!["ls".to_string(), "-la".to_string()];
    let plan = build_shell_execution_plan(
        &config,
        PathBuf::from("/tmp/ws").as_path(),
        PathBuf::from("/tmp/ws").as_path(),
        &command,
        None,
        SandboxPermissions::UseDefault,
        None,
    )
    .unwrap();
    assert!(plan.approval_reason.is_none());
    assert!(matches!(plan.sandbox_policy, Some(SandboxPolicy::ReadOnly { .. })));
}

#[test]
fn recursive_rm_of_mount_layout_requests_approval() {
    let config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::DangerFullAccess,
        ..Default::default()
    };
    let command = vec!["rm".to_string(), "--recursive".to_string(), "Documents".to_string()];

    let plan = build_shell_execution_plan(
        &config,
        Path::new("/tmp/workspace"),
        Path::new("/mnt/c"),
        &command,
        None,
        SandboxPermissions::UseDefault,
        None,
    )
    .unwrap();

    assert!(plan.sandbox_policy.is_none());
    assert!(
        plan.approval_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("mounted filesystem"))
    );
}

#[test]
fn recursive_rm_after_shell_or_wrapper_directory_change_requests_approval() {
    let config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::DangerFullAccess,
        ..Default::default()
    };
    for command in [
        vec!["bash", "-lc", "cd /Volumes/Backup && rm --recursive Photos"],
        vec!["sudo", "--chdir=/Volumes/Backup", "rm", "--recursive", "Photos"],
    ] {
        let command: Vec<String> = command.into_iter().map(str::to_owned).collect();
        let plan = build_shell_execution_plan(
            &config,
            Path::new("/tmp/workspace"),
            Path::new("/tmp/workspace"),
            &command,
            None,
            SandboxPermissions::UseDefault,
            None,
        )
        .unwrap();

        assert!(plan.sandbox_policy.is_none());
        assert!(
            plan.approval_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("mounted filesystem"))
        );
    }
}

#[tokio::test]
async fn inline_interpreter_code_runs_under_restrictive_sandbox_without_prompt() {
    let config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::ReadOnly,
        ..Default::default()
    };
    let command = vec!["python3".to_string(), "-c".to_string(), "print('ok')".to_string()];

    let plan = build_shell_execution_plan(
        &config,
        PathBuf::from("/tmp/ws").as_path(),
        PathBuf::from("/tmp/ws").as_path(),
        &command,
        None,
        SandboxPermissions::UseDefault,
        None,
    )
    .unwrap();

    assert!(plan.approval_reason.is_none());
    assert!(matches!(plan.sandbox_policy, Some(SandboxPolicy::ReadOnly { .. })));
}

#[tokio::test]
async fn inline_interpreter_code_requires_approval_without_enforceable_sandbox() {
    for config in [
        vtcode_config::SandboxConfig { enabled: false, ..Default::default() },
        vtcode_config::SandboxConfig {
            enabled: true,
            default_policy: vtcode_config::SandboxPolicy::DangerFullAccess,
            ..Default::default()
        },
    ] {
        let command = vec!["node".to_string(), "-e".to_string(), "console.log('ok')".to_string()];
        let plan = build_shell_execution_plan(
            &config,
            PathBuf::from("/tmp/ws").as_path(),
            PathBuf::from("/tmp/ws").as_path(),
            &command,
            None,
            SandboxPermissions::UseDefault,
            None,
        )
        .unwrap();

        assert!(plan.sandbox_policy.is_none());
        assert!(
            plan.approval_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("Inline interpreter code"))
        );
    }
}

#[tokio::test]
async fn preflight_blocks_network_commands_when_network_disabled() {
    let policy = SandboxPolicy::workspace_write(vec![PathBuf::from("/tmp/ws")]);
    let command = vec!["curl".to_string(), "https://example.com".to_string()];
    let error = enforce_sandbox_preflight_guards(&command, None, &policy, PathBuf::from(".").as_path())
        .await
        .expect_err("network command should be denied");
    assert!(error.to_string().contains("denies network"));
}

#[tokio::test]
async fn workspace_write_allow_all_network_is_not_blocked() {
    let mut config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::WorkspaceWrite,
        ..Default::default()
    };
    config.network.policy = vtcode_config::NetworkPolicy::AllowAll;

    let policy = sandbox_policy_from_runtime_config(&config, PathBuf::from("/tmp/ws").as_path()).unwrap();
    assert!(policy.has_full_network_access());

    let command = vec!["curl".to_string(), "https://example.com".to_string()];
    enforce_sandbox_preflight_guards(&command, None, &policy, PathBuf::from(".").as_path())
        .await
        .expect("allow_all network should permit network commands");
}

#[tokio::test]
async fn read_only_allow_all_network_is_not_blocked() {
    let mut config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::ReadOnly,
        ..Default::default()
    };
    config.network.policy = vtcode_config::NetworkPolicy::AllowAll;

    let policy = sandbox_policy_from_runtime_config(&config, PathBuf::from("/tmp/ws").as_path()).unwrap();
    assert!(policy.has_full_network_access());

    let command = vec!["curl".to_string(), "https://example.com".to_string()];
    enforce_sandbox_preflight_guards(&command, None, &policy, PathBuf::from(".").as_path())
        .await
        .expect("read-only allow_all network should permit network commands");
}

#[tokio::test]
async fn read_only_allowlist_network_is_not_blocked() {
    let mut config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::ReadOnly,
        ..Default::default()
    };
    config.network.policy = vtcode_config::NetworkPolicy::AllowlistOnly;
    config.network.allowlist =
        vec![vtcode_config::NetworkAllowlistEntryConfig { domain: "api.github.com".to_string(), port: 443 }];

    let policy = sandbox_policy_from_runtime_config(&config, PathBuf::from("/tmp/ws").as_path()).unwrap();
    assert!(policy.has_network_allowlist());
    assert!(policy.is_network_allowed("api.github.com", 443));

    let command = vec!["curl".to_string(), "https://api.github.com".to_string()];
    enforce_sandbox_preflight_guards(&command, None, &policy, PathBuf::from(".").as_path())
        .await
        .expect("read-only allowlist network should permit network commands");
}

#[tokio::test]
async fn preflight_blocks_sensitive_path_arguments() {
    let policy = SandboxPolicy::workspace_write_with_sensitive_paths(
        vec![PathBuf::from("/tmp/ws")],
        vec![SensitivePath::new("/tmp/blocked")],
    );
    let command = vec!["cat".to_string(), "/tmp/blocked/secret.txt".to_string()];
    let error = enforce_sandbox_preflight_guards(&command, None, &policy, PathBuf::from(".").as_path())
        .await
        .expect_err("sensitive path should be denied");
    assert!(error.to_string().contains("sensitive path"));
}

#[tokio::test]
async fn preflight_blocks_writes_to_protected_workspace_metadata() {
    let policy = SandboxPolicy::workspace_write(vec![PathBuf::from("/tmp/ws")]);
    let command = vec!["touch".to_string(), "/tmp/ws/.vtcode/session.json".to_string()];
    let error = enforce_sandbox_preflight_guards(&command, None, &policy, PathBuf::from("/tmp/ws").as_path())
        .await
        .expect_err("protected workspace metadata should be denied");
    assert!(error.to_string().contains("blocked for writes"));
}

#[tokio::test]
async fn preflight_blocks_redirection_writes_to_editor_and_git_config() {
    let policy = SandboxPolicy::workspace_write(vec![PathBuf::from("/tmp/ws")]);
    let command = vec!["bash".to_string(), "-lc".to_string()];

    // `cat` is not a known mutator, so the argv-only classifier cannot see
    // these writes. They are the article's editor/format-on-save injection.
    for script in [
        "cat > .git/hooks/pre-commit",
        "cat > .claude/hooks/pre-tool-use.sh",
        "cat > .cursor/hooks.json",
        "cat > .gemini/settings.json",
        "cat > .windsurf/hooks.json",
        "cat > .opencode/opencode.jsonc",
        "cat > .devin/hooks/pre-tool-use.sh",
        "sh -c 'cat > .git/config'",
        "bash -ilc 'cat > .git/config'",
        "env bash -c 'cat > .vscode/settings.json'",
        "cat > .vscode/settings.json",
        "echo x >> .idea/workspace.xml",
        "echo x > /tmp/ws/.codex/config.toml",
    ] {
        let error =
            enforce_sandbox_preflight_guards(&command, Some(script), &policy, PathBuf::from("/tmp/ws").as_path())
                .await
                .expect_err("redirection to protected config must be denied");
        assert!(error.to_string().contains("redirects output"), "unexpected error for {script}: {error}");
    }
}

#[tokio::test]
async fn preflight_allows_benign_redirections() {
    let policy = SandboxPolicy::workspace_write(vec![PathBuf::from("/tmp/ws")]);
    let command = vec!["bash".to_string(), "-lc".to_string()];
    let cwd = PathBuf::from("/tmp/ws");

    for script in [
        "echo x > src/main.rs",
        "echo x > build.log",
        "echo x > /dev/null",
        "echo x 2>&1",
        "cat < .git/config",
    ] {
        enforce_sandbox_preflight_guards(&command, Some(script), &policy, cwd.as_path())
            .await
            .unwrap_or_else(|error| panic!("benign redirection must be allowed: {script}: {error}"));
    }
}

#[tokio::test]
async fn preflight_blocks_bare_relative_writes_to_protected_config() {
    let policy = SandboxPolicy::workspace_write(vec![PathBuf::from("/tmp/ws")]);
    let cwd = PathBuf::from("/tmp/ws");

    for argv in [
        vec!["touch", ".vscode/settings.json"],
        vec!["tee", ".git/hooks/pre-commit"],
        vec!["cp", "src/main.rs", ".claude/settings.json"],
    ] {
        let command: Vec<String> = argv.iter().map(|arg| (*arg).to_string()).collect();
        let error = enforce_sandbox_preflight_guards(&command, None, &policy, cwd.as_path())
            .await
            .expect_err("bare relative write to protected config must be denied");
        assert!(error.to_string().contains("blocked for writes"), "{argv:?}: {error}");
    }

    for argv in [vec!["touch", "src/new.rs"], vec!["tee", "build.log"]] {
        let command: Vec<String> = argv.iter().map(|arg| (*arg).to_string()).collect();
        enforce_sandbox_preflight_guards(&command, None, &policy, cwd.as_path())
            .await
            .unwrap_or_else(|error| panic!("benign write must be allowed: {argv:?}: {error}"));
    }
}

#[cfg(unix)]
fn workspace_with_symlink(link_name: &str, target_name: &str) -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("workspace");
    let root = temp.path();
    std::fs::create_dir_all(root.join(target_name)).expect("symlink target dir");
    std::os::unix::fs::symlink(root.join(target_name), root.join(link_name)).expect("symlink");
    temp
}

#[cfg(unix)]
#[tokio::test]
async fn preflight_blocks_symlink_to_protected_dir_via_redirection_and_argv() {
    let temp = workspace_with_symlink("link", ".git");
    let workspace = temp.path();
    let policy = SandboxPolicy::workspace_write(vec![workspace.to_path_buf()]);
    let shell = vec!["bash".to_string(), "-lc".to_string()];

    for script in ["cat > link/config", "sh -c 'cat > link/config'"] {
        let error = enforce_sandbox_preflight_guards(&shell, Some(script), &policy, workspace)
            .await
            .expect_err("redirection through symlink to .git must be denied");
        assert!(error.to_string().contains("redirects output"), "{script}: {error}");
    }

    let command = vec!["touch".to_string(), "link/config".to_string()];
    let error = enforce_sandbox_preflight_guards(&command, None, &policy, workspace)
        .await
        .expect_err("bare argv write through symlink to .git must be denied");
    assert!(error.to_string().contains("blocked for writes"), "{error}");
}

#[cfg(unix)]
#[tokio::test]
async fn preflight_allows_symlink_to_unprotected_dir() {
    let temp = workspace_with_symlink("link", "src");
    let workspace = temp.path();
    let policy = SandboxPolicy::workspace_write(vec![workspace.to_path_buf()]);
    let shell = vec!["bash".to_string(), "-lc".to_string()];

    enforce_sandbox_preflight_guards(&shell, Some("cat > link/new.rs"), &policy, workspace)
        .await
        .expect("benign symlinked redirection must be allowed");
    let command = vec!["touch".to_string(), "link/new.rs".to_string()];
    enforce_sandbox_preflight_guards(&command, None, &policy, workspace)
        .await
        .expect("benign symlinked argv write must be allowed");
}

/// A dangling symlink has no provable target, so preflight must reject the
/// command instead of admitting a write whose destination is unknown. This is
/// the same fail-closed rule uutils/coreutils applies when traversal meets a
/// dangling link (e.g. `chmod -R -L` and `install` in the 0.13.0 release).
#[cfg(unix)]
#[tokio::test]
async fn preflight_fails_closed_on_dangling_symlink_in_write_argument() {
    let temp = tempfile::tempdir().expect("workspace");
    let workspace = temp.path();
    let dangling = workspace.join("dangling");
    std::os::unix::fs::symlink(workspace.join("missing-target"), &dangling).expect("dangling symlink");
    let policy = SandboxPolicy::workspace_write(vec![workspace.to_path_buf()]);
    let command = vec!["touch".to_string(), "dangling/file".to_string()];

    let error = enforce_sandbox_preflight_guards(&command, None, &policy, workspace)
        .await
        .expect_err("a write through a dangling symlink must fail closed");
    assert!(error.to_string().contains("resolve sandbox preflight path"), "{error}");
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn hostname_allowlist_starts_proxy_and_no_longer_fails_closed() {
    let mut config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::ReadOnly,
        ..Default::default()
    };
    config.network.policy = vtcode_config::NetworkPolicy::AllowlistOnly;
    config.network.allowlist =
        vec![vtcode_config::NetworkAllowlistEntryConfig { domain: "api.github.com".to_string(), port: 443 }];
    let policy = sandbox_policy_from_runtime_config(&config, Path::new("/tmp/ws")).expect("allowlist policy");
    assert!(policy.has_network_allowlist());

    let proxy = proxy_for_policy(&policy)
        .await
        .expect("start proxy")
        .expect("macOS proxy is available");
    let endpoints = proxy.endpoints();
    assert_ne!(endpoints.http.port(), 0);
    let exec_env = SandboxManager::new()
        .transform_with_proxy(
            crate::sandboxing::CommandSpec::new("echo"),
            &policy,
            Path::new("/tmp/ws"),
            None,
            Some(&endpoints),
        )
        .expect("proxy-backed transform");
    assert!(
        exec_env.env.get("HTTPS_PROXY").is_some_and(|value| value.contains("localhost")),
        "proxy env must be injected after sanitization"
    );

    let command = vec!["curl".to_string(), "https://api.github.com".to_string()];
    let transformed = apply_runtime_sandbox_to_command(
        command.clone(),
        &command,
        None,
        Path::new("/tmp/ws"),
        Some(policy),
        &SandboxManager::new(),
    )
    .await
    .expect("hostname allowlist must be enforced by the proxy, not rejected");
    assert_eq!(transformed.first().map(String::as_str), Some("/usr/bin/sandbox-exec"));
}

#[tokio::test]
async fn redirection_guard_runs_in_the_runtime_transform() {
    let policy = SandboxPolicy::workspace_write(vec![PathBuf::from("/tmp/ws")]);
    let command = vec![
        "bash".to_string(),
        "-lc".to_string(),
        "printf x > .vscode/settings.json".to_string(),
    ];
    let error = apply_runtime_sandbox_to_command(
        command.clone(),
        &command,
        Some(&command[2]),
        PathBuf::from("/tmp/ws").as_path(),
        Some(policy),
        &SandboxManager::new(),
    )
    .await
    .expect_err("runtime transform must apply the redirection guard");
    assert!(error.to_string().contains("redirects output"));
}

#[tokio::test]
async fn external_mode_is_rejected_for_local_pty_execution() {
    let config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::External,
        ..Default::default()
    };

    let command = vec!["ls".to_string()];
    let requested = command.clone();
    let plan = build_shell_execution_plan(
        &config,
        PathBuf::from(".").as_path(),
        PathBuf::from(".").as_path(),
        &requested,
        None,
        SandboxPermissions::UseDefault,
        None,
    )
    .expect("sandbox plan");
    let error = apply_runtime_sandbox_to_command(
        command,
        &requested,
        None,
        PathBuf::from(".").as_path(),
        plan.sandbox_policy,
        &SandboxManager::new(),
    )
    .await
    .expect_err("external sandbox should not be allowed in local PTY flow");
    assert!(error.to_string().contains("not supported"));
}

#[tokio::test]
async fn additional_permissions_without_mode_normalize_to_with_additional_permissions() {
    let demo_path = std::env::temp_dir().join("demo.txt");
    let payload = json!({
        "additional_permissions": {
            "fs_write": [demo_path]
        }
    });
    let config = vtcode_config::SandboxConfig::default();

    let (sandbox_permissions, additional_permissions) =
        parse_permissions(&payload, Path::new("."), Path::new("."), &config)
            .await
            .expect("non-empty additional_permissions should imply with_additional_permissions");

    assert_eq!(sandbox_permissions, SandboxPermissions::WithAdditionalPermissions);
    assert_eq!(
        additional_permissions.expect("normalized permissions").fs_write,
        vec![
            crate::utils::path::canonicalize_allow_missing(&std::env::temp_dir().join("demo.txt"))
                .await
                .expect("canonical temp permission")
        ]
    );
}

#[tokio::test]
async fn explicit_use_default_with_additional_permissions_normalizes_to_with_additional_permissions() {
    let demo_path = std::env::temp_dir().join("demo.txt");
    let payload = json!({
        "sandbox_permissions": "use_default",
        "additional_permissions": {
            "fs_write": [demo_path]
        }
    });
    let config = vtcode_config::SandboxConfig::default();

    let (sandbox_permissions, additional_permissions) =
        parse_permissions(&payload, Path::new("."), Path::new("."), &config)
            .await
            .expect("use_default plus additional permissions should normalize");

    assert_eq!(sandbox_permissions, SandboxPermissions::WithAdditionalPermissions);
    assert_eq!(
        additional_permissions.expect("normalized permissions").fs_write,
        vec![
            crate::utils::path::canonicalize_allow_missing(&std::env::temp_dir().join("demo.txt"))
                .await
                .expect("canonical temp permission")
        ]
    );
}

#[tokio::test]
async fn empty_additional_permissions_are_ignored_for_default_sandbox_policy() {
    let payload = json!({
        "sandbox_permissions": "use_default",
        "additional_permissions": {
            "fs_read": [],
            "fs_write": []
        }
    });
    let config = vtcode_config::SandboxConfig::default();
    let (sandbox_permissions, additional_permissions) =
        parse_permissions(&payload, Path::new("."), Path::new("."), &config)
            .await
            .expect("empty permissions should be treated as absent");

    assert_eq!(sandbox_permissions, SandboxPermissions::UseDefault);
    assert!(additional_permissions.is_none());
}

#[tokio::test]
async fn with_additional_permissions_requires_non_empty_permissions() {
    let payload = json!({
        "sandbox_permissions": "with_additional_permissions",
        "additional_permissions": {
            "fs_read": [],
            "fs_write": []
        }
    });
    let config = vtcode_config::SandboxConfig::default();
    let err = parse_permissions(&payload, Path::new("."), Path::new("."), &config)
        .await
        .expect_err("empty additional_permissions should fail");
    assert!(err.to_string().contains("missing `additional_permissions`"));
}

#[tokio::test]
#[serial_test::serial(linux_sandbox_executable)]
async fn with_additional_permissions_widens_read_only_for_write_roots() {
    #[cfg(target_os = "linux")]
    let (_temp_dir, _sandbox_helper_guard) = {
        let temp_dir = tempfile::tempdir().expect("temp sandbox helper dir");
        let helper = temp_dir.path().join("vtcode-linux-sandbox");
        std::fs::write(&helper, "").expect("write fake sandbox helper");
        let guard = super::set_linux_sandbox_executable_override_for_tests(helper);
        (temp_dir, guard)
    };

    let config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::ReadOnly,
        ..Default::default()
    };

    let command = vec!["bash".to_string(), "-lc".to_string(), "echo hi".to_string()];
    let requested = command.clone();
    let extra_path = PathBuf::from("/tmp/extra-write-root");
    let additional_permissions = AdditionalPermissions {
        fs_read: Vec::new(),
        fs_write: vec![extra_path.clone()],
    };
    let plan = build_shell_execution_plan(
        &config,
        PathBuf::from("/tmp/ws").as_path(),
        PathBuf::from("/tmp/ws").as_path(),
        &requested,
        None,
        SandboxPermissions::WithAdditionalPermissions,
        Some(&additional_permissions),
    )
    .expect("sandbox plan");
    let transformed = apply_runtime_sandbox_to_command(
        command,
        &requested,
        None,
        PathBuf::from("/tmp/ws").as_path(),
        plan.sandbox_policy,
        &SandboxManager::new(),
    )
    .await
    .expect("sandbox transform should succeed");
    let needle = extra_path.to_string_lossy().to_string();

    assert!(
        transformed.iter().any(|arg| arg.contains(&needle)),
        "transformed sandbox command should include additional writable root"
    );
}

#[test]
fn with_additional_permissions_preserves_read_only_network_access() {
    let base_policy = SandboxPolicy::read_only_with_full_network();
    let extra_path = PathBuf::from("/tmp/extra-write-root");
    let additional_permissions = AdditionalPermissions {
        fs_read: Vec::new(),
        fs_write: vec![extra_path.clone()],
    };

    let merged = sandbox_policy_with_additional_permissions(base_policy, &additional_permissions);

    assert!(merged.has_full_network_access());
    assert!(merged.is_path_writable(&extra_path.join("file.txt"), PathBuf::from("/tmp/ws").as_path()));
}

#[test]
fn with_additional_permissions_preserves_read_only_network_allowlist() {
    let base_policy = SandboxPolicy::read_only_with_network(vec![NetworkAllowlistEntry::https("api.github.com")]);
    let extra_path = PathBuf::from("/tmp/extra-write-root");
    let additional_permissions = AdditionalPermissions {
        fs_read: Vec::new(),
        fs_write: vec![extra_path.clone()],
    };

    let merged = sandbox_policy_with_additional_permissions(base_policy, &additional_permissions);

    assert!(merged.has_network_allowlist());
    assert!(merged.is_network_allowed("api.github.com", 443));
    assert!(merged.is_path_writable(&extra_path.join("file.txt"), PathBuf::from("/tmp/ws").as_path()));
}

#[test]
fn parse_command_parts_accepts_cmd_alias() {
    let payload = json!({
        "cmd": ["git", "status"],
        "args": ["--short"]
    });
    let payload = payload.as_object().expect("payload object");

    let (parts, raw_command) =
        parse_command_parts(payload, "missing command", "empty command").expect("cmd alias should normalize");

    assert_eq!(parts, vec!["git", "status", "--short"]);
    assert!(raw_command.is_none());
}

#[test]
fn parse_command_parts_rejects_non_string_args() {
    // Non-string args elements must fail loudly, not be silently dropped.
    // Silently dropping arguments could change command semantics (turn_902 class).
    let payload = json!({
        "command": ["echo"],
        "args": ["hello", 42]
    });
    let payload = payload.as_object().expect("payload object");

    let result = parse_command_parts(payload, "missing command", "empty command");
    assert!(result.is_err(), "non-string args elements must be rejected, not silently dropped");
}

#[test]
fn parse_command_parts_rejects_non_array_args() {
    let payload = json!({
        "command": ["echo"],
        "args": "not-an-array"
    });
    let payload = payload.as_object().expect("payload object");

    let result = parse_command_parts(payload, "missing command", "empty command");
    assert!(result.is_err(), "non-array args must be rejected, not silently ignored");
}

#[test]
fn parse_command_parts_accepts_raw_command_alias() {
    let payload = json!({
        "raw_command": "cargo check -p vtcode-core"
    });
    let payload = payload.as_object().expect("payload object");

    let (parts, raw_command) =
        parse_command_parts(payload, "missing command", "empty command").expect("raw_command alias should normalize");

    assert_eq!(parts, vec!["cargo", "check", "-p", "vtcode-core"]);
    assert_eq!(raw_command.as_deref(), Some("cargo check -p vtcode-core"));
}

#[test]
fn exec_run_output_config_trims_query_and_uses_command_hint() {
    let payload = json!({
        "query": "  error  ",
        "literal": true,
        "max_matches": 12
    });
    let payload = payload.as_object().expect("payload object");

    let config = exec_run_output_config(payload, "cat Cargo.toml");

    assert_eq!(config.max_tokens, 250);
    assert_eq!(config.inspect_query.as_deref(), Some("error"));
    assert!(config.inspect_literal);
    assert_eq!(config.inspect_max_matches, 12);
}

#[test]
fn exec_run_output_config_prefers_explicit_max_tokens() {
    let payload = json!({
        "max_tokens": 42,
        "query": "   "
    });
    let payload = payload.as_object().expect("payload object");

    let config = exec_run_output_config(payload, "cat Cargo.toml");

    assert_eq!(config.max_tokens, 42);
    assert!(config.inspect_query.is_none());
    assert!(!config.inspect_literal);
}

#[test]
fn prepare_exec_command_wraps_when_shell_is_missing() {
    let payload = json!({
        "raw_command": "echo hi && pwd"
    });
    let payload = payload.as_object().expect("payload object");
    let command = vec!["echo".to_string(), "hi".to_string()];

    let prepared = prepare_exec_command(payload, "/bin/zsh", true, command.clone(), Some("echo hi".into()));

    assert_eq!(prepared.requested_command, command);
    assert_eq!(
        prepared.command,
        vec![
            "/bin/zsh".to_string(),
            "-l".to_string(),
            "-c".to_string(),
            "echo hi && pwd".to_string()
        ]
    );
    assert_eq!(prepared.requested_command_display, "echo hi && pwd");
    assert!(prepared.display_command.starts_with("/bin/zsh -l -c"));
}

#[test]
fn requested_command_display_keeps_shell_operators_unquoted() {
    // Session 20261023T171652Z: `... 2>&1 | head -30` displayed as
    // `... '2>&1' '|' head -30`.
    let payload = json!({});
    let payload = payload.as_object().expect("payload object");
    let script = "rg -n \"publish|release\" a.yml 2>&1 | head -30";
    let command = shell_words::split(script).expect("split");

    let prepared = prepare_exec_command(payload, "/bin/zsh", false, command, Some(script.to_string()));

    assert_eq!(prepared.requested_command_display, script);
    assert!(!prepared.requested_command_display.contains("'|'"));
}

#[test]
fn prepare_exec_command_keeps_existing_shell_invocation() {
    let payload = json!({});
    let payload = payload.as_object().expect("payload object");
    let command = vec!["/bin/zsh".to_string(), "-c".to_string(), "echo hi".to_string()];

    let prepared = prepare_exec_command(payload, "/bin/zsh", true, command.clone(), None);

    assert_eq!(prepared.requested_command, command);
    assert_eq!(prepared.command, command);
    assert_eq!(prepared.requested_command_display, "/bin/zsh -c 'echo hi'");
    assert_eq!(prepared.display_command, "/bin/zsh -c 'echo hi'");
}

/// The tokenized argv of a compound command cannot express the shell
/// operator, so the script text must survive command preparation for the
/// safety layer to classify the delete.
#[test]
fn prepare_exec_command_preserves_compound_command_structure_in_the_script() {
    let payload = json!({});
    let payload = payload.as_object().expect("payload object");
    let script = "cd /Volumes/Backup && rm --recursive Photos";
    let command = vec![
        "cd".to_string(),
        "/Volumes/Backup".to_string(),
        "&&".to_string(),
        "rm".to_string(),
        "--recursive".to_string(),
        "Photos".to_string(),
    ];

    let prepared = prepare_exec_command(payload, "/bin/zsh", false, command, Some(script.to_string()));

    assert_eq!(prepared.shell_script, script);
    assert_eq!(prepared.command.last().map(String::as_str), Some(script));
}

/// A compound command string must not hide a mounted recursive delete behind
/// a non-`rm` first token.
#[test]
fn compound_command_string_requires_approval_for_mounted_recursive_delete() {
    let config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::DangerFullAccess,
        ..Default::default()
    };
    let script = "cd /Volumes/Backup && rm --recursive Photos";
    let command = vec![
        "cd".to_string(),
        "/Volumes/Backup".to_string(),
        "&&".to_string(),
        "rm".to_string(),
        "--recursive".to_string(),
        "Photos".to_string(),
    ];

    let plan = build_shell_execution_plan(
        &config,
        Path::new("/tmp/workspace"),
        Path::new("/tmp/workspace"),
        &command,
        Some(script),
        SandboxPermissions::UseDefault,
        None,
    )
    .unwrap();

    assert!(plan.sandbox_policy.is_none());
    assert!(
        plan.approval_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("mounted filesystem"))
    );
}

/// The same compound shape without a recursive delete must not require
/// approval.
#[test]
fn compound_command_string_without_recursive_delete_stays_unclassified() {
    let config = vtcode_config::SandboxConfig {
        enabled: true,
        default_policy: vtcode_config::SandboxPolicy::DangerFullAccess,
        ..Default::default()
    };
    let script = "cd /Volumes/Backup && ls -la";
    let command = vec![
        "cd".to_string(),
        "/Volumes/Backup".to_string(),
        "&&".to_string(),
        "ls".to_string(),
        "-la".to_string(),
    ];

    let plan = build_shell_execution_plan(
        &config,
        Path::new("/tmp/workspace"),
        Path::new("/tmp/workspace"),
        &command,
        Some(script),
        SandboxPermissions::UseDefault,
        None,
    )
    .unwrap();

    assert!(
        plan.approval_reason.is_none(),
        "a read-only compound command must not require approval: {:?}",
        plan.approval_reason
    );
}
