//! Pod launch-script rendering: run and wrapper scripts, template
//! substitution, and POSIX argument joining/quoting.

use super::*;

pub(super) fn render_run_script(
    profile: &PodProfile,
    model: &str,
    name: &str,
    port: u16,
    vllm_args: &[String],
    gpu_ids: &[u32],
    models_path: Option<&str>,
) -> String {
    let mut script = String::new();
    script.push_str("#!/usr/bin/env bash\n");
    script.push_str("set -euo pipefail\n");
    script.push_str("export HF_HUB_ENABLE_HF_TRANSFER=1\n");
    script.push_str("export VLLM_NO_USAGE_STATS=1\n");
    script.push_str("export PYTORCH_CUDA_ALLOC_CONF=expandable_segments:True\n");
    script.push_str("export FORCE_COLOR=1\n");
    script.push_str("export TERM=xterm-256color\n");

    for (key, value) in &profile.env {
        let _ = writeln!(script, "export {key}={}", shell_quote(value));
    }

    if gpu_ids.len() == 1 {
        let _ = writeln!(script, "export CUDA_VISIBLE_DEVICES={}", gpu_ids[0]);
    }

    if let Some(models_path) = models_path {
        let _ = writeln!(script, "export MODELS_PATH={}", shell_quote(models_path));
    }

    let command = render_template(&profile.command_template, model, name, port, &join_args(vllm_args));
    let _ = writeln!(script, "exec {command}");
    script
}

pub(super) fn render_wrapper_script(run_path: &str, log_path: &str) -> String {
    format!(
        r#"#!/usr/bin/env bash
set -euo pipefail
mkdir -p ~/.vllm_logs
LOG_PATH={log_path}
# Rotate log if it exceeds 100MB to prevent unbounded disk usage
MAX_LOG_BYTES=104857600
if [ -f "$LOG_PATH" ] && [ "$(stat -f%z "$LOG_PATH" 2>/dev/null || echo 0)" -ge $MAX_LOG_BYTES ] 2>/dev/null; then
    mv "$LOG_PATH" "$LOG_PATH.old" 2>/dev/null || true
fi
script -q -f -c {run_path} "$LOG_PATH"
"#
    )
}

fn render_template(template: &str, model: &str, name: &str, port: u16, vllm_args: &str) -> String {
    template
        .replace("{{MODEL_ID}}", model)
        .replace("{{NAME}}", name)
        .replace("{{PORT}}", &port.to_string())
        .replace("{{VLLM_ARGS}}", vllm_args)
}

fn join_args(args: &[String]) -> String {
    args.iter().map(|value| shell_quote(value)).collect::<Vec<_>>().join(" ")
}

/// POSIX single-quote for pod command templates. Safe-set is wider than
/// `tools::command::quote_argument_posix` (`,` and `=` appear in model
/// server flags we generate ourselves, not attacker input).
fn shell_quote(value: &str) -> String {
    if value.is_empty() {
        return "''".to_string();
    }

    if value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':' | ',' | '=' | '@'))
    {
        return value.to_string();
    }

    format!("'{}'", value.replace('\'', r#"'"'"'"#))
}
