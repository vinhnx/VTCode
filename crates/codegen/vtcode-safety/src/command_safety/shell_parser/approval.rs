//! Splits a script into the commands a saved approval can cover.

use super::{BashNode, BashTree, scanner_crash_shape};

/// The exact source text of every command `script` runs, or `None` when the
/// commands alone do not describe it.
///
/// Saved approvals are matched per command, so anything this walk cannot
/// attribute to one must force a new review: a file redirection, a standalone
/// assignment (`PATH=./bin; git status`), a function definition, or malformed
/// input. Accepting known node kinds, rather than rejecting bad ones, keeps
/// grammar additions closed by default. Text is never unquoted, so a quoted
/// operator (`'&&'`) stays an argument and `'$(x)'` never matches `$(x)`.
pub fn approvable_commands(script: &str) -> Option<Vec<String>> {
    if scanner_crash_shape(script) {
        return None;
    }
    let tree = BashTree::parse(script).ok()?;
    if tree.has_error() {
        return None;
    }
    let mut commands = Vec::new();
    (collect(tree.root(), &mut commands) && !commands.is_empty()).then_some(commands)
}

/// Whether `script` is one command whose arguments run nothing else and assign
/// nothing, so a saved shorter command can stand for it. More commands, a file
/// redirection, an environment prefix, or a substitution need their own review.
pub fn is_plain_command(script: &str) -> bool {
    if scanner_crash_shape(script) {
        return false;
    }
    let Ok(tree) = BashTree::parse(script) else {
        return false;
    };
    let mut node = tree.root();
    // A harmless redirection may wrap the command it belongs to.
    while matches!(node.kind(), "program" | "redirected_statement") {
        let mut children = node.named_children().into_iter();
        let Some(first) = children.next() else {
            return false;
        };
        if !children.all(|child| child.kind() == "file_redirect" && is_harmless_redirection(child.text())) {
            return false;
        }
        node = first;
    }
    !tree.has_error()
        && !super::contains_background_operator(script)
        && node.kind() == "command"
        && node.named_children().into_iter().all(|child| match child.kind() {
            "command_name" => child.named_children().into_iter().all(is_plain_value),
            "file_redirect" => is_harmless_redirection(child.text()),
            _ => is_plain_value(child),
        })
}

fn collect<'a>(node: BashNode<'a>, commands: &mut Vec<String>) -> bool {
    match node.kind() {
        "command" => {
            commands.push(node.text().trim().to_owned());
            !has_file_redirection(node)
        }
        "file_redirect" => is_harmless_redirection(node.text()),
        // `for PATH in ./bin` or `for GIT_DIR in x` would redirect the commands
        // in the body, and zsh ties `path` to `PATH`.
        "for_statement" => node.named_children().into_iter().all(|child| {
            (child.kind() != "variable_name" || is_inert_variable(child.text())) && collect(child, commands)
        }),
        // `((PATH=1))` parses as either kind and assigns.
        "compound_statement" | "test_command" if node.text().starts_with("((") => false,
        "program"
        | "list"
        | "pipeline"
        | "negated_command"
        | "redirected_statement"
        | "subshell"
        | "compound_statement"
        | "do_group"
        | "while_statement"
        | "if_statement"
        | "elif_clause"
        | "else_clause"
        | "test_command"
        | "command_substitution" => node.named_children().into_iter().all(|child| collect(child, commands)),
        "comment" => true,
        _ => is_plain_value(node),
    }
}

/// A loop variable no program reads: environment names that steer one are
/// upper case, contain an underscore, or end in `path` (zsh's tied arrays).
fn is_inert_variable(name: &str) -> bool {
    !name.ends_with("path") && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// A value that only reads variables. Arithmetic, `${x:=y}` and subscripts can
/// assign or run a command, so every other node kind is refused.
fn is_plain_value(node: BashNode<'_>) -> bool {
    let text = node.text();
    if node.kind() == "raw_string" {
        return true;
    }
    // zsh evaluates arithmetic in the subscript of `$a[PATH=1]`.
    let is_name = |c: char| c.is_ascii_alphanumeric() || "_@*?#!-".contains(c);
    if text
        .match_indices('[')
        .any(|(start, _)| text[..start].trim_end_matches(is_name).ends_with('$'))
    {
        return false;
    }
    match node.kind() {
        // Arithmetic operators evaluate their operands, so both must be
        // integers already.
        "binary_expression" if node.children().iter().any(|child| is_arithmetic_test(child.text())) => node
            .children()
            .iter()
            .all(|child| is_arithmetic_test(child.text()) || is_integer(child.text())),
        "expansion" => text
            .strip_prefix("${")
            .and_then(|name| name.strip_suffix('}'))
            .is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')),
        // These evaluate their operand as a subscript.
        "test_operator" => !is_arithmetic_test(text) && !matches!(text, "-v" | "-R"),
        // zsh runs the code in a glob qualifier such as `*(e:'cmd':)`.
        "extglob_pattern" | "word" => !text.contains('(') && node.named_children().into_iter().all(is_plain_value),
        "number"
        | "ansi_c_string"
        | "string_content"
        | "simple_expansion"
        | "variable_name"
        | "special_variable_name"
        | "string"
        | "concatenation"
        | "unary_expression"
        | "binary_expression"
        | "regex" => node.named_children().into_iter().all(is_plain_value),
        _ => false,
    }
}

fn is_arithmetic_test(operator: &str) -> bool {
    matches!(operator, "-eq" | "-ne" | "-lt" | "-gt" | "-le" | "-ge")
}

/// A literal integer, or a parameter the shell itself keeps an integer.
fn is_integer(text: &str) -> bool {
    let text = text.strip_prefix('"').and_then(|text| text.strip_suffix('"')).unwrap_or(text);
    matches!(text, "$?" | "$#") || (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Redirections attached to the command itself, not ones inside a
/// substitution: those stay part of the matched text.
fn has_file_redirection(command: BashNode<'_>) -> bool {
    command.named_children().into_iter().any(|child| {
        child.kind().ends_with("_redirect")
            && !(child.kind() == "file_redirect" && is_harmless_redirection(child.text()))
    })
}

/// Descriptor routing and the null sink touch no file.
fn is_harmless_redirection(text: &str) -> bool {
    let redirect: String = text.chars().filter(|character| !character.is_whitespace()).collect();
    matches!(
        redirect.trim_start_matches(|character: char| character.is_ascii_digit()),
        ">&1" | ">&2" | ">/dev/null" | ">>/dev/null" | "&>/dev/null" | "</dev/null"
    )
}

#[cfg(test)]
mod tests {
    use super::{approvable_commands, is_plain_command};

    #[test]
    fn only_one_command_without_nested_code_is_plain() {
        for command in [
            "git status --short",
            "cargo test 2>&1",
            "git commit -m 'feat(x): $(not run) && y'",
            "git commit -m \"feat(x): [$f]\"",
            "awk 'NR>=1 && NR<=5' f",
            "cat \"$f\" ${dir}/x *.rs [ab].md",
            "git add src/{a,b}.rs",
        ] {
            assert!(is_plain_command(command), "{command:?}");
        }
        for script in [
            "",
            "git status && rm x",
            "git status; rm x",
            "git status & rm x",
            "git status\nrm x",
            "git status | sh",
            "git status > f",
            "git status $(rm x)",
            "git status \"`rm x`\"",
            "git status <(rm x)",
            "git status ${a:=b}",
            "git status ${a:-$(rm x)}",
            "git status $((PATH=1))",
            "git status $a[PATH=1]",
            "git status *(e:'rm x':)",
            "PATH=./bin git status",
            "(git status)",
            "git 'status",
        ] {
            assert!(!is_plain_command(script), "{script:?}");
        }
    }

    #[test]
    fn every_command_keeps_its_source_text() {
        for (script, expected) in [
            ("git status && cargo check", &["git status", "cargo check"][..]),
            ("echo safe '&&' rm -rf build", &["echo safe '&&' rm -rf build"]),
            ("git status\nrm -rf build", &["git status", "rm -rf build"]),
            ("git status & rm -rf build", &["git status", "rm -rf build"]),
            ("cargo check 2>&1 | tail -5", &["cargo check", "tail -5"]),
            ("ls missing 2>/dev/null || pwd", &["ls missing", "pwd"]),
            ("PATH=./bin git status", &["PATH=./bin git status"]),
            ("echo $(rm -rf build)", &["echo $(rm -rf build)"]),
            ("for f in $(ls src); do cat \"$f\"; done", &["ls src", "cat \"$f\""]),
            ("for f in *.rs a-${x}.md; do cat $f; done", &["cat $f"]),
            ("if [ -f \"$x\" ] && [[ $y == a* ]]; then pwd; fi", &["pwd"]),
            ("while ! test -f a; do pwd; done", &["test -f a", "pwd"]),
            ("if [ $? -eq 0 ] && [[ \"$#\" -gt 1 ]]; then pwd; fi", &["pwd"]),
            ("{ git status; pwd; }", &["git status", "pwd"]),
        ] {
            assert_eq!(approvable_commands(script).unwrap_or_default(), expected, "{script}");
        }
    }

    #[test]
    fn a_script_its_commands_do_not_describe_is_refused() {
        for script in [
            "",
            "git status > notes.txt",
            "git status && cargo check >> notes.txt",
            "cat < secrets.txt",
            "cat <<< text",
            "cat <<EOF\ntext\nEOF",
            "PATH=./bin; git status",
            "export PATH=./bin; git status",
            "git() { rm -rf build; }; git status",
            "for f in \"$(rm -rf build)\"; do pwd; done",
            // A loop variable can redirect the program that runs next.
            "for PATH in ./bin; do git status; done",
            "for path in ./bin; do git status; done",
            "for GIT_DIR in ./evil; do git status; done",
            "for http_proxy in evil; do git status; done",
            "select PATH in ./bin; do git status; done",
            // Values outside a command can assign as well.
            "((PATH=1)); git status",
            "for f in $((PATH=1)); do git status; done",
            "for f in $[PATH=1]; do git status; done",
            "for f in $a[PATH=1]; do git status; done",
            "for f in ${a[PATH=1]}; do git status; done",
            "for f in ${PATH:=./bin}; do git status; done",
            "[[ ${PATH:=./bin} ]]; git status",
            "[[ PATH=1 -eq 1 ]]; git status",
            "[ $x -eq 0 ]; git status",
            "[[ -v a[PATH=1] ]]; git status",
            "[[ -v 'a[PATH=1]' ]]; git status",
            "if ((PATH=1)); then git status; fi",
            "git status && (",
            "{ \u{2FA8E}",
        ] {
            assert_eq!(approvable_commands(script), None, "{script}");
        }
    }
}
