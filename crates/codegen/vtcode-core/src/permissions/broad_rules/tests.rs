use super::*;

#[test]
fn identifies_blanket_broad_allow_rules() {
    for rule in [
        "bash",
        "Bash(*)",
        "bash(**)",
        "bash(?*)",
        "bash(*?)",
        "bash(***)",
        "exec_command",
        "run_pty_cmd",
        "shell",
        "execute_code",
        "command_session_internal",
        "unified_exec",
        "exec_pty_cmd",
        "exec",
        "agent",
        "spawn_agent",
        "spawn_background_subprocess",
    ] {
        assert!(is_broad_code_execution_allow_rule(rule), "expected blanket rule: {rule}");
    }
}

#[test]
fn command_specific_rules_are_not_blanket_rules() {
    for rule in [
        "Bash(python *)",
        "Bash(python[ ]-c*)",
        "bash(cargo run *)",
        "bash(cargo run[ ]--release)",
        "bash(npm --prefix view run *)",
        "bash(shellcheck *)",
        "bash(cargo runtime *)",
    ] {
        assert!(!is_broad_code_execution_allow_rule(rule), "expected request-aware rule: {rule}");
    }
}

#[test]
fn identifies_broad_interpreter_and_nested_run_commands() {
    for command in [
        "python script.py",
        "python3.11 -m pytest",
        "python3.11m script.py",
        "python3.12d script.py",
        "python.exe script.py",
        "Python.exe script.py",
        "node -e console.log(1)",
        "Node.exe script.js",
        "Npm.cmd run build",
        "Cargo.ps1 run --release",
        "env python script.py",
        "sudo npm run build",
        "command python3 script.py",
        "echo 'hi;' python script.py",
        "echo hi '&&' python script.py",
        "echo '$(python script.py)'",
        "python3.11<script.py",
        "node<script.js",
        "python3<<EOF",
        "python3.11<(cat script.py)",
        "timeout 10 python script.py",
        "xvfb-run python script.py",
        "setsid python script.py",
        "su -c 'python script.py'",
        "runuser -u user -- python script.py",
        "doas -u user python script.py",
        "pkexec python script.py",
        "'/Program Files/tools/env' python script.py",
        "su -c '/Program Files/python' script.py",
        "'C:\\Program Files\\Python311\\python.exe' script.py",
        "cargo run",
        "cargo run --release",
        "/usr/bin/cargo run --bin vtcode",
        "cargo --manifest-path Cargo.toml run --bin vtcode",
        "npm run build",
        "npm run-script build",
        "npm --prefix view run build",
        "pnpm --workspace-root run build",
        "yarn --use-yarnrc run-script build",
        "uv --python 3.11 run script.py",
        "'C:\\Program Files\\nodejs\\npm.cmd' run build",
    ] {
        assert!(command_is_broad_code_execution(command), "expected broad command: {command}");
    }
}

#[test]
fn keeps_narrow_commands() {
    for command in [
        "echo hi",
        "echo python",
        "grep python file",
        "env echo python",
        "sudo npm view run",
        "command -v python",
        "command -V python",
        "timeout --help python",
        "env --help python",
        "sudo --help python",
        "cargo check",
        "cargo runtime status",
        "cargo xun",
        "python3-config --includes",
        "python3.11m-config --includes",
        "shellcheck script.sh",
        "npm view run",
        "npm --prefix run view build",
        "cargo test -- run",
    ] {
        assert!(!command_is_broad_code_execution(command), "expected narrow command: {command}");
    }
}
