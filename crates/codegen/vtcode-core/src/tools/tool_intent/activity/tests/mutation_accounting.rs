use super::*;

#[test]
fn path_glob_inspections_preserve_debt_without_weakening_admission() {
    let clean = json!({"exit_code":0});
    for command in [
        "rg -n \"MD013|line_length\" docs/development/*.md | head",
        "rg -n x ./docs/file?.md | head -20",
        "grep -n x docs/*.md",
        r#"grep -rn "default_webmcp\|WebmcpConfig" crates/codegen/vtcode-config/src --include=*.rs | head -10"#,
        "grep -rn x src --exclude=*.lock --exclude-dir=target*",
        "egrep x --include=*.rs src",
        "fgrep x --exclude=*.md src",
        "cat ./docs/*.md",
        "ls docs/*.md",
        "ls -1 .markdownlint* .mdl* 2>/dev/null",
    ] {
        assert!(!exec_mutation_should_incur_debt(command, &clean), "{command}");
        assert_eq!(classify_shell_activity(tools::EXEC_COMMAND, &exec_command(command)), ShellActivity::Mutation);
        assert!(exec_mutation_should_incur_debt(command, &json!({"exit_code":0,"modified_files":["src/lib.rs"]})));
    }
    for command in [
        "grep --include=$(touch marker) x src",
        "grep --exclude-dir=$directory x src",
        "grep --include=*.rs x src > marker",
        "grep --include=*.rs x src; touch marker",
        "rg --pre=touch --include=*.rs x src",
        "unknown --include=*.rs x src",
        "rg -n x *",
        "rg -n x ./docs/[a-z]*.md",
        "rg -n x -docs/*.md",
        "rg -n x $dir/*.md",
        "rg --pre touch docs/*.md",
        "rg --hostname-bin=touch docs/*.md",
        "sed docs/*.md",
        "sort -o marker docs/*.md",
        "./tools/* --version",
        "rg x docs/$(touch marker)/*.md",
        "rg x docs/*.md > marker",
        "rg x docs/*.md; touch marker",
        "rg x docs/*.md; if",
        "rg x docs*/*.md",
        "ls *",
        "ls .$directory*",
        "ls .$(touch marker)*",
        "ls .md* > marker",
    ] {
        assert!(exec_mutation_should_incur_debt(command, &clean), "{command}");
    }
}

#[test]
fn mutation_accounting_rejects_unproven_shell_forms() {
    let output = json!({"exit_code": 0});
    for command in [
        "echo \"$(touch marker)\"",
        "echo \"`touch marker`\"",
        "for p in $(echo $(touch marker)); do test -f \"$p\"; done",
        "for p in a; do sed -i '' 's/a/b/' README.md; done",
        "for p in a; do sort -o README.md README.md; done",
        "echo x 2>/dev/null.backup",
        "echo x 2>&1>marker",
        "cat <(touch marker)",
        "$program --version",
        "\"$(echo rm)\" marker",
        "grep $options README.md",
        "if true; then touch marker; fi",
        "for p in a; do echo x",
        "echo $(",
        "echo hi &",
        "sed -n '1p' README.md > marker",
        "echo ${x:=value}",
    ] {
        assert!(exec_mutation_should_incur_debt(command, &output), "{command}");
    }
    for command in [
        "echo '>'",
        "echo '2>/dev/null.backup'",
        "echo \"$(grep -n x README.md)\"",
    ] {
        assert!(!exec_mutation_should_incur_debt(command, &output), "{command}");
    }
}

#[test]
fn dynamic_readonly_inspections_do_not_incur_mutation_debt() {
    let clean_output = json!({"success": true, "exit_code": 0});
    // Session-vtcode-20261015T142625Z: `for` loops over grep results with
    // `test -f` exited 0 with no writes, bumped the completion generation,
    // invalidated tracker evidence, and looped harness auto-verification
    // on `rg` inspections instead of ending the turn. Admission stays
    // fail-closed (still Mutation, still blocked when pending); accounting
    // must not create new debt.
    for command in [
        "for p in $(grep -o '](\\./[^)#]*' README.md | sed 's/](//' | sort -u); do test -f \"$p\" || echo \"missing: $p\"; done; echo \"check done\"",
        "for p in $(grep -o '](\\./[^)#]*' README.md | sed 's/](\\.\\///' | sort -u); do test -f \"docs/${p#docs/}\" 2>/dev/null || echo \"missing: $p\"; done",
        "rg -n 'vinhnx/(VTCode|vtcode)' README.md",
        "grep -n '^## ' README.md",
        "ls docs/guides/zed-acp.md",
        "git diff --stat -- README.md",
        "git status --short",
        "bun x markdownlint-cli2 README.md",
        "npx markdownlint-cli2 README.md",
        "cargo check --locked",
    ] {
        let expected = if command.starts_with("bun x markdownlint")
            || command.starts_with("npx markdownlint")
            || command.starts_with("cargo check")
        {
            ShellActivity::Verification
        } else if command.starts_with("for") {
            ShellActivity::Mutation
        } else {
            ShellActivity::Inspection
        };
        assert_eq!(classify_shell_activity(tools::EXEC_COMMAND, &exec_command(command)), expected, "{command}");
        assert!(!exec_mutation_should_incur_debt(command, &clean_output), "{command}");
    }
    // Dynamic `for`/`test` inspections: no debt without writes.
    assert!(!exec_mutation_should_incur_debt(
        "for p in $(grep -o 'x' README.md); do test -f \"$p\" || echo \"missing: $p\"; done",
        &clean_output,
    ));
    assert!(!exec_mutation_should_incur_debt("rg -n 'x' README.md", &clean_output));
    assert!(!exec_mutation_should_incur_debt("grep -n 'x' README.md", &clean_output));
    assert!(!exec_mutation_should_incur_debt("git status --short", &clean_output));
    // Concrete evidence still counts.
    assert!(exec_mutation_should_incur_debt(
        "for p in $(grep -o 'x' README.md); do test -f \"$p\" || echo \"missing: $p\"; done",
        &json!({"success": true, "exit_code": 0, "modified_files": ["README.md"]}),
    ));
    // Shell redirection is a potential write.
    assert!(exec_mutation_should_incur_debt("echo hi > README.md", &clean_output));
    assert!(exec_mutation_should_incur_debt("for f in a b; do echo x > \"$f\"; done", &clean_output));
    // Static mutating base still counts (fail-closed for `rm`, etc.).
    assert!(exec_mutation_should_incur_debt("rm -rf target", &clean_output));
    // Dynamic mutating base with variable still counts.
    assert!(exec_mutation_should_incur_debt("rm $f", &clean_output));
    // Stderr plumbing alone is not a file write.
    assert!(!exec_mutation_should_incur_debt("rg -n 'x' README.md 2>&1", &clean_output));
    // Shared classifiers decide verifier-shaped commands: mutating
    // variants count, clean checks do not. Asymmetric pairs.
    assert!(exec_mutation_should_incur_debt("bun x markdownlint-cli2 --fix README.md", &clean_output));
    assert!(!exec_mutation_should_incur_debt("bun x markdownlint-cli2 README.md", &clean_output));
    assert!(exec_mutation_should_incur_debt("npx markdownlint-cli2 --fix README.md", &clean_output));
    assert!(!exec_mutation_should_incur_debt("npx markdownlint-cli2 README.md", &clean_output));
    assert!(exec_mutation_should_incur_debt("cargo fmt", &clean_output));
    assert!(!exec_mutation_should_incur_debt("cargo fmt --check", &clean_output));
    assert!(exec_mutation_should_incur_debt("tsc", &clean_output));
    assert!(!exec_mutation_should_incur_debt("tsc --noEmit", &clean_output));
    // Unresolved options stay unproven even for inspection subcommands.
    assert!(exec_mutation_should_incur_debt("git diff $x", &clean_output));
    assert!(exec_mutation_should_incur_debt("git checkout $x", &clean_output));
    // Dynamic chains of inspections with exit-echo tails stay debt-free.
    assert!(!exec_mutation_should_incur_debt("grep -n 'x' README.md; echo \"exit:$?\"", &clean_output,));
}

#[test]
fn quoted_file_tests_preserve_evidence_without_admitting_effects() {
    let command = "for f in docs/a.md docs/b.md; do [ -f \"$f\" ] || echo \"MISSING: $f\"; done";
    assert!(!exec_mutation_should_incur_debt(command, &json!({"exit_code":0})));
    assert_eq!(classify_shell_activity(tools::EXEC_COMMAND, &exec_command(command)), ShellActivity::Mutation);
    for command in [
        "[ -f \"$(touch marker)\" ]",
        "[ -f \"${f:=value}\" ]",
        "[ -f \"$f\" ] && touch marker",
        "[ -f \"$f\" ] > marker",
        "[ -f $f ]",
        "[ -f \"$f\" -o -f \"$g\" ]",
    ] {
        assert!(exec_mutation_should_incur_debt(command, &json!({"exit_code":0})), "{command}");
    }
    assert!(exec_mutation_should_incur_debt(
        "[ -f \"$f\" ]",
        &json!({"exit_code":0,"modified_files":["README.md"]})
    ));
}

#[test]
fn ruff_check_write_flags_are_mutations_not_verification() {
    // Plain and display-only forms verify.
    for command in [
        "ruff check src/",
        "ruff check --diff src/",
        "ruff check --output-format=json src/",
    ] {
        assert_eq!(
            classify_shell_activity(tools::EXEC_COMMAND, &exec_command(command)),
            ShellActivity::Verification,
            "{command}"
        );
    }
    // Write-capable flags (verified against `ruff check --help`) mutate:
    // --fix/--fix-only rewrite sources, -o/--output-file writes the report,
    // --add-noqa/--add-ignore edit sources. Like `eslint --fix`, these must
    // not count as verification.
    for command in [
        "ruff check --fix src/",
        "ruff check --fix-only src/",
        "ruff check --unsafe-fixes src/",
        "ruff check -o out.txt src/",
        "ruff check --output-file=out.txt src/",
        "ruff check --add-noqa src/",
        "ruff check --add-ignore=reason src/",
    ] {
        assert_eq!(
            classify_shell_activity(tools::EXEC_COMMAND, &exec_command(command)),
            ShellActivity::Mutation,
            "{command}"
        );
    }
}
