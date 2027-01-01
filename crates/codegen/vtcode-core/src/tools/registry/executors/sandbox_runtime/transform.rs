use std::path::Path;
#[cfg(all(test, target_os = "linux"))]
use std::path::PathBuf;
#[cfg(all(test, target_os = "linux"))]
use std::sync::{LazyLock, Mutex};

use anyhow::{Context, Result, anyhow};

use crate::sandboxing::{
    CommandSpec as SandboxCommandSpec, LinuxSandboxLauncher, ProxyEndpoints, SandboxManager, SandboxPolicy,
    SandboxTransformError,
};

pub(in crate::tools::registry::executors) async fn transform_command(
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
pub(in crate::tools::registry::executors) struct LinuxSandboxExecutableOverrideGuard;

#[cfg(all(test, target_os = "linux"))]
impl Drop for LinuxSandboxExecutableOverrideGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = LINUX_SANDBOX_EXECUTABLE_OVERRIDE.lock() {
            *guard = None;
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(in crate::tools::registry::executors) fn set_linux_sandbox_executable_override_for_tests(
    path: PathBuf,
) -> LinuxSandboxExecutableOverrideGuard {
    if let Ok(mut guard) = LINUX_SANDBOX_EXECUTABLE_OVERRIDE.lock() {
        *guard = Some(LinuxSandboxLauncher::external(path));
    }
    LinuxSandboxExecutableOverrideGuard
}
