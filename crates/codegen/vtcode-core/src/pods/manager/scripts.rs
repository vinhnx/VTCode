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

    // Model and name reach the command only through these variables: an
    // expansion is never re-parsed as shell syntax, so the values cannot inject
    // commands whether or not the template quotes the placeholder.
    let _ = writeln!(script, "export {MODEL_ID_VAR}={}", shell_quote(model));
    let _ = writeln!(script, "export {NAME_VAR}={}", shell_quote(name));

    let command = render_template(&profile.command_template, port, &join_args(vllm_args));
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

const MODEL_ID_VAR: &str = "VTCODE_POD_MODEL_ID";
const NAME_VAR: &str = "VTCODE_POD_NAME";

/// Substitute placeholders in one pass over `template`. `{{MODEL_ID}}` and
/// `{{NAME}}` become references to the exported variables; quote them in the
/// template (`"{{NAME}}"`) to keep a value with spaces as one argument. A
/// substituted value is never scanned again, and unknown `{{...}}` sequences
/// are copied through unchanged.
fn render_template(template: &str, port: u16, vllm_args: &str) -> String {
    let substitutions = [
        ("{{MODEL_ID}}", format!("${{{MODEL_ID_VAR}}}")),
        ("{{NAME}}", format!("${{{NAME_VAR}}}")),
        ("{{PORT}}", port.to_string()),
        ("{{VLLM_ARGS}}", vllm_args.to_string()),
    ];
    let mut rendered = String::with_capacity(template.len() + vllm_args.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        rendered.push_str(&rest[..start]);
        let after = &rest[start..];
        match substitutions.iter().find(|(placeholder, _)| after.starts_with(placeholder)) {
            Some((placeholder, value)) => {
                rendered.push_str(value);
                rest = &after[placeholder.len()..];
            }
            None => {
                // Advance one `{` so `{{{NAME}}}` still finds the placeholder.
                rendered.push('{');
                rest = &after[1..];
            }
        }
    }
    rendered.push_str(rest);
    rendered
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

#[cfg(test)]
mod tests {
    use super::{render_run_script, render_template};
    use crate::pods::catalog::{PodProfile, default_command_template};

    fn profile(template: &str) -> PodProfile {
        let mut profile: PodProfile = serde_json::from_value(serde_json::json!({
            "name": "test",
            "model": "org/model-7b",
            "gpu_count": 1,
        }))
        .expect("minimal profile");
        profile.command_template = template.to_string();
        profile
    }

    fn run_in_bash(script: &str) -> Vec<String> {
        // Replace the final `exec vllm ...` with a printer of its arguments.
        let script = script.replacen("exec vllm", "printf '%s\\n'", 1);
        let output = std::process::Command::new("bash")
            .arg("-c")
            .arg(&script)
            .output()
            .expect("bash runs");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).lines().map(str::to_string).collect()
    }

    #[test]
    fn placeholders_become_variable_references_in_one_pass() {
        assert_eq!(
            render_template(&default_command_template(), 8000, "--dtype auto"),
            r#"vllm serve "${VTCODE_POD_MODEL_ID}" --served-model-name "${VTCODE_POD_NAME}" --port 8000 --dtype auto"#
        );
        assert_eq!(render_template("a {{OTHER}} {{ b {{PORT}}", 1, ""), "a {{OTHER}} {{ b 1");
        assert_eq!(render_template("{{{PORT}}}", 7, ""), "{7}", "an extra brace does not hide a placeholder");
    }

    #[cfg(unix)]
    #[test]
    fn hostile_model_and_name_run_as_single_literal_arguments() {
        let script = render_run_script(
            &profile(&default_command_template()),
            "x; touch /tmp/vtcode-pwned #",
            "{{PORT}}$(id) 'q' \"d\"",
            8000,
            &[],
            &[],
            None,
        );
        let args = run_in_bash(&script);
        assert_eq!(args[1], "x; touch /tmp/vtcode-pwned #");
        assert_eq!(args[3], "{{PORT}}$(id) 'q' \"d\"");
        assert_eq!(args[5], "8000");
    }

    #[cfg(unix)]
    #[test]
    fn user_template_that_quotes_placeholders_gets_the_raw_value() {
        let script = render_run_script(
            &profile(r#"vllm serve "{{MODEL_ID}}" --served-model-name "{{NAME}}" --port {{PORT}}"#),
            "org/model-7b",
            "my model",
            9000,
            &[],
            &[],
            None,
        );
        assert_eq!(run_in_bash(&script)[3], "my model", "no literal quotes leak into the value");
    }
}
