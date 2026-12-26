use super::*;

#[test]
fn auto_agent_drops_broad_allow_rules_by_default() {
    let (_temp, workspace, cwd) = workspace_roots();
    let global = PermissionsConfig::default();

    for (rule, command) in [
        ("bash", "echo hi"),
        ("exec_command", "echo hi"),
        ("Bash(*)", "echo hi"),
        ("bash(**)", "echo hi"),
        ("bash(?*)", "echo hi"),
        ("bash(python*)", "python script.py"),
        ("bash(python? *)", "python3 script.py"),
        ("bash(python?)", "python3"),
        ("bash(python[3])", "python3"),
        ("bash(python[!]])", "python3"),
        ("bash(python[3] *)", "python3 script.py"),
        ("bash(python[!]]*)", "python3 script.py"),
        ("bash(python[!]] *)", "python3 script.py"),
        ("bash(python[ ]-c*)", "python -c print(1)"),
        ("bash(python?-c*)", "python -c print(1)"),
        ("bash(node[ ]-e*)", "node -e console.log(1)"),
        ("bash(env python *)", "env python script.py"),
        ("bash(sudo npm run *)", "sudo npm run build"),
        ("bash(command python3 *)", "command python3 script.py"),
        ("bash(echo *)", "echo hi; python script.py"),
        ("bash(*python3.11*)", "python3.11<script.py"),
        ("bash(timeout * python *)", "timeout 10 python script.py"),
        ("bash(?ython.exe *)", "Python.exe script.py"),
        ("bash(*env*python*)", "'/Program Files/tools/env' python script.py"),
        ("bash(python3.11 *)", "python3.11 script.py"),
        ("bash(php8.2 *)", "php8.2 script.php"),
        ("bash(ruby3.2 *)", "ruby3.2 script.rb"),
        ("bash(perl5.36 *)", "perl5.36 script.pl"),
        ("bash(nodejs *)", "nodejs script.js"),
        ("bash(/usr/bin/python3.11 *)", "/usr/bin/python3.11 script.py"),
        ("bash(python3.11m *)", "python3.11m script.py"),
        ("bash(python3.12d *)", "python3.12d script.py"),
        ("bash(python.exe *)", "python.exe script.py"),
        ("bash(node.exe *)", "node.exe script.js"),
        ("bash(C:\\Python311\\python.exe *)", "C:\\Python311\\python.exe script.py"),
        (
            "bash('C:\\Program Files\\Python311\\python.exe' *)",
            "'C:\\Program Files\\Python311\\python.exe' script.py",
        ),
        ("bash('/usr/my bin/python' *)", "'/usr/my bin/python' script.py"),
        ("bash(/usr/bin/cargo run *)", "/usr/bin/cargo run --bin vtcode"),
        ("bash(/usr/local/bin/npm run *)", "/usr/local/bin/npm run build"),
        ("bash(npm run-script *)", "npm run-script build"),
        ("bash(yarn run-script *)", "yarn run-script build"),
        ("bash(pnpm run-script *)", "pnpm run-script build"),
        ("bash(npm.ps1 run *)", "npm.ps1 run build"),
        ("bash(yarn.ps1 run-script *)", "yarn.ps1 run-script build"),
        ("bash(npm --prefix project run *)", "npm --prefix project run build"),
        ("bash(yarn --cwd project run-script *)", "yarn --cwd project run-script build"),
        ("bash(cargo --manifest-path Cargo.toml run *)", "cargo --manifest-path Cargo.toml run --bin vtcode"),
        ("bash(pnpm --dir project run *)", "pnpm --dir project run build"),
        ("bash(cargo +nightly run *)", "cargo +nightly run --bin vtcode"),
        ("bash(npm --prefix=project run *)", "npm --prefix=project run build"),
        ("bash(pnpm --workspace-root run *)", "pnpm --workspace-root run build"),
        ("bash(yarn --use-yarnrc run *)", "yarn --use-yarnrc run build"),
        ("bash(yarn --use-yarnrc run-script *)", "yarn --use-yarnrc run-script build"),
        ("bash(npm --omit dev run *)", "npm --omit dev run build"),
        ("bash(uv --python 3.11 run *)", "uv --python 3.11 run script.py"),
        ("bash(npm --prefix view run *)", "npm --prefix view run build"),
        ("bash(pnpm --workspace-root ru? *)", "pnpm --workspace-root run build"),
        ("bash(pnpm --workspace-root [r]un *)", "pnpm --workspace-root run build"),
        ("bash(cargo [r]un)", "cargo run"),
        ("bash(cargo ?un)", "cargo run"),
        ("bash(cargo ru?)", "cargo run"),
        ("bash(cargo r?n)", "cargo run"),
        ("bash(cargo [^r]un)", "cargo run"),
        ("bash(cargo run[ ]*)", "cargo run --bin vtcode"),
        ("bash(cargo run?*)", "cargo run --bin vtcode"),
        ("bash(cargo run?--bin)", "cargo run --bin"),
        ("bash(cargo run[ ]--release)", "cargo run --release"),
        ("bash(cargo run?--release)", "cargo run --release"),
        ("bash(pnpm --workspace-root run[ ]*)", "pnpm --workspace-root run build"),
        ("bash(yarn --use-yarnrc ru? *)", "yarn --use-yarnrc run build"),
        ("bash(npm --future-option dev run *)", "npm --future-option dev run build"),
        ("bash(./tools/uv run *)", "./tools/uv run script.py"),
        ("bash('C:\\Program Files\\nodejs\\npm.cmd' run *)", "'C:\\Program Files\\nodejs\\npm.cmd' run build"),
        ("bash(cargo run --bin vtcode)", "cargo run --bin vtcode"),
    ] {
        let mut permissions = agent_permissions(PermissionDefault::Auto);
        permissions.allow = vec![rule.to_string()];
        let request = build_permission_request(&workspace, &cwd, tools::EXEC_COMMAND, Some(&json!({ "cmd": command })));

        assert_eq!(
            evaluate_effective_permissions(&global, &permissions, &workspace, &cwd, &request),
            ResolvedPermissionDecision::Auto,
            "broad rule {rule} must fall through to classifier review for {command}"
        );
    }

    let mut permissions = agent_permissions(PermissionDefault::Auto);
    permissions.allow = vec![tools::AGENT.to_string()];
    let request = exact_tool_request(tools::AGENT);
    assert_eq!(
        evaluate_effective_permissions(&global, &permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Auto
    );

    let mut permissions = agent_permissions(PermissionDefault::Auto);
    permissions.allow = vec![tools::SPAWN_BACKGROUND_SUBPROCESS.to_string()];
    let request = exact_tool_request(tools::SPAWN_BACKGROUND_SUBPROCESS);
    assert_eq!(
        evaluate_effective_permissions(&global, &permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Auto
    );
}

#[test]
fn auto_agent_drop_broad_allow_rules_can_be_disabled() {
    let (_temp, workspace, cwd) = workspace_roots();
    let mut global = PermissionsConfig::default();
    global.auto_permission.drop_broad_allow_rules = false;
    let mut permissions = agent_permissions(PermissionDefault::Auto);
    permissions.allow = vec!["bash".to_string()];
    let request = build_permission_request(&workspace, &cwd, tools::EXEC_COMMAND, Some(&json!({"cmd": "echo hi"})));

    assert_eq!(
        evaluate_effective_permissions(&global, &permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Allow
    );
}

#[test]
fn auto_agent_keeps_narrow_allow_rules() {
    let (_temp, workspace, cwd) = workspace_roots();
    let global = PermissionsConfig::default();

    for (rule, command) in [
        ("Bash(cargo check *)", "cargo check -p vtcode"),
        ("Bash(env echo *)", "env echo python"),
        ("Bash(sudo npm view *)", "sudo npm view run"),
        ("Bash(command -v python)", "command -v python"),
        ("Bash(shellcheck *)", "shellcheck script.sh"),
        ("Bash(python3-config *)", "python3-config --includes"),
        ("Bash(python[]])", "python]"),
        ("Bash(python3.11-config *)", "python3.11-config --includes"),
        ("Bash(/usr/bin/python3-config *)", "/usr/bin/python3-config --includes"),
        ("Bash(python3.11m-config *)", "python3.11m-config --includes"),
        ("Bash(python3.12d-config *)", "python3.12d-config --includes"),
        ("Bash(python.exe-config *)", "python.exe-config --includes"),
        (
            "Bash('C:\\Program Files\\Python311\\python.exe-config' *)",
            "'C:\\Program Files\\Python311\\python.exe-config' --includes",
        ),
        ("Bash('/usr/my bin/python3-config' *)", "'/usr/my bin/python3-config' --includes"),
        ("Bash(/usr/bin/cargo runtime *)", "/usr/bin/cargo runtime status"),
        ("Bash(/usr/local/bin/npm runtime *)", "/usr/local/bin/npm runtime status"),
        ("Bash(npm run-script-config *)", "npm run-script-config status"),
        ("Bash(yarn run-script-config *)", "yarn run-script-config status"),
        ("Bash(npm.ps1-config *)", "npm.ps1-config status"),
        ("Bash(npm --prefix project runtime *)", "npm --prefix project runtime status"),
        ("Bash(yarn --cwd project run-script-config *)", "yarn --cwd project run-script-config status"),
        (
            "Bash(cargo --manifest-path Cargo.toml runtime *)",
            "cargo --manifest-path Cargo.toml runtime status",
        ),
        ("Bash(pnpm --dir project runtime *)", "pnpm --dir project runtime status"),
        ("Bash(npm view run *)", "npm view run version"),
        ("Bash(cargo test -- run *)", "cargo test -- run ignored"),
        ("Bash(pnpm --workspace-root runtime *)", "pnpm --workspace-root runtime status"),
        ("Bash(npm --omit dev view run *)", "npm --omit dev view run version"),
        ("Bash(npm --prefix run view *)", "npm --prefix run view build"),
        ("Bash(cargo [^x]un)", "cargo xun"),
        ("Bash(./tools/uv runtime *)", "./tools/uv runtime status"),
        (
            "Bash('C:\\Program Files\\nodejs\\npm.cmd' runtime *)",
            "'C:\\Program Files\\nodejs\\npm.cmd' runtime status",
        ),
        ("Bash(cargo run?)", "cargo runx"),
        ("Bash(cargo runtime *)", "cargo runtime status"),
    ] {
        let mut permissions = agent_permissions(PermissionDefault::Auto);
        permissions.allow = vec![rule.to_string()];
        let allowed = build_permission_request(&workspace, &cwd, tools::EXEC_COMMAND, Some(&json!({ "cmd": command })));
        assert_eq!(
            evaluate_effective_permissions(&global, &permissions, &workspace, &cwd, &allowed),
            ResolvedPermissionDecision::Allow,
            "narrow rule {rule} should allow {command} directly"
        );

        let reviewed =
            build_permission_request(&workspace, &cwd, tools::EXEC_COMMAND, Some(&json!({"cmd": "echo hi"})));
        assert_eq!(
            evaluate_effective_permissions(&global, &permissions, &workspace, &cwd, &reviewed),
            ResolvedPermissionDecision::Auto
        );
    }
}

#[test]
fn non_auto_agents_keep_broad_allow_rules() {
    let (_temp, workspace, cwd) = workspace_roots();
    let global = PermissionsConfig::default();
    let request = build_permission_request(&workspace, &cwd, tools::EXEC_COMMAND, Some(&json!({"cmd": "echo hi"})));

    for default in [
        PermissionDefault::Ask,
        PermissionDefault::Allow,
        PermissionDefault::Deny,
    ] {
        let mut permissions = agent_permissions(default);
        permissions.allow = vec!["bash".to_string()];
        assert_eq!(
            evaluate_effective_permissions(&global, &permissions, &workspace, &cwd, &request),
            ResolvedPermissionDecision::Allow,
            "default {default:?} is not auto review"
        );
    }
}

#[test]
fn auto_agent_broad_allow_still_respects_deny_and_ask_precedence() {
    let (_temp, workspace, cwd) = workspace_roots();
    let request = build_permission_request(&workspace, &cwd, tools::EXEC_COMMAND, Some(&json!({"cmd": "echo hi"})));
    let mut permissions = agent_permissions(PermissionDefault::Auto);
    permissions.allow = vec!["bash".to_string()];

    let deny = PermissionsConfig {
        deny: vec!["bash".to_string()],
        ..PermissionsConfig::default()
    };
    assert_eq!(
        evaluate_effective_permissions(&deny, &permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Deny
    );

    let ask = PermissionsConfig {
        ask: vec!["bash".to_string()],
        ..PermissionsConfig::default()
    };
    assert_eq!(
        evaluate_effective_permissions(&ask, &permissions, &workspace, &cwd, &request),
        ResolvedPermissionDecision::Ask
    );
}
