//! Hidden `vtcode sandbox-exec` subcommand on Windows: the Microsoft MXC launcher.
//!
//! Command transforms wrap sandboxed commands as
//! `vtcode sandbox-exec --mxc-launch <json> -- <command>`. This module parses
//! that form; `vtcode_core::sandboxing::run_in_mxc` runs the command.

use anyhow::{Context, Result, bail};
use vtcode_core::sandboxing::{MXC_LAUNCH_FLAG, MxcLaunch, run_in_mxc};

/// Launcher-internal error exit code, the same as on Linux.
const EXIT_LAUNCHER_ERROR: i32 = 125;

/// Handle `vtcode sandbox-exec .` before any other startup work.
///
/// Returns `false` when this invocation is not the launcher. Otherwise it never
/// returns: it exits with the command's code, or with a launcher error when the
/// command could not be run in the sandbox.
pub fn try_run_sandbox_exec_mode() -> bool {
    let mut argv = std::env::args_os().skip(1);
    if argv.next().is_none_or(|arg| arg != "sandbox-exec") {
        return false;
    }

    let result = argv
        .map(|arg| arg.into_string().ok().context("arguments must be valid Unicode"))
        .collect::<Result<Vec<String>>>()
        .and_then(|args| launch(&args));
    let exit_code = result.unwrap_or_else(|error| {
        vtcode_commons::diagnostics::stderr(format_args!(
            "vtcode sandbox-exec: cannot run the command in the MXC sandbox: {error:#}"
        ));
        EXIT_LAUNCHER_ERROR
    });
    std::process::exit(exit_code);
}

fn launch(args: &[String]) -> Result<i32> {
    let [flag, launch, separator, command @ ..] = args else {
        bail!("usage: vtcode sandbox-exec {MXC_LAUNCH_FLAG} <json> -- <command> [args...]");
    };
    if flag != MXC_LAUNCH_FLAG || separator != "--" {
        bail!("usage: vtcode sandbox-exec {MXC_LAUNCH_FLAG} <json> -- <command> [args...]");
    }
    let launch: MxcLaunch = serde_json::from_str(launch).context("parsing the MXC launch")?;
    run_in_mxc(&launch, command)
}
