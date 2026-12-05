use hashbrown::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use portable_pty::{CommandBuilder, PtySize};

use super::command_utils::is_shell_program;
use crate::sandboxing::{build_sanitized_env, filter_sensitive_env, should_filter_env_var};
use crate::tools::path_env;
use crate::tools::shell_snapshot::ShellSnapshot;

pub(super) fn clamp_timeout(duration: Duration) -> u64 {
    duration.as_millis().min(u64::MAX as u128) as u64
}

pub(super) fn exit_status_code(status: portable_pty::ExitStatus) -> i32 {
    if status.signal().is_some() {
        -1
    } else {
        status.exit_code() as i32
    }
}

pub(super) fn set_command_environment_with_sandbox(
    builder: &mut CommandBuilder,
    program: &str,
    size: PtySize,
    workspace_root: &Path,
    extra_paths: &[PathBuf],
    extra_env: &HashMap<String, String>,
    trusted_env: &HashMap<String, String>,
    sandbox_active: bool,
) {
    // `portable_pty::CommandBuilder` starts with a snapshot of the parent
    // environment. Clear it before applying either the sandbox allowlist or
    // the credential filter; setting sanitized keys alone would leave removed
    // credentials visible to the child.
    builder.env_clear();

    // Start from the caller's environment and apply explicit overrides before
    // the shared sandbox allowlist. This keeps the policy identical for pipe
    // and PTY sessions and prevents arbitrary override names from reaching a
    // restricted child process.
    let mut env_map: HashMap<String, String> = std::env::vars().collect();
    for (key, value) in extra_env {
        env_map.insert(key.clone(), value.clone());
    }
    let env_map = if sandbox_active {
        build_sanitized_env(&env_map, true, false, "pty", &[])
    } else {
        // Sandboxing is opt-in, but credentials must not cross the agent/tool
        // process boundary merely because OS isolation is disabled. Preserve
        // ordinary build environment while removing known secret shapes.
        filter_sensitive_env(&env_map)
    };

    // Internal bridge variables are supplied by the trusted PTY manager, not
    // by the command payload. Apply them after sanitization so the bridge
    // remains available without widening the user override allowlist.
    let mut env_map = env_map;
    for (key, value) in trusted_env {
        env_map.insert(key.clone(), value.clone());
    }

    // Ensure HOME is set - this is crucial for proper path expansion in cargo and other tools
    let home_key = "HOME".to_string();
    if let Some(home_dir) = dirs::home_dir() {
        env_map
            .entry(home_key)
            .or_insert_with(|| home_dir.to_string_lossy().into_owned());
    }

    let current_path = env_map.get("PATH").map(OsStr::new);
    if let Some(merged) = path_env::merge_path_env(current_path, extra_paths) {
        env_map.insert("PATH".to_string(), merged.to_string_lossy().into_owned());
    }

    for (key, value) in env_map {
        builder.env(OsString::from(key), OsString::from(value));
    }

    // Override or set specific environment variables for TTY
    builder.env("TERM", "xterm-256color");
    builder.env("PAGER", "cat");
    builder.env("GIT_PAGER", "cat");
    builder.env("LESS", "R");
    builder.env("COLUMNS", size.cols.to_string());
    builder.env("LINES", size.rows.to_string());
    builder.env("WORKSPACE_DIR", workspace_root.as_os_str());

    // Disable automatic color output from ls and other commands
    builder.env("CLICOLOR", "0");
    builder.env("CLICOLOR_FORCE", "0");
    builder.env("LS_COLORS", "");
    builder.env("NO_COLOR", "1");

    // For Rust/Cargo, disable colors at the source
    builder.env("CARGO_TERM_COLOR", "never");

    // Suppress macOS malloc debugging junk that can pollute PTY output
    // This is especially common when running in login shells (-l)
    builder.env_remove("MallocStackLogging");
    builder.env_remove("MallocStackLoggingNoCompact");
    builder.env_remove("MallocStackLoggingDirectory");
    builder.env_remove("MallocErrorAbort");
    builder.env_remove("MallocCheckHeapStart");
    builder.env_remove("MallocCheckHeapEach");
    builder.env_remove("MallocCheckHeapSleep");
    builder.env_remove("MallocCheckHeapAbort");
    builder.env_remove("MallocGuardEdges");
    builder.env_remove("MallocScribble");
    builder.env_remove("MallocDoNotProtectSentinel");
    builder.env_remove("MallocQuiet");

    // OSC 7577: a reporting program removes the resume token from every child
    // it starts, sandboxed or not, so children cannot register resume commands.
    builder.env_remove(vtcode_commons::program_resume::RESUME_TOKEN_ENV);

    if is_shell_program(program) {
        builder.env("SHELL", program);
    }
}

/// Set command environment from a shell snapshot for faster startup.
///
/// This uses a pre-captured shell environment instead of inheriting from the
/// parent process, which can speed up command execution by avoiding the need
/// to run login scripts via `-l` flag.
#[expect(
    dead_code,
    reason = "Intentional compatibility, platform, test, or API-shape suppression."
)] // Infrastructure for future snapshot-based PTY execution
fn set_command_environment_from_snapshot(
    builder: &mut CommandBuilder,
    snapshot: &ShellSnapshot,
    program: &str,
    size: PtySize,
    workspace_root: &Path,
    extra_paths: &[PathBuf],
) {
    // Start with the snapshot environment, applying the same credential filter
    // as live PTY launches even though this path is currently dormant.
    builder.env_clear();
    for (key, value) in &snapshot.env {
        if !should_filter_env_var(key) {
            builder.env(key, value);
        }
    }

    // Merge extra paths into PATH
    let path_key = OsString::from("PATH");
    let current_path = snapshot.env.get("PATH").map(OsString::from);
    let current_path_ref = current_path.as_deref();
    if let Some(merged) = path_env::merge_path_env(current_path_ref, extra_paths) {
        builder.env(path_key, merged);
    }

    // Override or set specific environment variables for TTY
    builder.env("TERM", "xterm-256color");
    builder.env("PAGER", "cat");
    builder.env("GIT_PAGER", "cat");
    builder.env("LESS", "R");
    builder.env("COLUMNS", size.cols.to_string());
    builder.env("LINES", size.rows.to_string());
    builder.env("WORKSPACE_DIR", workspace_root.as_os_str());

    // Disable automatic color output
    builder.env("CLICOLOR", "0");
    builder.env("CLICOLOR_FORCE", "0");
    builder.env("LS_COLORS", "");
    builder.env("NO_COLOR", "1");
    builder.env("CARGO_TERM_COLOR", "never");

    // Suppress macOS malloc debugging
    builder.env_remove("MallocStackLogging");
    builder.env_remove("MallocStackLoggingNoCompact");
    builder.env_remove("MallocStackLoggingDirectory");
    builder.env_remove("MallocErrorAbort");
    builder.env_remove("MallocCheckHeapStart");
    builder.env_remove("MallocCheckHeapEach");
    builder.env_remove("MallocCheckHeapSleep");
    builder.env_remove("MallocCheckHeapAbort");
    builder.env_remove("MallocGuardEdges");
    builder.env_remove("MallocScribble");
    builder.env_remove("MallocDoNotProtectSentinel");
    builder.env_remove("MallocQuiet");

    // OSC 7577: never forward the resume token into snapshot-based children.
    builder.env_remove(vtcode_commons::program_resume::RESUME_TOKEN_ENV);

    if is_shell_program(program) {
        builder.env("SHELL", program);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portable_pty::CommandBuilder;
    use vtcode_commons::env_lock;

    #[test]
    #[serial_test::serial]
    fn unsandboxed_pty_environment_still_filters_credentials() {
        let env_guard = env_lock::lock();
        let previous_token = std::env::var_os("VTCODE_TEST_PTY_TOKEN");
        let previous_safe = std::env::var_os("VTCODE_TEST_PTY_SAFE");
        env_guard.set_var("VTCODE_TEST_PTY_TOKEN", "inherited-secret-value");
        env_guard.set_var("VTCODE_TEST_PTY_SAFE", "ordinary-value");
        let mut builder = CommandBuilder::new("/bin/sh");
        let mut overrides = HashMap::new();
        overrides.insert("VTCODE_TEST_PTY_OVERRIDE_KEY".to_string(), "override-secret-value".to_string());

        set_command_environment_with_sandbox(
            &mut builder,
            "/bin/sh",
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            Path::new("/tmp"),
            &[],
            &overrides,
            &HashMap::new(),
            false,
        );

        assert_eq!(builder.get_env("VTCODE_TEST_PTY_TOKEN"), None);
        assert_eq!(builder.get_env("VTCODE_TEST_PTY_OVERRIDE_KEY"), None);
        assert_eq!(builder.get_env("VTCODE_TEST_PTY_SAFE").and_then(|value| value.to_str()), Some("ordinary-value"));
        env_guard.restore_var("VTCODE_TEST_PTY_TOKEN", previous_token);
        env_guard.restore_var("VTCODE_TEST_PTY_SAFE", previous_safe);
    }
}
